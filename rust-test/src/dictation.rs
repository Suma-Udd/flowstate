//! The dictation itself: shortcut, microphone, speech, paste. One thread takes
//! one event at a time, so two of them can never get in each other's way.

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::asr::Transcript;
use crate::hotkey::{self, Signal};
use crate::mic::{self, Audio};
use crate::paste::{self, Target};
use crate::pill;
use crate::speech;

const LONGEST: Duration = Duration::from_secs(120);
const SHORTEST_SECONDS: f32 = 0.35;

pub enum Event {
    Shortcut(Signal),
    ShortcutFailed,
    MicStarted,
    MicFailed(String),
    Recorded(Audio),
    SpeechReady,
    SpeechFailed(String),
    Transcribed(Result<Transcript, String>),
}

/// What the window shows about one dictation. Kept in memory only.
#[derive(Clone, Serialize)]
pub struct Done {
    pub text: String,
    pub lang: String,
    pub seconds: f32,
    pub mic_ms: u64,
    pub mic_warm: bool,
    pub speech_ms: u64,
    /// From letting go to pasted.
    pub total_ms: u64,
    /// Empty when it was pasted.
    pub problem: String,
}

pub enum Update {
    SpeechReady,
    Problem(String),
    Done(Done),
}

enum Phase {
    Idle,
    Recording {
        target: Target,
        since: Instant,
    },
    /// Let go, waiting for the sound and then for the words.
    Working {
        target: Target,
        released: Instant,
        audio: (f32, u64, bool),
    },
}

pub fn run(
    events: Receiver<Event>,
    mic: Sender<mic::Request>,
    speech: Sender<speech::Request>,
    pill: Sender<pill::Show>,
    update: impl Fn(Update),
) {
    let mut phase = Phase::Idle;
    let fail = |message: String| {
        let _ = pill.send(pill::Show::Problem(message.clone()));
        update(Update::Problem(message));
    };

    loop {
        let event = match &phase {
            Phase::Recording { since, .. } => {
                match events.recv_timeout(LONGEST.saturating_sub(since.elapsed())) {
                    Err(RecvTimeoutError::Timeout) => Ok(Event::Shortcut(Signal::Up)),
                    other => other,
                }
            }
            _ => events.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let Ok(event) = event else { return };

        match event {
            Event::Shortcut(Signal::Down) => {
                hotkey::keep_start_menu_closed();
                if !matches!(phase, Phase::Idle) {
                    continue;
                }
                phase = Phase::Recording {
                    target: paste::current_target(),
                    since: Instant::now(),
                };
                let _ = mic.send(mic::Request::Begin);
                let _ = speech.send(speech::Request::Load);
                let _ = pill.send(pill::Show::Opening);
            }
            Event::Shortcut(Signal::Up) => {
                if let Phase::Recording { target, .. } = phase {
                    phase = Phase::Working {
                        target,
                        released: Instant::now(),
                        audio: (0.0, 0, false),
                    };
                    let _ = mic.send(mic::Request::Finish);
                    let _ = pill.send(pill::Show::Working);
                }
            }
            Event::Shortcut(Signal::Cancel) => {
                if matches!(phase, Phase::Recording { .. }) {
                    phase = Phase::Idle;
                    let _ = mic.send(mic::Request::Cancel);
                    let _ = pill.send(pill::Show::Nothing);
                }
            }
            Event::ShortcutFailed => fail("Windows did not allow the shortcut.".into()),
            Event::MicStarted => {
                if matches!(phase, Phase::Recording { .. }) {
                    let _ = pill.send(pill::Show::Listening);
                }
            }
            Event::MicFailed(message) => {
                if !matches!(phase, Phase::Idle) {
                    phase = Phase::Idle;
                    fail(message);
                }
            }
            Event::Recorded(sound) => {
                if let Phase::Working { audio, .. } = &mut phase {
                    let seconds = sound.samples.len() as f32 / sound.rate as f32;
                    *audio = (seconds, sound.open_ms, sound.warm);
                    if seconds < SHORTEST_SECONDS {
                        phase = Phase::Idle;
                        let _ = pill.send(pill::Show::Nothing);
                    } else {
                        let _ = speech.send(speech::Request::Transcribe(sound));
                    }
                }
            }
            Event::SpeechReady => update(Update::SpeechReady),
            Event::SpeechFailed(message) => update(Update::Problem(message)),
            Event::Transcribed(result) => {
                let Phase::Working {
                    target,
                    released,
                    audio,
                } = phase
                else {
                    continue;
                };
                phase = Phase::Idle;
                match result {
                    Err(message) => fail(message),
                    Ok(heard) if heard.text.is_empty() => fail("No words were heard.".into()),
                    Ok(heard) => {
                        let problem = paste::paste(&heard.text, target).err().unwrap_or_default();
                        let _ = pill.send(if problem.is_empty() {
                            pill::Show::Nothing
                        } else {
                            pill::Show::Problem(problem.clone())
                        });
                        update(Update::Done(Done {
                            text: heard.text,
                            lang: heard.lang,
                            seconds: audio.0,
                            mic_ms: audio.1,
                            mic_warm: audio.2,
                            speech_ms: heard.infer_ms,
                            total_ms: released.elapsed().as_millis() as u64,
                            problem,
                        }));
                    }
                }
            }
        }
    }
}
