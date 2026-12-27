//! Starts the speech process when needed and ends it after 15 quiet minutes,
//! like the current app.

use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

use crate::asr::{Reply, Transcript, LINE_PREFIX};
use crate::dictation::Event;
use crate::mic::Audio;
use crate::model;

const UNLOAD_AFTER: Duration = Duration::from_secs(15 * 60);

pub enum Request {
    Load,
    Transcribe(Audio),
}

struct Worker {
    child: Child,
    output: BufReader<ChildStdout>,
}

impl Worker {
    fn start() -> Result<Self, String> {
        let directory = model::locate().ok_or("The speech model is not downloaded yet.")?;
        let exe = std::env::current_exe().map_err(|error| error.to_string())?;
        let mut child = Command::new(exe)
            .arg("--speech-worker")
            .arg(directory)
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

    fn transcribe(&mut self, audio: &Audio) -> Result<Transcript, String> {
        let mut request = Vec::with_capacity(8 + audio.samples.len() * 4);
        request.extend(audio.rate.to_le_bytes());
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

pub fn run(commands: Receiver<Request>, events: Sender<Event>) {
    let mut worker: Option<Worker> = None;
    loop {
        let command = if worker.is_some() {
            match commands.recv_timeout(UNLOAD_AFTER) {
                Ok(command) => command,
                Err(RecvTimeoutError::Timeout) => {
                    worker = None;
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match commands.recv() {
                Ok(command) => command,
                Err(_) => return,
            }
        };

        if worker.is_none() {
            match Worker::start() {
                Ok(started) => worker = Some(started),
                Err(error) => {
                    let event = match command {
                        Request::Load => Event::SpeechFailed(error),
                        Request::Transcribe(_) => Event::Transcribed(Err(error)),
                    };
                    let _ = events.send(event);
                    continue;
                }
            }
        }
        match command {
            Request::Load => {
                let _ = events.send(Event::SpeechReady);
            }
            Request::Transcribe(audio) => {
                let result = worker.as_mut().expect("started above").transcribe(&audio);
                if result.is_err() {
                    worker = None;
                }
                let _ = events.send(Event::Transcribed(result));
            }
        }
    }
}
