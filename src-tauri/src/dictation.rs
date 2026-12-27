//! One dictation from pressing the shortcut to the pasted text. Everything
//! arrives here as an event, on one thread, so two things can never happen at
//! the same time.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use flowstate_core::history::Entry;
use flowstate_core::hotkey::Signal;
use flowstate_core::{pipeline, time};
use serde_json::{json, Value};

use crate::asr::Transcript;
use crate::cleanup::{self, milliseconds};
use crate::flow::{lock, Flow};
use crate::mic::{self, Audio};
use crate::paste::{self, Problem, Target};
use crate::pill::Show;
use crate::{hotkey, speech, system};

/// Shorter than this was an ordinary shortcut, not a dictation.
const SHORTEST_HOLD: Duration = Duration::from_millis(300);
/// Windows can lose a key-up. Nobody talks for two minutes without letting go.
const LONGEST_HOLD: Duration = Duration::from_secs(120);
const TEST_TIME: Duration = Duration::from_secs(5);
const PASTED_TIME: Duration = Duration::from_millis(350);
const PROBLEM_TIME: Duration = Duration::from_secs(2);
const LEVEL_EVERY: Duration = Duration::from_millis(33);
const NOTHING_HEARD: &str = "No speech was detected.";

pub type TestReply = Sender<Result<Value, String>>;

pub enum Event {
    Shortcut(Signal),
    /// Windows did not let Flowstate listen for keys.
    ShortcutFailed,
    MicStarted,
    MicFailed(String),
    Recorded(Audio),
    Transcribed(Result<Transcript, String>),
    Pasting,
    Finished(Result<(), String>),
    /// The Test button: five seconds of listening, and the text goes back to
    /// the window instead of being pasted.
    TestRun(TestReply),
    /// Dictation was turned off in the tray.
    Cancel,
}

/// What the finishing thread needs.
#[derive(Clone)]
struct Job {
    id: String,
    target: Target,
    released: Instant,
    spoken_ms: i64,
    capture_ms: f64,
    cancelled: Arc<AtomicBool>,
}

struct Session {
    job: Job,
    test: Option<TestReply>,
    began: Instant,
    /// Sound is coming in.
    started: bool,
    /// Held for long enough to count, so the pill is there.
    shown: bool,
    /// The shortcut was let go.
    released: bool,
}

struct Machine {
    flow: Arc<Flow>,
    pill: Sender<Show>,
    session: Option<Session>,
    /// When a pill that only says how it went goes away again.
    hide_at: Option<Instant>,
}

pub fn run(flow: Arc<Flow>, pill: Sender<Show>, events: Receiver<Event>) {
    let mut machine = Machine { flow, pill, session: None, hide_at: None };
    loop {
        let event = match machine.next_deadline() {
            Some(at) => events.recv_timeout(at.saturating_duration_since(Instant::now())),
            None => events.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match event {
            Ok(event) => machine.handle(event),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        machine.tick();
    }
}

impl Machine {
    fn next_deadline(&self) -> Option<Instant> {
        let session = self.session.as_ref().filter(|session| !session.released).map(|session| {
            if !session.shown {
                session.began + SHORTEST_HOLD
            } else if session.started && self.flow.window_open() {
                Instant::now() + LEVEL_EVERY
            } else {
                session.began + session.limit()
            }
        });
        session.into_iter().chain(self.hide_at).min()
    }

    fn tick(&mut self) {
        let now = Instant::now();
        if self.hide_at.is_some_and(|at| now >= at) {
            self.show(Show::Nothing);
        }
        let Some(session) = self.session.as_mut().filter(|session| !session.released) else { return };
        if now >= session.began + session.limit() {
            self.release();
        } else if !session.shown {
            if now >= session.began + SHORTEST_HOLD {
                session.shown = true;
                let show = if session.started { Show::Listening } else { Show::Arming };
                self.show(show);
            }
        } else if session.started && self.flow.window_open() {
            self.flow.push("dictation-level", &json!(mic::level()));
        }
    }

    /// The pill, and the same thing in the open window.
    fn show(&mut self, show: Show) {
        let state = match show {
            Show::Nothing => "idle",
            Show::Arming => "idle-armed",
            Show::Listening => "listening",
            Show::Working => "thinking",
            Show::Pasted => "pasting",
            Show::Problem(_) => "error",
        };
        self.hide_at = match show {
            Show::Pasted => Some(Instant::now() + PASTED_TIME),
            Show::Problem(_) => Some(Instant::now() + PROBLEM_TIME),
            _ => None,
        };
        let _ = self.pill.send(show);
        self.flow.push("dictation-state-changed", &json!({ "state": state }));
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::Shortcut(signal) => self.shortcut(signal),
            Event::ShortcutFailed => {
                self.flow.log.error("Windows did not let Flowstate listen for the shortcut.");
                self.show(Show::Problem("The shortcut could not be set up. Restart Flowstate.".into()));
            }
            Event::TestRun(reply) => self.begin_test(reply),
            Event::Cancel => self.cancel(),
            Event::MicStarted => {
                if let Some(session) = &mut self.session {
                    session.started = true;
                    if session.shown && !session.released {
                        self.show(Show::Listening);
                    }
                }
            }
            Event::MicFailed(message) => self.fail(&message),
            Event::Recorded(audio) => {
                if let Some(session) = &mut self.session {
                    session.job.spoken_ms = audio.milliseconds();
                    session.job.capture_ms = milliseconds(session.job.released);
                    let _ = self.flow.speech.send(speech::Request::Transcribe(audio));
                }
            }
            Event::Transcribed(result) => self.transcribed(result),
            Event::Pasting => self.show(Show::Pasted),
            Event::Finished(Ok(())) => {
                // The pill has its own time to say "Pasted".
                if self.hide_at.is_none() {
                    self.show(Show::Nothing);
                }
                self.session = None;
            }
            Event::Finished(Err(message)) => self.fail(&message),
        }
    }

    fn can_begin(&self) -> bool {
        self.session.is_none() && self.flow.enabled.load(Ordering::Relaxed) && self.flow.model.is_ready()
    }

    fn device(&self) -> Option<String> {
        lock(&self.flow.config).device()
    }

    fn shortcut(&mut self, signal: Signal) {
        match signal {
            Signal::Arm => {
                if self.can_begin() {
                    let _ = self.flow.mic.send(mic::Request::Arm(self.device()));
                }
            }
            Signal::Disarm => {
                if self.session.is_none() {
                    let _ = self.flow.mic.send(mic::Request::Disarm);
                }
            }
            Signal::Down => {
                if self.can_begin() {
                    hotkey::keep_menus_closed();
                    self.begin(Target::current(), None);
                }
            }
            Signal::Up => {
                let Some(session) = self.session.as_ref().filter(|s| !s.released && s.test.is_none()) else {
                    return;
                };
                if session.began.elapsed() < SHORTEST_HOLD {
                    self.cancel();
                } else {
                    self.release();
                }
            }
            Signal::Rebound(result) => self.rebound(result),
        }
    }

    fn rebound(&self, result: Result<Vec<String>, String>) {
        let answer = result.and_then(|chord| {
            self.flow
                .save_config(&json!({ "hotkey": { "chord": chord } }))
                .map(|_| chord)
                .map_err(|error| format!("The shortcut could not be saved: {error}"))
        });
        let answer = match answer {
            Ok(chord) => json!({ "status": "accepted", "chord": chord }),
            Err(reason) => json!({ "status": "rejected", "reason": reason }),
        };
        self.flow.push("hotkey-rebind-result", &answer);
    }

    fn begin(&mut self, target: Target, test: Option<TestReply>) {
        let now = Instant::now();
        self.session = Some(Session {
            job: Job {
                id: time::new_id(),
                target,
                released: now,
                spoken_ms: 0,
                capture_ms: 0.0,
                cancelled: Arc::default(),
            },
            shown: test.is_some(),
            test,
            began: now,
            started: false,
            released: false,
        });
        let _ = self.flow.mic.send(mic::Request::Begin(self.device()));
        // The model may have been put away. It loads while the person talks.
        let _ = self.flow.speech.send(speech::Request::Load);
    }

    fn begin_test(&mut self, reply: TestReply) {
        let problem = if !self.flow.model.is_ready() {
            "Speech recognition is still loading."
        } else if self.session.is_some() {
            "A test dictation is already running."
        } else {
            self.begin(Target::default(), Some(reply));
            return self.show(Show::Listening);
        };
        let _ = reply.send(Err(problem.into()));
    }

    fn release(&mut self) {
        if let Some(session) = &mut self.session {
            session.released = true;
            session.shown = true;
            session.job.released = Instant::now();
            let _ = self.flow.mic.send(mic::Request::Finish);
            self.show(Show::Working);
        }
    }

    fn cancel(&mut self) {
        let Some(session) = &self.session else { return };
        let shown = session.shown;
        if session.released {
            // Its result is on the way and is thrown away when it arrives.
            session.job.cancelled.store(true, Ordering::Release);
        } else {
            let _ = self.flow.mic.send(mic::Request::Cancel);
            if let Some(reply) = &session.test {
                let _ = reply.send(Err("The test was stopped.".into()));
            }
            self.session = None;
        }
        if shown {
            self.show(Show::Nothing);
        }
    }

    fn fail(&mut self, message: &str) {
        let Some(session) = self.session.take() else { return };
        if session.job.cancelled.load(Ordering::Acquire) {
            return;
        }
        if let Some(reply) = session.test {
            let _ = reply.send(Err(message.into()));
            return self.show(Show::Nothing);
        }
        self.flow.log.error(&format!("Dictation failed: {message}"));
        self.show(Show::Problem(message.chars().take(120).collect()));
    }

    fn transcribed(&mut self, result: Result<Transcript, String>) {
        let Some(session) = &self.session else { return };
        if session.job.cancelled.load(Ordering::Acquire) {
            self.session = None;
            return;
        }
        let transcript = match result {
            Ok(transcript) if !transcript.text.is_empty() => transcript,
            Ok(_) if session.test.is_some() => {
                return self.fail("No speech was detected. Try again a little closer to the microphone.");
            }
            Ok(_) => return self.fail(NOTHING_HEARD),
            Err(message) => return self.fail(&message),
        };
        if let Some(reply) = &session.test {
            let _ = reply.send(Ok(json!({ "text": transcript.text, "lang": transcript.lang })));
            self.session = None;
            return self.show(Show::Nothing);
        }
        let (flow, job) = (self.flow.clone(), session.job.clone());
        thread::spawn(move || {
            let result = finish(&flow, &job, transcript);
            let _ = flow.events.send(Event::Finished(result));
        });
    }
}

impl Session {
    fn limit(&self) -> Duration {
        if self.test.is_some() { TEST_TIME } else { LONGEST_HOLD }
    }
}

/// Clean up, save, paste, and only then the bookkeeping.
fn finish(flow: &Arc<Flow>, job: &Job, transcript: Transcript) -> Result<(), String> {
    let target = &job.target;
    let snippets = lock(&flow.snippets).list().to_vec();
    let terms = lock(&flow.dictionary).terms().to_vec();
    let options = pipeline::Options {
        snippets: &snippets,
        terms: &terms,
        language: &transcript.lang,
        executable: &target.path,
    };
    let done = pipeline::run(&transcript.text, &options, |text| {
        cleanup::run(flow, text, &transcript.lang, &target.path, &terms)
    });
    if job.cancelled.load(Ordering::Acquire) {
        return Ok(());
    }

    let cleaned = &done.cleanup;
    let some = |text: &str| Some(text.to_string()).filter(|text| !text.is_empty());
    let saved = lock(&flow.history).add(&Entry {
        id: job.id.clone(),
        created_at: time::now_ms(),
        raw: done.raw.clone(),
        snippets: done.snippets.clone(),
        llm: done.llm.clone(),
        dictionary: done.dictionary.clone(),
        language: transcript.lang.clone(),
        exe: some(target.exe()),
        title: some(&target.title),
        duration_ms: job.spoken_ms,
        vad_ms: 0.0,
        asr_ms: transcript.infer_ms,
        llm_ms: cleaned.ms,
        usage: cleaned.usage,
        provider: cleaned.provider.clone(),
        model: cleaned.model.clone(),
        cleanup_applied: cleaned.applied,
        cleanup_reason: cleaned.reason.clone(),
    });
    let started = Instant::now();
    let injection = match &saved {
        Ok(()) => insert(flow, &done.dictionary, target),
        Err(error) => {
            flow.log.error(&format!("The history could not be written: {error}"));
            Err(paste::NOT_SAVED)
        }
    };
    if injection.is_ok() {
        let _ = flow.events.send(Event::Pasting);
    }
    let paste_ms = milliseconds(started);
    let total_ms = milliseconds(job.released);

    let outcome = paste::outcome(injection);
    flow.push(
        "dictation-result",
        &json!({
            "text": done.dictionary,
            "rawText": done.raw,
            "lang": transcript.lang,
            "cleanup": { "reason": cleaned.reason, "cleanupApplied": cleaned.applied },
            "injection": outcome,
        }),
    );
    if saved.is_ok() {
        let code = outcome["code"].as_str();
        let mut results = vec![lock(&flow.history).outcome(&job.id, code, injection.is_ok(), paste_ms, total_ms)];
        if !done.used_snippets.is_empty() {
            results.push(lock(&flow.snippets).record_uses(&done.used_snippets));
        }
        if !done.used_terms.is_empty() {
            results.push(lock(&flow.dictionary).record_corrections(&done.used_terms));
        }
        for error in results.into_iter().filter_map(Result::err) {
            flow.log.error(&format!("A counter could not be saved: {error}"));
        }
    }
    flow.log.note(&format!(
        "Dictation: spoken={}ms capture={}ms speech={}ms cleanup={}ms ({}) paste={paste_ms}ms total={total_ms}ms",
        job.spoken_ms, job.capture_ms, transcript.infer_ms, cleaned.ms, cleaned.reason
    ));
    if matches!(cleaned.reason.as_str(), "missing-key" | "not-configured") {
        explain_once(flow);
    }
    injection.map_err(|problem| problem.message.into())
}

/// Into the window where dictation started. In our own Scratchpad the page
/// puts it in at its cursor, which needs no clipboard.
fn insert(flow: &Flow, text: &str, target: &Target) -> Result<(), Problem> {
    let ours = target.process == std::process::id();
    if !ours || !flow.scratchpad_open.load(Ordering::Relaxed) {
        return paste::paste(text, target);
    }
    if !flow.window_open() {
        return Err(paste::SCRATCHPAD_GONE);
    }
    flow.push("scratch-insert", &json!(text));
    Ok(())
}

/// Without a cleanup key the words come out as they were said. Say so kindly,
/// one single time, so it does not look like a bug.
fn explain_once(flow: &Arc<Flow>) {
    if lock(&flow.config).get()["ui"]["notices"]["rawTranscript"] == true {
        return;
    }
    if let Err(error) = flow.save_config(&json!({ "ui": { "notices": { "rawTranscript": true } } })) {
        flow.log.error(&error);
    }
    thread::spawn(|| {
        system::notify(
            "Flowstate pasted your words as heard",
            "Add a cleanup key in Settings to also fix punctuation and filler words. \
             Your speech never leaves this PC.",
        );
    });
}
