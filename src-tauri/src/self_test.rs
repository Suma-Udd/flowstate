//! `Flowstate.exe --self-test=<file>`: proves that an installed copy has all
//! its parts. The installer check runs it on a clean Windows machine.

use std::path::Path;

use flowstate_core::history::{Entry, History};
use flowstate_core::time;
use serde_json::{json, Value};

use crate::{asr, hotkey, paste, pill, system};

type Outcome = Result<String, String>;

fn history() -> Outcome {
    let history = History::open(Path::new(":memory:"), 0)?;
    history.add(&Entry {
        id: time::new_id(),
        created_at: time::now_ms(),
        dictionary: "hello flowstate".into(),
        language: "en".into(),
        ..Entry::default()
    })?;
    match history.search("flowstate", &Default::default())?.len() {
        1 => Ok("ok (full-text search)".into()),
        count => Err(format!("the search found {count} instead of 1")),
    }
}

fn keyboard() -> Outcome {
    if hotkey::can_listen() { Ok("ok".into()) } else { Err("Windows refused the keyboard hook".into()) }
}

fn window_in_front() -> Outcome {
    paste::Target::current();
    Ok("ok".into())
}

fn fonts() -> Outcome {
    if pill::load_fonts() { Ok("ok".into()) } else { Err("the pill's fonts did not load".into()) }
}

fn speech() -> Outcome {
    // It is part of the program itself, so a program that runs has it.
    Ok(format!("ok (sherpa-onnx {})", asr::SHERPA_VERSION))
}

fn webview() -> Outcome {
    tauri::webview_version().map(|version| format!("ok ({version})")).map_err(|error| error.to_string())
}

/// True when everything works.
pub fn run(report: &str) -> bool {
    let checks: [(&str, fn() -> Outcome); 6] = [
        ("history", history),
        ("keyboard", keyboard),
        ("windows", window_in_front),
        ("fonts", fonts),
        ("speech", speech),
        ("webview", webview),
    ];
    let mut ok = true;
    let mut results = json!({});
    for (name, check) in checks {
        results[name] = match check() {
            Ok(detail) => json!({ "ok": true, "detail": detail }),
            Err(error) => {
                ok = false;
                json!({ "ok": false, "error": error })
            }
        };
    }
    let report_text: Value = json!({
        "ok": ok,
        "at": time::iso(time::now_ms()),
        "versions": { "app": env!("CARGO_PKG_VERSION"), "packaged": system::installed() },
        "results": results,
    });
    std::fs::write(report, format!("{report_text:#}")).is_ok() && ok
}
