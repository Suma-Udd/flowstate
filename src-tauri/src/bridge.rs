//! Answers what a page asks for. `bridge.js` is the other side. Every answer
//! checks what it was given: a page is never trusted, even our own.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::sync::Arc;

use flowstate_core::history::Filters;
use flowstate_core::providers;
use serde_json::{json, Value};
use tauri::{State, WebviewWindow};

use crate::dictation::Event;
use crate::flow::{lock, Flow};
use crate::{cleanup, hotkey, mic, model, paste, screens, system, updater};

const REPOSITORY: &str = "https://github.com/Suma-Udd/flowstate";
const RECENT: i64 = 20;

#[tauri::command]
pub async fn flow(
    window: WebviewWindow,
    state: State<'_, Arc<Flow>>,
    channel: String,
    args: Vec<Value>,
) -> Result<Value, String> {
    let flow = state.inner().clone();
    // Some answers wait for the network, a folder window or five seconds of
    // talking, so none of them may hold up the window.
    tauri::async_runtime::spawn_blocking(move || answer(&flow, &window, &channel, &args))
        .await
        .map_err(|error| error.to_string())?
}

fn text(args: &[Value], index: usize) -> Result<&str, String> {
    args.get(index).and_then(Value::as_str).ok_or_else(|| "A text is missing.".into())
}

fn optional_text(value: &Value) -> Option<String> {
    value.as_str().filter(|text| !text.is_empty()).map(Into::into)
}

fn whole_number(value: &Value) -> Result<Option<i64>, String> {
    match value {
        Value::Null => Ok(None),
        value => value.as_i64().filter(|n| *n >= 0).map(Some).ok_or_else(|| "That is not a number.".into()),
    }
}

/// The view of a list, with something extra in front.
fn with(mut extra: Value, view: Value) -> Value {
    if let (Some(extra), Value::Object(view)) = (extra.as_object_mut(), view) {
        extra.extend(view);
    }
    extra
}

fn versions(flow: &Flow) -> Value {
    let mut versions = system::versions(lock(&flow.config).path(), flow.log.directory());
    versions["recentErrors"] = json!(flow.log.recent());
    versions
}

fn diagnostics(versions: &Value) -> String {
    let show = |name: &str| versions[name].as_str().unwrap_or("unknown").to_string();
    let mut lines = vec![
        format!("Flowstate {}", show("appVersion")),
        format!("Speech model: {}", show("modelVersion")),
        format!("sherpa-onnx: {}", show("sherpaVersion")),
        format!("Tauri: {}", show("tauriVersion")),
        format!("WebView2: {}", show("webviewVersion")),
        format!("Machine: {}", show("platform")),
        format!("Config: {}", show("configLocation")),
        format!("Logs: {}", show("logLocation")),
        String::new(),
    ];
    let errors = versions["recentErrors"].as_array().map_or(&[][..], Vec::as_slice);
    if errors.is_empty() {
        lines.push("No errors since the app started.".into());
    } else {
        lines.push("Recent errors:".into());
        lines.extend(errors.iter().map(|error| {
            format!("  {}: {}", error["at"].as_str().unwrap_or(""), error["message"].as_str().unwrap_or(""))
        }));
    }
    lines.join("\n")
}

/// A closed list, so a page can never make Flowstate open something else.
fn document(name: &str) -> Result<String, String> {
    Ok(match name {
        "readme" => format!("{REPOSITORY}#readme"),
        "issues" => format!("{REPOSITORY}/issues"),
        "releases" => format!("{REPOSITORY}/releases"),
        "license" => format!("{REPOSITORY}/blob/main/LICENSE"),
        _ => name
            .strip_prefix("key-")
            .and_then(providers::find)
            .and_then(|provider| provider.key_url)
            .ok_or("There is no such page.")?
            .to_string(),
    })
}

fn fixture(name: &str) -> Result<Value, String> {
    let text = match name {
        "dictation" => include_str!("../../src/renderer/fixtures/dictation.json"),
        "history" => include_str!("../../src/renderer/fixtures/history.json"),
        "dictionary" => include_str!("../../src/renderer/fixtures/dictionary.json"),
        "snippets" => include_str!("../../src/renderer/fixtures/snippets.json"),
        "scratchpad" => include_str!("../../src/renderer/fixtures/scratchpad.json"),
        "insights" => include_str!("../../src/renderer/fixtures/insights.json"),
        "settings" => include_str!("../../src/renderer/fixtures/settings.json"),
        _ => return Err("There is no such page data.".into()),
    };
    serde_json::from_str(text).map_err(|error| error.to_string())
}

/// The text comes from the history, never from the page.
fn paste_again(flow: &Flow, window: &WebviewWindow, id: &str) -> Result<Value, String> {
    static BUSY: AtomicBool = AtomicBool::new(false);
    let entry = lock(&flow.history).get(id)?;
    let Some(text) = entry.as_ref().and_then(|entry| entry["text"].as_str()).filter(|text| !text.is_empty()) else {
        return Ok(json!({ "ok": false, "code": "not-found" }));
    };
    if BUSY.swap(true, Ordering::AcqRel) {
        return Ok(json!({ "ok": false, "code": "busy" }));
    }
    let result = paste::paste_again(text, || {
        let _ = window.minimize();
    });
    let _ = window.unminimize();
    BUSY.store(false, Ordering::Release);
    Ok(result)
}

fn export_scratchpad(flow: &Flow) -> Result<Value, String> {
    let Some(path) = system::ask_where_to_save("Export Scratchpad", "scratchpad.txt") else {
        return Ok(json!({ "saved": false }));
    };
    std::fs::write(&path, lock(&flow.scratchpad).text()).map_err(|error| error.to_string())?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    Ok(json!({ "saved": true, "fileName": name }))
}

fn answer(flow: &Arc<Flow>, window: &WebviewWindow, channel: &str, args: &[Value]) -> Result<Value, String> {
    let none = Value::Null;
    let first = args.first().unwrap_or(&none);
    let second = args.get(1).unwrap_or(&none);
    let period = first.as_str().unwrap_or("last7");
    let gone = |error: tauri::Error| error.to_string();

    Ok(match channel {
        "config-get" => flowstate_core::config::public(lock(&flow.config).get()),
        "config-set" => flow.change_config(first)?,

        "mics-list" => json!(mic::list()),
        "mics-watch-start" => {
            flow.mic_watch.start(flow.clone());
            json!({ "watching": true })
        }
        "mics-watch-stop" => {
            flow.mic_watch.stop();
            json!({ "watching": false })
        }
        "mic-preview-start" => {
            flow.preview.start(flow.clone(), optional_text(first));
            json!({ "watching": true })
        }
        "mic-preview-stop" => {
            flow.preview.stop();
            json!({ "watching": false })
        }

        "hotkey-get" => json!({ "chord": lock(&flow.config).chord() }),
        "hotkey-start-rebind" => {
            hotkey::start_rebind()?;
            json!({ "status": "capturing" })
        }
        "hotkey-cancel-rebind" => {
            let cancelled = hotkey::cancel_rebind();
            if cancelled {
                flow.push("hotkey-rebind-result", &json!({ "status": "cancelled" }));
            }
            json!(cancelled)
        }

        "model-status" => flow.model.view(),
        "model-download" => {
            model::download(flow);
            flow.model.view()
        }
        "model-cancel-download" => {
            let cancelled = flow.model.cancel();
            json!({ "cancelled": cancelled, "status": flow.model.view() })
        }

        "dictation-test-run" => {
            let (reply, result) = channel_pair();
            flow.events.send(Event::TestRun(reply)).map_err(|error| error.to_string())?;
            result.recv().map_err(|_| "The test was stopped.")??
        }

        "history-search" => {
            let filters = Filters {
                language: optional_text(&second["language"]),
                app: optional_text(&second["app"]),
                limit: whole_number(&second["limit"])?,
                offset: whole_number(&second["offset"])?,
            };
            json!(lock(&flow.history).search(first.as_str().unwrap_or(""), &filters)?)
        }
        "history-recent" => json!(lock(&flow.history).recent(whole_number(first)?.unwrap_or(RECENT))?),
        "history-facets" => lock(&flow.history).facets()?,
        "history-delete" => json!({ "deleted": lock(&flow.history).delete(text(args, 0)?)? }),
        "history-clear" => json!({ "cleared": true, "removed": lock(&flow.history).clear()? }),
        "history-paste" => paste_again(flow, window, text(args, 0)?)?,

        "insights-summary" => lock(&flow.history).summary(period)?,
        "insights-streak" => lock(&flow.history).streak()?,
        "insights-by-app" => lock(&flow.history).by_app(period)?,
        "insights-by-language" => lock(&flow.history).by_language(period)?,

        "dict-list" => lock(&flow.dictionary).view(),
        "dict-export" => lock(&flow.dictionary).export(),
        "dict-add" => {
            let mut dictionary = lock(&flow.dictionary);
            dictionary.add(first)?;
            dictionary.view()
        }
        "dict-update" => {
            let mut dictionary = lock(&flow.dictionary);
            dictionary.update(text(args, 0)?, second)?;
            dictionary.view()
        }
        "dict-remove" => {
            let mut dictionary = lock(&flow.dictionary);
            let removed = dictionary.remove(text(args, 0)?)?;
            with(json!({ "removed": removed }), dictionary.view())
        }
        "dict-import" => {
            let mut dictionary = lock(&flow.dictionary);
            let (added, skipped) = dictionary.import(first)?;
            with(json!({ "added": added, "skipped": skipped }), dictionary.view())
        }

        "snippets-list" => lock(&flow.snippets).view(),
        "snippets-export" => lock(&flow.snippets).export(),
        "snippets-add" => {
            let mut snippets = lock(&flow.snippets);
            snippets.add(first)?;
            snippets.view()
        }
        "snippets-update" => {
            let mut snippets = lock(&flow.snippets);
            snippets.update(text(args, 0)?, second)?;
            snippets.view()
        }
        "snippets-remove" => {
            let mut snippets = lock(&flow.snippets);
            let removed = snippets.remove(text(args, 0)?)?;
            with(json!({ "removed": removed }), snippets.view())
        }
        "snippets-import" => {
            let mut snippets = lock(&flow.snippets);
            let (added, skipped) = snippets.import(first)?;
            with(json!({ "added": added, "skipped": skipped }), snippets.view())
        }

        "scratch-get" => lock(&flow.scratchpad).view(),
        "scratch-set" => lock(&flow.scratchpad).set(text(args, 0)?)?,
        "scratch-active" => {
            let active = first == &json!(true);
            flow.scratchpad_open.store(active, Ordering::Relaxed);
            json!({ "active": active })
        }
        "scratch-copy" => {
            let text = lock(&flow.scratchpad).text().to_string();
            paste::copy(&text)?;
            json!({ "copied": true, "length": text.encode_utf16().count() })
        }
        "scratch-export" => export_scratchpad(flow)?,

        "theme-get" => screens::theme(flow),
        "theme-set" => {
            flow.change_config(&json!({ "ui": { "theme": first } }))?;
            screens::theme(flow)
        }

        "app-version" => versions(flow),
        "app-diagnostics" => {
            let versions = versions(flow);
            paste::copy(&diagnostics(&versions))?;
            versions
        }
        "app-open-logs" => system::open_folder(flow.log.directory())?,
        "app-reveal" => match text(args, 0)? {
            "model" => system::open_folder(flow.model.store().directory())?,
            "config" => system::open_folder(&crate::flow::data_directory())?,
            "logs" => system::open_folder(flow.log.directory())?,
            _ => return Err("There is no such folder.".into()),
        },
        "app-open-doc" => system::open(&document(text(args, 0)?)?)?,

        "llm-providers" => providers::public_list(),
        "llm-test" => cleanup::test(flow),

        "update-state" => flow.updater.view(),
        "update-check" => updater::check(flow, true),
        "update-install" => {
            updater::install(flow);
            json!({ "started": true })
        }
        "update-dismiss" => updater::dismiss(flow),

        "window-minimise" => json!(window.minimize().map_err(gone)?),
        "window-toggle-maximise" => {
            let maximised = window.is_maximized().map_err(gone)?;
            if maximised { window.unmaximize() } else { window.maximize() }.map_err(gone)?;
            json!({ "maximised": !maximised })
        }
        "window-close" => json!(window.close().map_err(gone)?),
        "window-state" => json!({ "maximised": window.is_maximized().map_err(gone)? }),

        "fixture" => fixture(text(args, 0)?)?,
        _ => return Err(format!("Flowstate does not know \"{channel}\".")),
    })
}

fn channel_pair() -> (crate::dictation::TestReply, std::sync::mpsc::Receiver<Result<Value, String>>) {
    channel()
}
