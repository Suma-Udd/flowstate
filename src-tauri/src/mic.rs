//! The microphone. It is opened when the shortcut begins, kept open for 30
//! seconds after a dictation so the next one starts at once, then closed.
//! Outside of that Flowstate never listens.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, FromSample, SampleFormat, SizedSample};
use flowstate_core::loudness;
use serde_json::{json, Value};

use crate::dictation::Event;
use crate::flow::{lock, Flow};

const WARM_HOLD: Duration = Duration::from_secs(30);
/// The first key of the shortcut opens the microphone early. If the rest of
/// the shortcut never comes it closes again soon.
const EARLY_HOLD: Duration = Duration::from_millis(1500);
const PREROLL_MS: usize = 250;
/// Sound that is still on its way when the shortcut is let go.
const TAIL: Duration = Duration::from_millis(80);
const FIRST_SOUND_LIMIT: Duration = Duration::from_secs(5);
/// Windows sometimes refuses the microphone for a moment and then allows it.
const REFUSED_RETRIES: [Duration; 3] = [
    Duration::from_millis(250),
    Duration::from_millis(600),
    Duration::from_millis(1200),
];
const LEVEL_EVERY: Duration = Duration::from_millis(33);
/// How a saved choice looks. The versions before 0.3 saved another kind of id.
pub const ID_PREFIX: &str = "wasapi:";
pub const DEFAULT: &str = "default";

/// How loud it looks right now, for the pill and the window. An f32 from 0 to 1,
/// stored as bits.
static LEVEL: AtomicU32 = AtomicU32::new(0);

pub fn level() -> f32 {
    f32::from_bits(LEVEL.load(Ordering::Relaxed))
}

#[derive(Default)]
pub struct Audio {
    pub rate: u32,
    pub samples: Vec<f32>,
}

impl Audio {
    pub fn milliseconds(&self) -> i64 {
        self.samples.len() as i64 * 1000 / i64::from(self.rate.max(1))
    }
}

pub enum Request {
    /// The shortcut may be coming.
    Arm(Option<String>),
    /// It was an ordinary key press after all.
    Disarm,
    Begin(Option<String>),
    Finish,
    Cancel,
}

struct Failure {
    message: String,
    refused: bool,
    detail: String,
}

impl From<cpal::Error> for Failure {
    fn from(error: cpal::Error) -> Self {
        let message = match error.kind() {
            ErrorKind::PermissionDenied => {
                "Windows does not let Flowstate use the microphone. Check Settings, Privacy, Microphone.".into()
            }
            ErrorKind::DeviceBusy => "Another app is using the microphone alone.".into(),
            ErrorKind::DeviceNotAvailable => NO_MICROPHONE.into(),
            _ => format!("The microphone could not be opened: {error}"),
        };
        Self {
            message,
            refused: error.kind() == ErrorKind::PermissionDenied,
            detail: format!("{:?}: {error}", error.kind()),
        }
    }
}

const NO_MICROPHONE: &str = "No microphone was found.";

fn plain(message: impl Into<String>) -> Failure {
    let message = message.into();
    Failure {
        detail: message.clone(),
        message,
        refused: false,
    }
}

/// The chosen microphone, or Windows' own choice when it is not there.
fn find(wanted: Option<&str>) -> Result<cpal::Device, Failure> {
    let host = cpal::default_host();
    wanted
        .filter(|id| *id != DEFAULT)
        .and_then(|id| host.device_by_id(&id.parse().ok()?))
        .or_else(|| host.default_input_device())
        .ok_or_else(|| plain(NO_MICROPHONE))
}

/// Every microphone, the Windows default first.
pub fn list() -> Vec<Value> {
    let host = cpal::default_host();
    let name = |device: &cpal::Device| {
        device
            .description()
            .map_or_else(|_| "Microphone".into(), |about| about.name().to_string())
    };
    let default = host.default_input_device();
    let mut found = Vec::new();
    if let Some(device) = &default {
        found.push(json!({ "deviceId": DEFAULT, "groupId": "", "label": name(device), "isDefault": true }));
    }
    for device in host.input_devices().into_iter().flatten() {
        if let Ok(id) = device.id() {
            found.push(json!({ "deviceId": id.to_string(), "groupId": "", "label": name(&device), "isDefault": false }));
        }
    }
    found
}

/// Gives every piece of sound to `heard` as one channel.
fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mut heard: impl FnMut(&[f32]) + Send + 'static,
    broken: Arc<AtomicBool>,
) -> Result<cpal::Stream, Failure>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = usize::from(config.channels.max(1));
    let mut mono = Vec::new();
    let stream = device.build_input_stream::<T, _, _>(
        config,
        move |data, _| {
            mono.clear();
            mono.extend(data.chunks_exact(channels).map(|frame| {
                frame.iter().map(|sample| f32::from_sample_(*sample)).sum::<f32>() / channels as f32
            }));
            heard(&mono);
        },
        move |error| {
            if !matches!(error.kind(), ErrorKind::Xrun | ErrorKind::RealtimeDenied) {
                broken.store(true, Ordering::Release);
            }
        },
        None,
    )?;
    stream.play()?;
    Ok(stream)
}

fn stream(
    device: Option<&str>,
    heard: impl FnMut(&[f32]) + Send + 'static,
    broken: Arc<AtomicBool>,
) -> Result<(cpal::Stream, u32), Failure> {
    let device = find(device)?;
    let supported = device.default_input_config()?;
    let config = supported.config();
    let stream = match supported.sample_format() {
        SampleFormat::F32 => build::<f32>(&device, config, heard, broken),
        SampleFormat::I16 => build::<i16>(&device, config, heard, broken),
        SampleFormat::I32 => build::<i32>(&device, config, heard, broken),
        other => Err(plain(format!("This microphone's sound format ({other}) is not supported."))),
    }?;
    Ok((stream, supported.sample_rate()))
}

/// The loudness of every 33 milliseconds.
struct Meter {
    power: f32,
    count: usize,
    since: Instant,
}

impl Meter {
    fn new() -> Self {
        Self {
            power: 0.0,
            count: 0,
            since: Instant::now(),
        }
    }

    fn add(&mut self, samples: &[f32]) -> Option<f32> {
        self.power += samples.iter().map(|sample| sample * sample).sum::<f32>();
        self.count += samples.len();
        if self.since.elapsed() < LEVEL_EVERY || self.count == 0 {
            return None;
        }
        let level = loudness::shown((self.power / self.count as f32).sqrt());
        *self = Self::new();
        Some(level)
    }
}

#[derive(Default)]
struct Buffer {
    samples: Vec<f32>,
    recording: bool,
}

struct Open {
    _stream: cpal::Stream,
    device: Option<String>,
    rate: u32,
    buffer: Arc<Mutex<Buffer>>,
    flowing: Arc<AtomicBool>,
    broken: Arc<AtomicBool>,
}

impl Open {
    fn new(device: Option<String>) -> Result<Self, Failure> {
        let buffer = Arc::new(Mutex::new(Buffer::default()));
        let flowing = Arc::new(AtomicBool::new(false));
        let broken = Arc::new(AtomicBool::new(false));
        let (sink, flag) = (buffer.clone(), flowing.clone());
        let mut meter = Meter::new();
        let heard = move |samples: &[f32]| {
            let mut buffer = lock(&sink);
            buffer.samples.extend_from_slice(samples);
            if buffer.recording {
                if let Some(level) = meter.add(samples) {
                    LEVEL.store(level.to_bits(), Ordering::Relaxed);
                }
            } else if buffer.samples.len() > MOST_IDLE_SAMPLES {
                buffer.samples.drain(..MOST_IDLE_SAMPLES / 2);
            }
            flag.store(true, Ordering::Release);
        };
        let (stream, rate) = stream(device.as_deref(), heard, broken.clone())?;
        Ok(Self {
            _stream: stream,
            device,
            rate,
            buffer,
            flowing,
            broken,
        })
    }

    /// Keeps the last moment before the shortcut, so the first word is whole.
    fn record(&self) {
        let mut buffer = lock(&self.buffer);
        let keep = self.rate as usize * PREROLL_MS / 1000;
        let extra = buffer.samples.len().saturating_sub(keep);
        buffer.samples.drain(..extra);
        buffer.recording = true;
    }

    fn stop(&self) -> Audio {
        let mut buffer = lock(&self.buffer);
        buffer.recording = false;
        LEVEL.store(0, Ordering::Relaxed);
        Audio {
            rate: self.rate,
            samples: std::mem::take(&mut buffer.samples),
        }
    }

    fn is_flowing(&self) -> bool {
        self.flowing.load(Ordering::Acquire)
    }

    fn is_broken(&self) -> bool {
        self.broken.load(Ordering::Acquire)
    }
}

const MOST_IDLE_SAMPLES: usize = 96_000;

/// `FLOWSTATE_TEST_WAV` replaces the microphone with a sound file, so the
/// automatic check can run on a machine that has none.
fn from_file() -> Option<Audio> {
    let path = std::env::var("FLOWSTATE_TEST_WAV").ok()?;
    let wave = sherpa_onnx::Wave::read(&path)?;
    Some(Audio {
        rate: wave.sample_rate() as u32,
        samples: wave.samples().to_vec(),
    })
}

/// A dictation that wants the microphone.
struct Wish {
    device: Option<String>,
    since: Instant,
    tries: usize,
    retry_at: Option<Instant>,
    started: bool,
    refusal: Option<String>,
    let_go: bool,
}

struct Machine<'a> {
    flow: &'a Flow,
    mic: Option<Open>,
    close_at: Option<Instant>,
    early: bool,
    wish: Option<Wish>,
}

pub fn run(flow: &Flow, requests: Receiver<Request>) {
    let mut machine = Machine {
        flow,
        mic: None,
        close_at: None,
        early: false,
        wish: None,
    };
    loop {
        let request = match machine.wait() {
            None => requests.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(wait) => requests.recv_timeout(wait),
        };
        match request {
            Ok(request) => machine.handle(request),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        machine.tick();
    }
}

impl Machine<'_> {
    /// How long nothing has to be done. `None` with the microphone closed, so
    /// an idle Flowstate does not wake up at all.
    fn wait(&self) -> Option<Duration> {
        let until = |at: Instant| at.saturating_duration_since(Instant::now());
        match &self.wish {
            Some(wish) if !wish.started => Some(wish.retry_at.map_or(Duration::from_millis(5), until)),
            // A microphone that is unplugged while talking has to be noticed.
            Some(_) => Some(Duration::from_millis(250)),
            None => self.close_at.map(until),
        }
    }

    fn send(&self, event: Event) {
        let _ = self.flow.events.send(event);
    }

    fn handle(&mut self, request: Request) {
        match request {
            Request::Arm(device) => {
                if self.wish.is_none() && !self.usable(&device) && from_file().is_none() {
                    // Only a head start: a real problem shows when it is used.
                    self.mic = Open::new(device).ok();
                    self.early = self.mic.is_some();
                    self.close_at = self.mic.is_some().then(|| Instant::now() + EARLY_HOLD);
                }
            }
            Request::Disarm => {
                if self.early && self.wish.is_none() {
                    self.close();
                }
            }
            Request::Begin(device) => {
                self.early = false;
                self.close_at = None;
                if from_file().is_some() {
                    self.send(Event::MicStarted);
                    return;
                }
                if !self.usable(&device) {
                    self.close();
                }
                self.wish = Some(Wish {
                    device,
                    since: Instant::now(),
                    tries: 0,
                    retry_at: None,
                    started: false,
                    refusal: None,
                    let_go: false,
                });
                self.open();
            }
            Request::Finish => {
                if let Some(audio) = from_file() {
                    self.send(Event::Recorded(audio));
                } else if let Some(wish) = &mut self.wish {
                    wish.let_go = true;
                }
            }
            Request::Cancel => {
                self.wish = None;
                if let Some(mic) = &self.mic {
                    mic.stop();
                    self.close_at = Some(Instant::now() + WARM_HOLD);
                }
            }
        }
    }

    fn usable(&self, device: &Option<String>) -> bool {
        self.mic.as_ref().is_some_and(|mic| mic.device == *device && !mic.is_broken())
    }

    fn close(&mut self) {
        self.mic = None;
        self.close_at = None;
        self.early = false;
    }

    fn open(&mut self) {
        let Some(wish) = &mut self.wish else { return };
        wish.retry_at = None;
        if self.mic.is_none() {
            match Open::new(wish.device.clone()) {
                Ok(mic) => self.mic = Some(mic),
                Err(failure) => {
                    // Never a device name: people paste this file into public
                    // bug reports.
                    self.flow.log.note(&format!(
                        "Microphone could not be opened ({}) after {} ms, device={}, attempt={}",
                        failure.detail,
                        wish.since.elapsed().as_millis(),
                        if wish.device.is_some() { "chosen" } else { "default" },
                        wish.tries + 1
                    ));
                    match REFUSED_RETRIES.get(wish.tries).filter(|_| failure.refused) {
                        Some(wait) => {
                            wish.tries += 1;
                            wish.retry_at = Some(Instant::now() + *wait);
                            wish.refusal = Some(failure.message);
                        }
                        None => self.fail(failure.message),
                    }
                    return;
                }
            }
        }
        if let Some(mic) = &self.mic {
            mic.record();
        }
    }

    fn fail(&mut self, message: String) {
        self.wish = None;
        self.close();
        LEVEL.store(0, Ordering::Relaxed);
        self.send(Event::MicFailed(message));
    }

    fn tick(&mut self) {
        if let Some(wish) = &mut self.wish {
            if let Some(at) = wish.retry_at {
                // Everything was said while the microphone was refused, so
                // opening it now would record nothing.
                if wish.let_go {
                    let message = wish.refusal.take().unwrap_or_default();
                    self.fail(message);
                } else if Instant::now() >= at {
                    self.open();
                }
                return;
            }
            let Some(mic) = &self.mic else { return };
            if mic.is_broken() {
                self.flow.log.note("The microphone stopped during a dictation.");
                self.fail("The microphone was disconnected.".into());
                return;
            }
            if !wish.started && mic.is_flowing() {
                wish.started = true;
                if wish.tries > 0 {
                    self.flow.log.note(&format!("Microphone opened after {} retries.", wish.tries));
                }
                let _ = self.flow.events.send(Event::MicStarted);
            } else if !wish.started && wish.since.elapsed() > FIRST_SOUND_LIMIT {
                self.flow.log.note("The microphone opened but sent no sound.");
                self.fail("The microphone sent no sound.".into());
                return;
            }
            if wish.started && wish.let_go {
                thread::sleep(TAIL);
                let audio = mic.stop();
                self.wish = None;
                self.close_at = Some(Instant::now() + WARM_HOLD);
                self.send(Event::Recorded(audio));
            }
        } else if self.close_at.is_some_and(|at| Instant::now() >= at)
            || self.mic.as_ref().is_some_and(Open::is_broken)
        {
            self.close();
        }
    }
}

/// The level meter in Settings. One at a time.
#[derive(Default)]
pub struct Preview {
    /// Counts up with every start and stop. A meter ends when it is not the
    /// newest any more.
    turn: Arc<AtomicU64>,
}

impl Preview {
    pub fn stop(&self) {
        self.turn.fetch_add(1, Ordering::AcqRel);
    }

    pub fn start(&self, flow: Arc<Flow>, device: Option<String>) {
        let mine = self.turn.fetch_add(1, Ordering::AcqRel) + 1;
        let turn = self.turn.clone();
        thread::spawn(move || {
            let current = || turn.load(Ordering::Acquire) == mine;
            let fail = |message: &str| {
                if current() {
                    flow.push("mic-preview-error", &json!(message));
                }
            };
            let latest = Arc::new(AtomicU32::new(0));
            let broken = Arc::new(AtomicBool::new(false));
            let (level, mut meter) = (latest.clone(), Meter::new());
            let heard = move |samples: &[f32]| {
                if let Some(value) = meter.add(samples) {
                    level.store(value.to_bits(), Ordering::Relaxed);
                }
            };
            let open = match stream(device.as_deref(), heard, broken.clone()) {
                Ok(open) => open,
                Err(failure) => return fail(&failure.message),
            };
            while current() && flow.window_open() {
                if broken.load(Ordering::Acquire) {
                    return fail("The microphone was disconnected.");
                }
                flow.push("mic-preview-level", &json!(f32::from_bits(latest.load(Ordering::Relaxed))));
                thread::sleep(LEVEL_EVERY);
            }
            drop(open);
        });
    }
}

/// Tells the window when a microphone comes or goes, while it is showing them.
#[derive(Default)]
pub struct Watch {
    turn: Arc<AtomicU64>,
}

impl Watch {
    pub fn stop(&self) {
        self.turn.fetch_add(1, Ordering::AcqRel);
    }

    pub fn start(&self, flow: Arc<Flow>) {
        let mine = self.turn.fetch_add(1, Ordering::AcqRel) + 1;
        let turn = self.turn.clone();
        thread::spawn(move || {
            let mut known = list();
            loop {
                thread::sleep(Duration::from_secs(2));
                if turn.load(Ordering::Acquire) != mine || !flow.window_open() {
                    return;
                }
                let now = list();
                if now != known {
                    flow.push("mics-device-changed", &json!(now));
                    known = now;
                }
            }
        });
    }
}
