//! The microphone. Opened when the shortcut is held, kept open for 30 seconds
//! after a dictation so a second one starts at once, then closed: the same
//! behaviour as the current app.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, FromSample, SampleFormat, SizedSample};

use crate::dictation::Event;

const WARM_HOLD: Duration = Duration::from_secs(30);
const PREROLL_MS: usize = 250;
/// Sound that is still on its way when the shortcut is let go.
const TAIL: Duration = Duration::from_millis(80);
const FIRST_SOUND_LIMIT: Duration = Duration::from_secs(5);

/// How loud it is right now, for the pill. An f32 from 0 to 1, stored as bits.
pub static LEVEL: AtomicU32 = AtomicU32::new(0);

pub struct Audio {
    pub rate: u32,
    pub samples: Vec<f32>,
    /// From the shortcut to the first sound arriving.
    pub open_ms: u64,
    pub warm: bool,
}

pub enum Request {
    Begin,
    Finish,
    Cancel,
}

#[derive(Default)]
struct Buffer {
    samples: Vec<f32>,
    recording: bool,
}

struct Open {
    _stream: cpal::Stream,
    rate: u32,
    buffer: Arc<Mutex<Buffer>>,
    flowing: Arc<AtomicBool>,
    broken: Arc<AtomicBool>,
}

fn explain(error: cpal::Error) -> String {
    match error.kind() {
        ErrorKind::PermissionDenied => {
            "Windows does not let this app use the microphone. Check Settings, Privacy, Microphone.".into()
        }
        ErrorKind::DeviceBusy => "Another app is using the microphone alone.".into(),
        ErrorKind::DeviceNotAvailable => "No microphone was found.".into(),
        _ => format!("The microphone could not be opened: {error}"),
    }
}

fn build<T>(device: &cpal::Device, config: cpal::StreamConfig) -> Result<Open, String>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let rate = config.sample_rate;
    let channels = config.channels as usize;
    let preroll = rate as usize * PREROLL_MS / 1000;
    let buffer = Arc::new(Mutex::new(Buffer::default()));
    let flowing = Arc::new(AtomicBool::new(false));
    let broken = Arc::new(AtomicBool::new(false));

    let (sink, flag, failed) = (buffer.clone(), flowing.clone(), broken.clone());
    let stream = device
        .build_input_stream::<T, _, _>(
            config,
            move |data, _| {
                let Ok(mut buffer) = sink.lock() else { return };
                let before = buffer.samples.len();
                buffer.samples.extend(data.chunks_exact(channels).map(|frame| {
                    frame.iter().map(|sample| f32::from_sample_(*sample)).sum::<f32>() / channels as f32
                }));
                if buffer.recording {
                    let fresh = &buffer.samples[before..];
                    let power = fresh.iter().map(|s| s * s).sum::<f32>() / fresh.len().max(1) as f32;
                    LEVEL.store((power.sqrt() * 8.0).min(1.0).to_bits(), Ordering::Relaxed);
                } else if buffer.samples.len() > preroll * 4 {
                    let extra = buffer.samples.len() - preroll;
                    buffer.samples.drain(..extra);
                }
                flag.store(true, Ordering::Release);
            },
            move |error| {
                if !matches!(error.kind(), ErrorKind::Xrun | ErrorKind::RealtimeDenied) {
                    failed.store(true, Ordering::Release);
                }
            },
            None,
        )
        .map_err(explain)?;
    stream.play().map_err(explain)?;
    Ok(Open {
        _stream: stream,
        rate,
        buffer,
        flowing,
        broken,
    })
}

fn open() -> Result<Open, String> {
    let device = cpal::default_host()
        .default_input_device()
        .ok_or("No microphone was found.")?;
    let supported = device.default_input_config().map_err(explain)?;
    let config = supported.config();
    match supported.sample_format() {
        SampleFormat::F32 => build::<f32>(&device, config),
        SampleFormat::I16 => build::<i16>(&device, config),
        SampleFormat::I32 => build::<i32>(&device, config),
        other => Err(format!(
            "This microphone's sound format ({other}) is not supported."
        )),
    }
}

/// `FLOWSTATE_RUST_TEST_WAV` replaces the microphone with a sound file, so the
/// automatic check can run on a machine that has none.
fn from_file() -> Option<Audio> {
    let path = std::env::var("FLOWSTATE_RUST_TEST_WAV").ok()?;
    let wave = sherpa_onnx::Wave::read(&path)?;
    Some(Audio {
        rate: wave.sample_rate() as u32,
        samples: wave.samples().to_vec(),
        open_ms: 0,
        warm: false,
    })
}

pub fn run(requests: Receiver<Request>, events: Sender<Event>) {
    let mut mic: Option<Open> = None;
    let mut opened = (0u64, false);
    loop {
        let request = if mic.is_some() {
            match requests.recv_timeout(WARM_HOLD) {
                Ok(request) => request,
                Err(RecvTimeoutError::Timeout) => {
                    // Still recording a long dictation: leave it open.
                    let busy = mic
                        .as_ref()
                        .is_some_and(|m| m.buffer.lock().is_ok_and(|b| b.recording));
                    if !busy {
                        mic = None;
                    }
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match requests.recv() {
                Ok(request) => request,
                Err(_) => return,
            }
        };

        match request {
            Request::Begin => {
                if from_file().is_some() {
                    let _ = events.send(Event::MicStarted);
                    continue;
                }
                let started = Instant::now();
                if mic.as_ref().is_some_and(|m| m.broken.load(Ordering::Acquire)) {
                    mic = None;
                }
                let warm = mic.is_some();
                if mic.is_none() {
                    match open() {
                        Ok(open) => mic = Some(open),
                        Err(error) => {
                            let _ = events.send(Event::MicFailed(error));
                            continue;
                        }
                    }
                }
                let current = mic.as_ref().expect("opened above");
                if let Ok(mut buffer) = current.buffer.lock() {
                    // Only the last moment before the shortcut counts.
                    let keep = current.rate as usize * PREROLL_MS / 1000;
                    let extra = buffer.samples.len().saturating_sub(keep);
                    buffer.samples.drain(..extra);
                    buffer.recording = true;
                }
                while !current.flowing.load(Ordering::Acquire)
                    && !current.broken.load(Ordering::Acquire)
                    && started.elapsed() < FIRST_SOUND_LIMIT
                {
                    std::thread::sleep(Duration::from_millis(2));
                }
                if !current.flowing.load(Ordering::Acquire) {
                    mic = None;
                    let _ = events.send(Event::MicFailed("The microphone sent no sound.".into()));
                    continue;
                }
                opened = (started.elapsed().as_millis() as u64, warm);
                let _ = events.send(Event::MicStarted);
            }
            Request::Finish => {
                if let Some(audio) = from_file() {
                    let _ = events.send(Event::Recorded(audio));
                    continue;
                }
                let Some(current) = mic.as_ref() else { continue };
                std::thread::sleep(TAIL);
                let samples = current.buffer.lock().map_or_else(
                    |_| Vec::new(),
                    |mut buffer| {
                        buffer.recording = false;
                        std::mem::take(&mut buffer.samples)
                    },
                );
                LEVEL.store(0, Ordering::Relaxed);
                let _ = events.send(Event::Recorded(Audio {
                    rate: current.rate,
                    samples,
                    open_ms: opened.0,
                    warm: opened.1,
                }));
            }
            Request::Cancel => {
                if let Some(Ok(mut buffer)) = mic.as_ref().map(|m| m.buffer.lock()) {
                    buffer.recording = false;
                    buffer.samples.clear();
                }
                LEVEL.store(0, Ordering::Relaxed);
            }
        }
    }
}
