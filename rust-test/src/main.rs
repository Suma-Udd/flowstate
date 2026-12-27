#![windows_subsystem = "windows"]

//! A small test of Flowstate in Rust. It shares no code, settings or history
//! with the real app. The one thing it may read from it is the speech model,
//! so that 520 MB are not downloaded twice.

#[cfg(not(windows))]
compile_error!("This test app only runs on Windows.");

mod app;
mod asr;
mod compare;
mod dictation;
mod hotkey;
mod language;
mod mic;
mod model;
mod paste;
mod pill;
mod proc;
mod speech;

use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let value = |name: &str| {
        args.iter()
            .position(|arg| arg == name)
            .and_then(|at| args.get(at + 1))
            .cloned()
    };

    if let Some(dir) = value("--speech-worker") {
        asr::run_worker(&PathBuf::from(dir));
    } else if args.iter().any(|arg| arg == "--compare") {
        compare::run(compare::Options {
            flowstate: value("--flowstate").map(PathBuf::from),
            wait_for: value("--wait-for").and_then(|pid| pid.parse().ok()),
            reopen: !args.iter().any(|arg| arg == "--no-reopen"),
        });
    } else if let Some(wav) = value("--transcribe") {
        // For the automatic check: the text goes to a file, because a windowed
        // program has no console to print to.
        let out = value("--out").unwrap_or_else(|| "transcript.json".into());
        let result = asr::transcribe_file(&wav);
        let ok = result.is_ok();
        let json = match result {
            Ok(done) => serde_json::to_string(&done).unwrap_or_default(),
            Err(error) => serde_json::json!({ "error": error }).to_string(),
        };
        let _ = std::fs::write(out, json);
        std::process::exit(if ok { 0 } else { 1 });
    } else if args.iter().any(|arg| arg == "--download-model") {
        let result = model::download(|_| {});
        std::process::exit(if result.is_ok() { 0 } else { 1 });
    } else {
        app::run();
    }
}
