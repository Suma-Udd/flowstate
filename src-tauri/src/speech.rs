//! Starts the speech process when it is needed and ends it when nobody has
//! dictated for a while, which gives its memory back.

use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

use crate::asr::{Reply, Transcript, LANGUAGES, LINE_PREFIX};
use crate::dictation::Event;
use crate::flow::{lock, model_store, Flow};
use crate::mic::Audio;

pub const WORKER_FLAG: &str = "--speech-worker";

pub enum Request {
    Load,
    Transcribe(Audio),
    /// Wait again with the time that is set now.
    SettingsChanged,
    /// End it now and say when it is gone. An update has to replace its file.
    Stop(Sender<()>),
}

struct Worker {
    child: Child,
    output: BufReader<ChildStdout>,
}

impl Worker {
    fn start() -> Result<Self, String> {
        let exe = std::env::current_exe().map_err(|error| error.to_string())?;
        let mut child = Command::new(exe)
            .arg(WORKER_FLAG)
            .arg(model_store().model())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|error| format!("Speech recognition could not start: {error}"))?;
        let output = BufReader::new(child.stdout.take().ok_or("no output")?);
        let mut worker = Self { child, output };
        match worker.read()? {
            Reply::Ready => Ok(worker),
            Reply::Failed(error) => Err(error),
            Reply::Done(_) => Err("Speech recognition answered out of turn.".into()),
        }
    }

    fn read(&mut self) -> Result<Reply, String> {
        let mut line = String::new();
        loop {
            line.clear();
            let count = self
                .output
                .read_line(&mut line)
                .map_err(|error| error.to_string())?;
            if count == 0 {
                return Err("Speech recognition stopped unexpectedly.".into());
            }
            if let Some(json) = line.trim_end().strip_prefix(LINE_PREFIX) {
                return serde_json::from_str(json).map_err(|error| error.to_string());
            }
        }
    }

    fn transcribe(&mut self, audio: &Audio, languages: &[String]) -> Result<Transcript, String> {
        let bits = LANGUAGES
            .iter()
            .enumerate()
            .filter(|(_, language)| languages.iter().any(|on| on == *language))
            .fold(0u32, |bits, (index, _)| bits | 1 << index);
        let mut request = Vec::with_capacity(12 + audio.samples.len() * 4);
        request.extend(audio.rate.to_le_bytes());
        request.extend(bits.to_le_bytes());
        request.extend((audio.samples.len() as u32).to_le_bytes());
        for sample in &audio.samples {
            request.extend(sample.to_le_bytes());
        }
        let input = self.child.stdin.as_mut().ok_or("no input")?;
        input
            .write_all(&request)
            .and_then(|()| input.flush())
            .map_err(|_| "Speech recognition stopped unexpectedly.")?;
        match self.read()? {
            Reply::Done(transcript) => Ok(transcript),
            Reply::Failed(error) => Err(error),
            Reply::Ready => Err("Speech recognition answered out of turn.".into()),
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// `None` keeps the model in memory.
fn unload_after(flow: &Flow) -> Option<Duration> {
    let minutes = lock(&flow.config).number("asr", "unloadAfterMinutes");
    u64::try_from(minutes).ok().filter(|minutes| *minutes > 0).map(|minutes| Duration::from_secs(minutes * 60))
}

pub fn run(flow: &Flow, requests: Receiver<Request>) {
    let mut worker: Option<Worker> = None;
    loop {
        let limit = worker.as_ref().and_then(|_| unload_after(flow));
        let request = match limit {
            Some(limit) => requests.recv_timeout(limit),
            None => requests.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let request = match request {
            Ok(request) => request,
            Err(RecvTimeoutError::Timeout) => {
                worker = None;
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return,
        };
        match request {
            Request::SettingsChanged => {}
            Request::Stop(done) => {
                worker = None;
                let _ = done.send(());
            }
            Request::Load => {
                if worker.is_none() {
                    match Worker::start() {
                        Ok(started) => worker = Some(started),
                        Err(error) => flow.log.error(&error),
                    }
                }
            }
            Request::Transcribe(audio) => {
                let languages = lock(&flow.config).languages();
                let transcribe = |worker: &mut Option<Worker>| {
                    if worker.is_none() {
                        *worker = Some(Worker::start()?);
                    }
                    let result = worker.as_mut().expect("started above").transcribe(&audio, &languages);
                    if result.is_err() {
                        *worker = None;
                    }
                    result
                };
                // One more try with a fresh process, then it is a real error.
                let result = transcribe(&mut worker).or_else(|error| {
                    flow.log.error(&error);
                    transcribe(&mut worker)
                });
                let _ = flow.events.send(Event::Transcribed(result));
            }
        }
    }
}
