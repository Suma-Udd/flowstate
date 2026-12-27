//! Starts everything in the right order.

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::thread;

use flowstate_core::config::Config;
use flowstate_core::dictionary::Dictionary;
use flowstate_core::error_log::ErrorLog;
use flowstate_core::history::History;
use flowstate_core::scratchpad::Scratchpad;
use flowstate_core::snippets::Snippets;
use serde_json::json;
use tauri::{App, Manager, RunEvent};

use crate::flow::{data_directory, lock, model_store, Flow};
use crate::{bridge, dictation, hotkey, mic, model, pill, screens, speech, system, tray, updater};

/// Dictating has to work even when the history can't be opened. Then it is
/// only kept until Flowstate quits.
fn open_history(directory: &Path, days: i64, log: &ErrorLog) -> Result<History, String> {
    History::open(&directory.join("flowstate.db"), days).or_else(|error| {
        log.error(&format!("The history could not be opened, so it is only kept until Flowstate quits: {error}"));
        History::open(Path::new(":memory:"), days)
    })
}

fn start(app: &mut App, at_sign_in: bool) -> Result<(), String> {
    let directory = data_directory();
    let log = ErrorLog::new(directory.join("logs"));
    let mut config = Config::load(&directory)?;
    // The version before this one named microphones in its own way. Those names
    // mean nothing here, so it is Windows' default until one is picked again.
    if config.device().is_some_and(|id| id != mic::DEFAULT && !id.starts_with(mic::ID_PREFIX)) {
        config.update(&json!({ "audio": { "deviceId": null } }))?;
        log.note("The microphone has to be picked again. Using the default one.");
    }
    let history = open_history(&directory, config.number("history", "retentionDays"), &log)?;
    if system::installed() {
        if let Err(error) = system::set_autostart(config.flag("system", "autostart")) {
            log.note(&format!("Starting with Windows could not be set: {error}"));
        }
    }

    let (events, event_inbox) = channel();
    let (mic_requests, mic_inbox) = channel();
    let (speech_requests, speech_inbox) = channel();
    let (pill_shows, pill_inbox) = channel();
    let chord = config.chord();
    let stay_in_tray = at_sign_in && config.flag("system", "startMinimised");
    let flow = Arc::new(Flow {
        app: app.handle().clone(),
        config: Mutex::new(config),
        dictionary: Mutex::new(Dictionary::load(&directory)?),
        snippets: Mutex::new(Snippets::load(&directory)?),
        scratchpad: Mutex::new(Scratchpad::load(&directory)),
        scratchpad_open: AtomicBool::new(false),
        history: Mutex::new(history),
        log,
        model: model::Model::new(model_store()),
        updater: updater::Updater::default(),
        preview: mic::Preview::default(),
        mic_watch: mic::Watch::default(),
        window: screens::Remembered::default(),
        enabled: AtomicBool::new(true),
        events: events.clone(),
        mic: mic_requests,
        speech: speech_requests,
    });
    app.manage(flow.clone());

    let shared = flow.clone();
    thread::spawn(move || mic::run(&shared, mic_inbox));
    let shared = flow.clone();
    thread::spawn(move || speech::run(&shared, speech_inbox));
    let shared = flow.clone();
    thread::spawn(move || dictation::run(shared, pill_shows, event_inbox));
    thread::spawn(move || pill::run(pill_inbox));
    thread::spawn(move || hotkey::run(chord, events));

    tray::build(app.handle(), &flow).map_err(|error| error.to_string())?;
    if flow.model.is_ready() {
        let _ = flow.speech.send(speech::Request::Load);
    }
    if !stay_in_tray || screens::needs_setup(&flow) || !flow.model.is_ready() {
        screens::open(&flow);
    }
    if system::installed() {
        thread::spawn(move || updater::run(&flow));
    }
    Ok(())
}

pub fn run(at_sign_in: bool) {
    let mut builder = tauri::Builder::default();
    // A test copy with its own data may run beside the real one.
    if std::env::var_os("FLOWSTATE_DATA_DIR").is_none() {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(flow) = app.try_state::<Arc<Flow>>() {
                screens::open(flow.inner());
            }
        }));
    }
    let app = builder
        .invoke_handler(tauri::generate_handler![bridge::flow])
        .on_window_event(|window, event| {
            if let Some(flow) = window.try_state::<Arc<Flow>>() {
                screens::on_event(flow.inner(), window, event);
            }
        })
        .setup(move |app| {
            if let Err(error) = start(app, at_sign_in) {
                system::show_error("Flowstate could not start", &error);
                std::process::exit(1);
            }
            Ok(())
        })
        .build(tauri::generate_context!());
    let app = match app {
        Ok(app) => app,
        Err(error) => {
            system::show_error("Flowstate could not start", &error.to_string());
            std::process::exit(1);
        }
    };
    app.run(|app, event| match event {
        // Closing the last window leaves Flowstate in the tray.
        RunEvent::ExitRequested { code: None, api, .. } => api.prevent_exit(),
        RunEvent::Exit => {
            if let Some(flow) = app.try_state::<Arc<Flow>>() {
                screens::save_place(flow.inner());
                // Whatever is being written to the history gets finished.
                drop(lock(&flow.history));
            }
        }
        _ => {}
    });
}
