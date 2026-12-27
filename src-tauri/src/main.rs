#![windows_subsystem = "windows"]

//! Flowstate for Windows. This crate is the part that talks to Windows; what
//! can be tested anywhere is in `core/`, the screens are in `src/renderer/`.

#[cfg(not(windows))]
compile_error!("Flowstate only runs on Windows. The tests that need no Windows are in core/.");

mod app;
mod asr;
mod bridge;
mod cleanup;
mod dictation;
mod flow;
mod hotkey;
mod mic;
mod model;
mod paste;
mod pill;
mod screens;
mod self_test;
mod speech;
mod system;
mod tray;
mod updater;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|arg| arg == speech::WORKER_FLAG) {
        asr::run_worker(args.get(1).map_or("", String::as_str));
    } else if let Some(report) = args.iter().find_map(|arg| arg.strip_prefix("--self-test=")) {
        std::process::exit(if self_test::run(report) { 0 } else { 1 });
    } else {
        app::run(args.iter().any(|arg| arg == system::AUTOSTART_FLAG));
    }
}
