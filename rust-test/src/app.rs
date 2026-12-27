//! The tray icon and the window. Closing the window really removes it, so the
//! browser part of Windows it uses goes away too.

use std::sync::mpsc::{channel, Sender};
use std::sync::Mutex;
use std::thread;

use serde::Serialize;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::webview::PageLoadEvent;
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WebviewUrl, WebviewWindowBuilder};

use crate::compare::{self, Report};
use crate::dictation::{self, Done, Update};
use crate::{hotkey, mic, model, pill, speech};

const KEEP: usize = 5;

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum ModelState {
    Missing,
    Downloading,
    Loading,
    Ready,
}

#[derive(Clone, Serialize)]
struct View {
    model: ModelState,
    percent: u32,
    problem: String,
    recent: Vec<Done>,
    report: Option<Report>,
}

struct Shared {
    view: Mutex<View>,
    speech: Sender<speech::Request>,
}

fn change(app: &AppHandle, edit: impl FnOnce(&mut View)) {
    let shared = app.state::<Shared>();
    let view = {
        let mut view = shared
            .view
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        edit(&mut view);
        view.clone()
    };
    let _ = app.emit("view", view);
}

#[tauri::command]
fn view(shared: State<Shared>) -> View {
    shared
        .view
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

#[tauri::command]
fn download_model(app: AppHandle, shared: State<Shared>) {
    {
        let mut view = shared
            .view
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if view.model != ModelState::Missing {
            return;
        }
        view.model = ModelState::Downloading;
    }
    let speech = shared.speech.clone();
    thread::spawn(move || {
        let result = model::download(|percent| {
            change(&app, |view| {
                view.percent = percent;
                view.problem.clear();
            });
        });
        change(&app, |view| match &result {
            Ok(_) => view.model = ModelState::Loading,
            Err(error) => {
                view.model = ModelState::Missing;
                view.problem = error.clone();
            }
        });
        if result.is_ok() {
            let _ = speech.send(speech::Request::Load);
        }
    });
}

#[tauri::command]
fn start_compare(app: AppHandle) -> Result<(), String> {
    if compare::installed_flowstate().is_none() {
        return Err("Flowstate is not installed on this PC.".into());
    }
    if compare::flowstate_is_running() {
        return Err("Flowstate is still running. Right-click its icon next to the clock, click Quit, then press Compare again.".into());
    }
    let own = std::env::current_exe().map_err(|error| error.to_string())?;
    std::process::Command::new(own)
        .args(["--compare", "--wait-for", &std::process::id().to_string()])
        .spawn()
        .map_err(|error| error.to_string())?;
    app.exit(0);
    Ok(())
}

fn open_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        return;
    }
    // The results may have been written while the window was closed.
    change(app, |view| view.report = compare::last_report());
    let _ = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("Flowstate Rust Test")
        .inner_size(900.0, 680.0)
        .min_inner_size(640.0, 480.0)
        .center()
        .visible(false)
        // The current app also draws without the graphics card.
        .additional_browser_args(
            "--disable-gpu --disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection",
        )
        .on_page_load(|window, payload| {
            if payload.event() == PageLoadEvent::Finished {
                let _ = window.show();
                let _ = window.set_focus();
            }
        })
        .build();
}

pub fn run() {
    let (events, inbox) = channel();
    let (to_mic, mic_requests) = channel();
    let (to_speech, speech_requests) = channel();
    let (to_pill, pill_requests) = channel();

    let ready = model::locate().is_some();
    let shared = Shared {
        view: Mutex::new(View {
            model: if ready {
                ModelState::Loading
            } else {
                ModelState::Missing
            },
            percent: 0,
            problem: String::new(),
            recent: Vec::new(),
            report: None,
        }),
        speech: to_speech.clone(),
    };

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            change(app, |view| view.report = compare::last_report());
            open_window(app);
        }))
        .manage(shared)
        .invoke_handler(tauri::generate_handler![view, download_model, start_compare])
        .setup(move |app| {
            let handle = app.handle().clone();
            thread::spawn({
                let events = events.clone();
                move || mic::run(mic_requests, events)
            });
            thread::spawn({
                let events = events.clone();
                move || speech::run(speech_requests, events)
            });
            thread::spawn(move || pill::run(pill_requests));
            thread::spawn(move || hotkey::run(events));
            if ready {
                let _ = to_speech.send(speech::Request::Load);
            }
            thread::spawn({
                let handle = handle.clone();
                move || {
                    dictation::run(inbox, to_mic, to_speech, to_pill, |update| {
                        change(&handle, |view| match update {
                            Update::SpeechReady => {
                                view.model = ModelState::Ready;
                                view.problem.clear();
                            }
                            Update::Problem(message) => view.problem = message,
                            Update::Done(done) => {
                                view.problem = done.problem.clone();
                                view.recent.insert(0, done);
                                view.recent.truncate(KEEP);
                            }
                        });
                    })
                }
            });

            let open = MenuItem::with_id(app, "open", "Open", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let mut tray = TrayIconBuilder::with_id("tray")
                .tooltip("Flowstate Rust Test")
                .menu(&Menu::with_items(app, &[&open, &quit])?)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "open" => open_window(app),
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        open_window(tray.app_handle());
                    }
                });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.build(app)?;
            open_window(&handle);
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("the app could not start");

    app.run(|_, event| {
        // No code means the last window was closed: carry on in the tray.
        if let RunEvent::ExitRequested { code: None, api, .. } = event {
            api.prevent_exit();
        }
    });
}
