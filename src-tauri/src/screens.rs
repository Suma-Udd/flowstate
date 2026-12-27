//! The windows. A closed window is gone completely, with the browser behind
//! it, so an idle Flowstate is only the small program in the tray.

use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use flowstate_core::model::Phase;
use flowstate_core::window::{self, Area, MIN_HEIGHT, MIN_WIDTH};
use serde_json::{json, Value};
use tauri::webview::PageLoadEvent;
use tauri::window::Color;
use tauri::{AppHandle, Manager, Theme, WebviewUrl, WebviewWindow, WebviewWindowBuilder, Window, WindowEvent};
use winreg::enums::HKEY_CURRENT_USER;
use winreg::RegKey;

use crate::flow::{local_directory, lock, Flow};
use crate::{model, system};

pub const MAIN: &str = "main";
/// The small window that gets the speech model, for when it went missing.
pub const MODEL: &str = "model";

const HOME: &str = "/dictation";
const WELCOME: &str = "/welcome";
pub const SETTINGS: &str = "/settings/general";

/// The screens are flat and simple, so the graphics card has nothing to win
/// here and its process costs more memory than the rest of the app.
const BROWSER_ARGUMENTS: &str =
    "--disable-gpu --disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection";

const WEBVIEW_DOWNLOAD: &str = "https://developer.microsoft.com/microsoft-edge/webview2/consumer/";

/// WebView2 ignores its own variable as soon as a program has arguments of its
/// own. The tests need it to look into the window.
fn browser_arguments() -> String {
    let more = std::env::var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS").unwrap_or_default();
    format!("{BROWSER_ARGUMENTS} {more}").trim_end().into()
}

/// Where the window was while it was not maximised.
#[derive(Default)]
pub struct Remembered(Mutex<Option<(Area, bool)>>);

fn theme_mode(flow: &Flow) -> String {
    lock(&flow.config).get()["ui"]["theme"].as_str().unwrap_or("system").into()
}

fn windows_is_dark() -> bool {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
        .and_then(|key| key.get_value::<u32, _>("AppsUseLightTheme"))
        .is_ok_and(|light| light == 0)
}

fn forced(mode: &str) -> Option<Theme> {
    match mode {
        "light" => Some(Theme::Light),
        "dark" => Some(Theme::Dark),
        _ => None,
    }
}

pub fn theme(flow: &Flow) -> Value {
    let mode = theme_mode(flow);
    let dark = match forced(&mode) {
        Some(theme) => theme == Theme::Dark,
        None => windows_is_dark(),
    };
    json!({ "mode": mode, "resolved": if dark { "dark" } else { "light" } })
}

pub fn apply_theme(flow: &Flow) {
    let theme = forced(&theme_mode(flow));
    for label in [MAIN, MODEL] {
        if let Some(window) = flow.app.get_webview_window(label) {
            let _ = window.set_theme(theme);
        }
    }
    flow.push("theme-system-changed", &self::theme(flow));
}

pub fn needs_setup(flow: &Flow) -> bool {
    !lock(&flow.config).flag("onboarding", "completed")
}

/// The window that is right now: setup, the missing model, or Home.
pub fn open(flow: &Arc<Flow>) {
    if needs_setup(flow) {
        open_page(flow, WELCOME);
    } else if flow.model.is_ready() {
        open_page(flow, HOME);
    } else {
        open_model(flow);
    }
}

fn bring_forward(window: &WebviewWindow) {
    let _ = window.unminimize();
    let _ = window.show();
    let _ = window.set_focus();
}

fn builder<'a>(flow: &'a Flow, label: &str, page: String) -> WebviewWindowBuilder<'a, tauri::Wry, AppHandle> {
    let theme = self::theme(flow);
    let background = if theme["resolved"] == "dark" { Color(0, 0, 0, 255) } else { Color(0xf3, 0xf3, 0xf4, 255) };
    // The page needs these before its own first line runs.
    let bridge = include_str!("bridge.js").replace("THEME_NOW", &theme.to_string());
    WebviewWindowBuilder::new(&flow.app, label, WebviewUrl::App(page.into()))
        .initialization_script(bridge)
        .theme(forced(&theme_mode(flow)))
        .background_color(background)
        .data_directory(local_directory().join("webview"))
        .additional_browser_args(&browser_arguments())
        .visible(false)
}

fn screens_of(app: &AppHandle) -> Vec<Area> {
    app.available_monitors()
        .unwrap_or_default()
        .iter()
        .map(|monitor| {
            let area = monitor.work_area();
            let (place, size) = (
                area.position.to_logical::<f64>(monitor.scale_factor()),
                area.size.to_logical::<f64>(monitor.scale_factor()),
            );
            Area { x: place.x as i64, y: place.y as i64, width: size.width as i64, height: size.height as i64 }
        })
        .collect()
}

/// A window can't be made on the thread that is telling us to make it, so it
/// always gets its own. One at a time: two quick clicks are one window.
fn in_background(flow: &Arc<Flow>, work: impl FnOnce(&Arc<Flow>) -> tauri::Result<()> + Send + 'static) {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let flow = flow.clone();
    thread::spawn(move || {
        let _turn = lock(&ONE_AT_A_TIME);
        if let Err(error) = work(&flow) {
            flow.log.error(&format!("A window could not be opened: {error}"));
            if tauri::webview_version().is_err() {
                system::show_error(
                    "Flowstate needs WebView2",
                    "Windows shows Flowstate's window with Microsoft Edge WebView2, which is missing on this PC. \
                     Its download page opens now. Install it, then open Flowstate again. \
                     Dictating works without it.",
                );
                let _ = system::open(WEBVIEW_DOWNLOAD);
            }
        }
    });
}

pub fn open_page(flow: &Arc<Flow>, page: &'static str) {
    in_background(flow, move |flow| {
        if let Some(window) = flow.app.get_webview_window(MAIN) {
            window.eval(format!("location.hash = '#{page}'"))?;
            bring_forward(&window);
            return Ok(());
        }
        let saved = lock(&flow.config).get()["ui"]["windowBounds"].clone();
        let bounds = window::restore(&saved, &screens_of(&flow.app));
        let mut builder = builder(flow, MAIN, format!("index.html#{page}"))
            .title("Flowstate")
            .inner_size(bounds.width as f64, bounds.height as f64)
            .min_inner_size(MIN_WIDTH as f64, MIN_HEIGHT as f64)
            .decorations(false)
            .shadow(true);
        builder = match bounds.place {
            Some((x, y)) => builder.position(x as f64, y as f64),
            None => builder.center(),
        };
        // Shown when there is something to see, never as an empty flash.
        builder
            .on_page_load(move |window, load| {
                if load.event() == PageLoadEvent::Finished {
                    if bounds.maximised {
                        let _ = window.maximize();
                    }
                    bring_forward(&window);
                }
            })
            .build()?;
        Ok(())
    });
}

pub fn open_model(flow: &Arc<Flow>) {
    in_background(flow, |flow| {
        if let Some(window) = flow.app.get_webview_window(MODEL) {
            bring_forward(&window);
            return Ok(());
        }
        let started = flow.clone();
        builder(flow, MODEL, "model-download/index.html".into())
            .title("Set up Flowstate")
            .inner_size(560.0, 500.0)
            .resizable(false)
            .maximizable(false)
            .center()
            .on_page_load(move |window, load| {
                if load.event() == PageLoadEvent::Finished {
                    bring_forward(&window);
                    model::download(&started);
                }
            })
            .build()?;
        Ok(())
    });
}

/// The model is there. A moment to read that, then the small window goes.
pub fn close_model(flow: &Flow) {
    if let Some(window) = flow.app.get_webview_window(MODEL) {
        thread::sleep(Duration::from_millis(900));
        let _ = window.close();
    }
}

fn remember(flow: &Flow, window: &Window) {
    if window.is_minimized().unwrap_or(true) {
        return;
    }
    let maximised = window.is_maximized().unwrap_or(false);
    let (Ok(size), Ok(place), Ok(scale)) = (window.inner_size(), window.outer_position(), window.scale_factor()) else {
        return;
    };
    let (size, place) = (size.to_logical::<f64>(scale), place.to_logical::<f64>(scale));
    let now = Area {
        x: place.x.round() as i64,
        y: place.y.round() as i64,
        width: size.width.round() as i64,
        height: size.height.round() as i64,
    };
    let changed = {
        let mut remembered = lock(&flow.window.0);
        let before = *remembered;
        let normal = if maximised { before.map_or(now, |(area, _)| area) } else { now };
        *remembered = Some((normal, maximised));
        before.is_some_and(|(_, was)| was != maximised)
    };
    if changed {
        flow.push("window-state-changed", &json!({ "maximised": maximised }));
    }
}

/// Where the window opens next time. Not worth bothering anybody when it
/// cannot be saved.
pub fn save_place(flow: &Flow) {
    let Some((area, maximised)) = *lock(&flow.window.0) else { return };
    let place = window::save(area, maximised);
    let mut config = lock(&flow.config);
    if config.get()["ui"]["windowBounds"] != place {
        if let Err(error) = config.update(&json!({ "ui": { "windowBounds": place } })) {
            flow.log.note(&format!("The window's place could not be saved: {error}"));
        }
    }
}

pub fn on_event(flow: &Flow, window: &Window, event: &WindowEvent) {
    if let WindowEvent::ThemeChanged(_) = event {
        return flow.push("theme-system-changed", &theme(flow));
    }
    if window.label() == MODEL {
        if let WindowEvent::CloseRequested { api, .. } = event {
            match flow.model.phase() {
                Phase::Verifying | Phase::Installing => api.prevent_close(),
                _ => {
                    flow.model.cancel();
                }
            }
        }
        return;
    }
    match event {
        WindowEvent::Resized(_) | WindowEvent::Moved(_) => remember(flow, window),
        WindowEvent::Focused(false) | WindowEvent::CloseRequested { .. } => save_place(flow),
        WindowEvent::Destroyed => {
            flow.preview.stop();
            flow.mic_watch.stop();
            flow.scratchpad_open.store(false, std::sync::atomic::Ordering::Relaxed);
            crate::hotkey::cancel_rebind();
        }
        _ => {}
    }
}
