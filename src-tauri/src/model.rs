//! Keeps track of the speech model and downloads it in the background.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use flowstate_core::model::{Answer, Phase, State, Stop, Store};
use serde_json::Value;

use crate::flow::{lock, Flow};
use crate::{screens, speech, system};

pub struct Model {
    store: Store,
    state: Mutex<State>,
    cancelled: AtomicBool,
}

impl Model {
    pub fn new(store: Store) -> Self {
        let state = store.inspect();
        Self {
            store,
            state: Mutex::new(state),
            cancelled: AtomicBool::new(false),
        }
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn phase(&self) -> Phase {
        lock(&self.state).phase
    }

    pub fn is_ready(&self) -> bool {
        self.phase() == Phase::Ready
    }

    pub fn view(&self) -> Value {
        lock(&self.state).json(self.store.directory())
    }

    /// True when there was a download to stop. What is there already is kept.
    pub fn cancel(&self) -> bool {
        let running = self.phase() == Phase::Downloading;
        if running {
            self.cancelled.store(true, Ordering::Release);
        }
        running
    }
}

fn set(flow: &Flow, state: State) {
    *lock(&flow.model.state) = state;
    flow.push("model-progress", &flow.model.view());
}

fn fetch(url: &str, from: u64) -> Result<Answer, String> {
    let answer = system::web_agent(None)
        .get(url)
        .header("Range", format!("bytes={from}-"))
        .call()
        .map_err(|error| format!("The speech model could not be downloaded: {error}"))?;
    let status = answer.status().as_u16();
    if !matches!(status, 200 | 206) {
        return Err(format!("The speech model could not be downloaded: the server answered {status}."));
    }
    Ok(Answer {
        resumed: status == 206,
        body: Box::new(answer.into_body().into_with_config().limit(u64::MAX).reader()),
    })
}

/// Starts the download, or does nothing when it is running or done.
pub fn download(flow: &Arc<Flow>) {
    {
        let mut state = lock(&flow.model.state);
        if matches!(
            state.phase,
            Phase::Ready | Phase::Downloading | Phase::Verifying | Phase::Installing
        ) {
            return;
        }
        *state = State::new(Phase::Downloading, 0, None);
        flow.model.cancelled.store(false, Ordering::Release);
    }
    let flow = flow.clone();
    thread::spawn(move || {
        let mut shown: Option<(Phase, Instant)> = None;
        let result = flow.model.store.download(fetch, |phase, received| {
            let due = shown.is_none_or(|(last, at)| last != phase || at.elapsed() > Duration::from_millis(100));
            if due {
                shown = Some((phase, Instant::now()));
                set(&flow, State::new(phase, received, None));
            }
            !flow.model.cancelled.load(Ordering::Acquire)
        });
        let state = match result {
            Ok(()) => flow.model.store.inspect(),
            Err(Stop::Cancelled) => {
                let received = lock(&flow.model.state).received;
                State::new(Phase::Cancelled, received, None)
            }
            Err(Stop::Failed(message)) => {
                flow.log.error(&message);
                let received = lock(&flow.model.state).received;
                State::new(Phase::Error, received, Some(message))
            }
        };
        let ready = state.phase == Phase::Ready;
        set(&flow, state);
        if ready {
            let _ = flow.speech.send(speech::Request::Load);
            screens::close_model(&flow);
        }
    });
}
