//! What every part of the app shares.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;
use std::sync::{Mutex, MutexGuard};

use flowstate_core::config::{self, Config};
use flowstate_core::dictionary::Dictionary;
use flowstate_core::error_log::ErrorLog;
use flowstate_core::history::History;
use flowstate_core::model as model_files;
use flowstate_core::scratchpad::Scratchpad;
use flowstate_core::snippets::Snippets;
use serde_json::Value;
use tauri::{AppHandle, Manager};

use crate::dictation::Event;
use crate::{hotkey, mic, model, screens, speech, system, updater};

pub struct Flow {
    pub app: AppHandle,
    pub log: ErrorLog,
    pub config: Mutex<Config>,
    pub dictionary: Mutex<Dictionary>,
    pub snippets: Mutex<Snippets>,
    pub scratchpad: Mutex<Scratchpad>,
    /// The Scratchpad is on screen, so words said there go in at its cursor.
    pub scratchpad_open: AtomicBool,
    pub history: Mutex<History>,
    pub model: model::Model,
    pub updater: updater::Updater,
    pub preview: mic::Preview,
    pub mic_watch: mic::Watch,
    pub window: screens::Remembered,
    pub enabled: AtomicBool,
    pub events: Sender<Event>,
    pub mic: Sender<mic::Request>,
    pub speech: Sender<speech::Request>,
}

/// A thread that failed while holding a lock must not stop the others.
pub fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// `FLOWSTATE_DATA_DIR` keeps tests away from the real settings and history.
pub fn data_directory() -> PathBuf {
    std::env::var_os("FLOWSTATE_DATA_DIR")
        .or_else(|| std::env::var_os("APPDATA"))
        .map_or_else(std::env::temp_dir, PathBuf::from)
        .join("flowstate")
}

pub fn local_directory() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map_or_else(std::env::temp_dir, PathBuf::from)
        .join("flowstate")
}

pub fn model_store() -> model_files::Store {
    model_files::Store::new(local_directory().join("models"))
}

impl Flow {
    /// News for the open window. With no window open there is nobody to tell.
    pub fn push(&self, channel: &str, payload: &Value) {
        for label in [screens::MAIN, screens::MODEL] {
            if let Some(window) = self.app.get_webview_window(label) {
                let _ = window.eval(format!("window.flowPush && window.flowPush('{channel}', {payload})"));
            }
        }
    }

    pub fn window_open(&self) -> bool {
        self.app.get_webview_window(screens::MAIN).is_some()
    }

    /// Checks, saves and applies a change from the settings screen.
    pub fn change_config(&self, patch: &Value) -> Result<Value, String> {
        let patch = config::validate(patch)?;
        let autostart = patch["system"]["autostart"].as_bool();
        let before = lock(&self.config).flag("system", "autostart");
        if let Some(on) = autostart {
            system::set_autostart(on)?;
        }
        self.save_config(&patch).inspect_err(|_| {
            if autostart.is_some() {
                let _ = system::set_autostart(before);
            }
        })
    }

    pub fn save_config(&self, patch: &Value) -> Result<Value, String> {
        let saved = lock(&self.config).update(patch)?.clone();
        if patch.get("hotkey").is_some() {
            hotkey::set_chord(lock(&self.config).chord());
        }
        if patch.get("asr").is_some() {
            let _ = self.speech.send(speech::Request::SettingsChanged);
        }
        if let Some(days) = patch["history"]["retentionDays"].as_i64() {
            if let Err(error) = lock(&self.history).set_retention(days) {
                self.log.error(&error);
            }
        }
        if patch["ui"].get("theme").is_some() {
            screens::apply_theme(self);
        }
        let public = config::public(&saved);
        self.push("config-changed", &public);
        Ok(public)
    }
}
