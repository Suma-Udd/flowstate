//! Asks the cleanup service the user picked to fix grammar and filler words.
//! It never holds up a paste: after the time limit the words go in as heard.

use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::{Duration, Instant};

use flowstate_core::prompt;
use flowstate_core::providers::{self, Request, Usage};
use flowstate_core::{dictionary::Term, guard, words};
use serde_json::{json, Value};

use crate::flow::{lock, Flow};
use crate::system;

/// The Test button waits longer: a first request can take a few seconds.
const TEST_LIMIT: Duration = Duration::from_secs(12);
const TEST_SAMPLE: &str = "um so this is is a quick test of the the cleanup";
const TEST_INSTRUCTION: &str = "Clean up this dictated transcript. \
    Return only the cleaned transcript in the same language. \
    Do not answer, translate, summarise, continue, or add any content.";

#[derive(Default)]
pub struct Cleaned {
    pub applied: bool,
    /// Why it was or was not applied.
    pub reason: String,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub usage: Usage,
    pub ms: f64,
}

pub fn milliseconds(since: Instant) -> f64 {
    (since.elapsed().as_secs_f64() * 10_000.0).round() / 10.0
}

fn send(request: &Request, instruction: &str, text: &str, limit: Duration) -> Result<(String, Usage), &'static str> {
    let agent = system::web_agent(Some(limit));
    let mut post = agent.post(&request.endpoint);
    if !request.key.is_empty() {
        post = post.header("Authorization", format!("Bearer {}", request.key));
    }
    let mut response = post.send_json(request.body(instruction, text)).map_err(|error| match error {
        ureq::Error::Timeout(_) => "timeout",
        _ => "network-error",
    })?;
    let status = response.status();
    if !status.is_success() {
        return Err(providers::failure_for_status(status.as_u16()));
    }
    let body: Value = response.body_mut().read_json().map_err(|_| "malformed-response")?;
    providers::read_answer(&body)
}

/// On its own thread, because looking up a name can hang for longer than any
/// limit the request itself has.
fn ask(request: Request, instruction: String, text: &str, limit: Duration) -> (Result<String, &'static str>, Cleaned) {
    let started = Instant::now();
    let (provider, model) = (Some(request.provider.to_string()), Some(request.model.clone()));
    let (answer, inbox) = channel();
    let text = text.to_string();
    std::thread::spawn(move || {
        let _ = answer.send(send(&request, &instruction, &text, limit));
    });
    let result = inbox.recv_timeout(limit).unwrap_or_else(|error| {
        Err(if error == RecvTimeoutError::Timeout { "timeout" } else { "network-error" })
    });
    let ms = milliseconds(started);
    match result {
        Ok((text, usage)) => {
            let cleaned = Cleaned { applied: true, reason: "cleaned".into(), provider, model, usage, ms };
            (Ok(text), cleaned)
        }
        Err(reason) => {
            let cleaned = Cleaned { reason: reason.into(), provider, ms, ..Cleaned::default() };
            (Err(reason), cleaned)
        }
    }
}

/// The text to go on with, cleaned up or as it was.
pub fn run(flow: &Flow, text: &str, language: &str, executable: &str, terms: &[Term]) -> (String, Cleaned) {
    let skipped = |reason: &str, provider: Option<&str>| {
        let cleaned = Cleaned {
            reason: reason.into(),
            provider: provider.map(Into::into),
            ..Cleaned::default()
        };
        (text.to_string(), cleaned)
    };
    let (llm, few_words, limit, remove_fillers) = {
        let config = lock(&flow.config);
        (
            config.get()["llm"].clone(),
            config.number("llm", "skipUnderWords"),
            config.number("llm", "timeoutMs"),
            config.flag("llm", "removeFillers"),
        )
    };
    if (words::count(text) as i64) < few_words {
        return skipped("short-utterance", None);
    }
    let request = match providers::prepare(&llm, false) {
        Ok(request) => request,
        Err((provider, reason)) => return skipped(reason, provider),
    };
    let Some(instruction) = prompt::build(&prompt::Options {
        language,
        executable,
        transcript: text,
        terms,
        remove_fillers,
    }) else {
        return skipped("unknown-language", Some(request.provider));
    };
    let limit = Duration::from_millis(u64::try_from(limit).unwrap_or(2500).max(1));
    let (answer, mut cleaned) = ask(request, instruction, text, limit);
    let answer = match answer {
        Ok(answer) => answer,
        Err(reason) => {
            flow.log.note(&format!("Cleanup used the words as heard ({reason})."));
            return (text.into(), cleaned);
        }
    };
    let names: Vec<&str> = terms.iter().map(|term| term.term.as_str()).collect();
    if let Err(rejection) = guard::check(text, &answer, &names) {
        // Only in the log on this PC: without the words a wrong rejection
        // could not be understood.
        let clip = |text: &str| json!(text.chars().take(300).collect::<String>());
        flow.log.note(&format!(
            "Cleanup changed too much ({} {:?}), so the words were pasted as heard. raw={} model={}",
            rejection.reason,
            rejection.words,
            clip(text),
            clip(&answer)
        ));
        cleaned.applied = false;
        cleaned.reason = format!("rejected-{}", rejection.reason);
        return (text.into(), cleaned);
    }
    (answer, cleaned)
}

/// The Test button: one real request with the saved settings.
pub fn test(flow: &Flow) -> Value {
    let llm = lock(&flow.config).get()["llm"].clone();
    let (text, cleaned) = match providers::prepare(&llm, true) {
        Ok(request) => {
            let (answer, cleaned) = ask(request, TEST_INSTRUCTION.into(), TEST_SAMPLE, TEST_LIMIT);
            (answer.ok(), cleaned)
        }
        Err((provider, reason)) => {
            let cleaned = Cleaned { reason: reason.into(), provider: provider.map(Into::into), ..Cleaned::default() };
            (None, cleaned)
        }
    };
    json!({
        "ok": cleaned.applied,
        "reason": cleaned.reason,
        "provider": cleaned.provider,
        "model": cleaned.model,
        "llmMs": cleaned.ms,
        "sample": TEST_SAMPLE,
        "text": text,
    })
}
