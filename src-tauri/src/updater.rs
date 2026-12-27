//! Looks for a newer version, and installs it when the user presses the
//! button. The update information is signed and the installer is checked
//! before it is ever run.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use flowstate_core::model::hex;
use flowstate_core::time;
use flowstate_core::update::{self, Failure, Manifest};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, DETACHED_PROCESS};

use crate::flow::{lock, Flow};
use crate::{speech, system};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const FIRST_CHECK: Duration = Duration::from_secs(5);
const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
const CHECK_LIMIT: Duration = Duration::from_secs(15);
const LARGEST_MANIFEST: u64 = 64 * 1024;

#[derive(Default)]
struct Inner {
    phase: Phase,
    found: Option<Manifest>,
    progress: f64,
    failure: Option<Failure>,
    checked_at: Option<i64>,
    /// A check is running.
    busy: bool,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Phase {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available,
    Downloading,
    Verifying,
    Installing,
    Error,
}

#[derive(Default)]
pub struct Updater {
    inner: Mutex<Inner>,
}

impl Updater {
    pub fn view(&self) -> Value {
        let inner = lock(&self.inner);
        let phase = match inner.phase {
            Phase::Idle => "idle",
            Phase::Checking => "checking",
            Phase::UpToDate => "up-to-date",
            Phase::Available => "available",
            Phase::Downloading => "downloading",
            Phase::Verifying => "verifying",
            Phase::Installing => "installing",
            Phase::Error => "error",
        };
        let mut view = json!({ "phase": phase, "currentVersion": VERSION, "lastCheckedAt": inner.checked_at });
        if let Some(found) = &inner.found {
            view["version"] = json!(found.version);
            view["notes"] = json!(found.notes);
            view["progress"] = json!(inner.progress);
        }
        if let (Phase::Error, Some(failure)) = (inner.phase, inner.failure) {
            view["error"] = json!(failure.message());
            view["errorCode"] = json!(failure.code());
        }
        view
    }
}

fn change(flow: &Flow, edit: impl FnOnce(&mut Inner)) -> Value {
    edit(&mut lock(&flow.updater.inner));
    let view = flow.updater.view();
    flow.push("update-changed", &view);
    view
}

fn read_manifest() -> Result<Manifest, Failure> {
    let mut answer = system::web_agent(Some(CHECK_LIMIT))
        .get(update::MANIFEST_URL)
        .header("Accept", "application/json")
        .header("Cache-Control", "no-cache")
        .call()
        .map_err(|_| Failure::NoNetwork)?;
    match answer.status().as_u16() {
        200 => {}
        404 => return Err(Failure::NoRelease),
        _ => return Err(Failure::NoNetwork),
    }
    let text = answer
        .body_mut()
        .with_config()
        .limit(LARGEST_MANIFEST)
        .read_to_string()
        .map_err(|_| Failure::Malformed)?;
    update::verify(&text, update::PUBLIC_KEY)
}

/// `manual` shows what went wrong. A check nobody asked for stays quiet,
/// because "no internet" is not news.
pub fn check(flow: &Flow, manual: bool) -> Value {
    {
        let mut inner = lock(&flow.updater.inner);
        if inner.busy || matches!(inner.phase, Phase::Downloading | Phase::Verifying | Phase::Installing) {
            drop(inner);
            return flow.updater.view();
        }
        inner.busy = true;
    }
    if manual {
        change(flow, |inner| inner.phase = Phase::Checking);
    }
    let result = read_manifest();
    if let Err(failure) = &result {
        flow.log.note(&format!("The update check failed ({}).", failure.code()));
    }
    change(flow, |inner| {
        inner.busy = false;
        match result {
            Ok(found) => {
                inner.checked_at = Some(time::now_ms());
                let newer = update::is_newer(&found.version, VERSION);
                inner.phase = if newer { Phase::Available } else { Phase::UpToDate };
                inner.found = newer.then_some(found);
                inner.progress = 0.0;
            }
            Err(failure) if manual => {
                inner.phase = Phase::Error;
                inner.failure = Some(failure);
            }
            Err(_) => {}
        }
    })
}

fn folder() -> PathBuf {
    std::env::temp_dir().join("flowstate-update")
}

fn download(flow: &Flow, found: &Manifest) -> Result<PathBuf, Failure> {
    let failed = |_: std::io::Error| Failure::DownloadFailed;
    fs::create_dir_all(folder()).map_err(failed)?;
    let target = folder().join(format!("Flowstate-Setup-{}.exe", found.version));
    let partial = target.with_extension("exe.part");
    let answer = system::web_agent(None)
        .get(&found.url)
        .call()
        .map_err(|_| Failure::DownloadFailed)?;
    if !answer.status().is_success() {
        return Err(Failure::DownloadFailed);
    }
    let total = answer
        .headers()
        .get("content-length")
        .and_then(|value| value.to_str().ok()?.parse::<f64>().ok())
        .filter(|total| *total > 0.0);
    let mut body = answer.into_body().into_with_config().limit(u64::MAX).reader();
    let mut file = File::create(&partial).map_err(failed)?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0u8; 256 * 1024];
    let (mut received, mut shown) = (0usize, Instant::now());
    loop {
        let count = body.read(&mut buffer).map_err(failed)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
        file.write_all(&buffer[..count]).map_err(failed)?;
        received += count;
        if let Some(total) = total.filter(|_| shown.elapsed() > Duration::from_millis(100)) {
            shown = Instant::now();
            change(flow, |inner| inner.progress = (received as f64 / total).min(1.0));
        }
    }
    file.sync_all().map_err(failed)?;
    drop(file);
    change(flow, |inner| {
        inner.phase = Phase::Verifying;
        inner.progress = 1.0;
    });
    if hex(&hash.finalize()) != found.sha256 {
        let _ = fs::remove_file(&partial);
        return Err(Failure::BadChecksum);
    }
    fs::rename(&partial, &target).map_err(failed)?;
    Ok(target)
}

fn start_installer(flow: &Flow, installer: &std::path::Path) -> Result<(), Failure> {
    if !system::installed() {
        flow.log.note("Only an installed Flowstate can update itself.");
        return Err(Failure::InstallFailed);
    }
    let failed = |_: std::io::Error| Failure::InstallFailed;
    // The speech process is the same file the installer has to replace.
    let (done, stopped) = channel();
    let _ = flow.speech.send(speech::Request::Stop(done));
    let _ = stopped.recv_timeout(Duration::from_secs(5));
    let app = std::env::current_exe().map_err(failed)?;
    let script = folder().join("apply-update.cmd");
    // cmd.exe reads a script in the old code page unless it is told otherwise,
    // and a user name can have any letter in it.
    let text = update::install_script(&installer.to_string_lossy(), &app.to_string_lossy());
    fs::write(&script, text).map_err(failed)?;
    Command::new("cmd.exe")
        .arg("/c")
        .arg(&script)
        .creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS)
        .spawn()
        .map_err(failed)?;
    Ok(())
}

/// Download, check, then hand over to the installer and quit.
pub fn install(flow: &Arc<Flow>) {
    let found = {
        let mut inner = lock(&flow.updater.inner);
        let Some(found) = inner.found.clone() else { return };
        if inner.busy || !matches!(inner.phase, Phase::Available | Phase::Error) {
            return;
        }
        inner.busy = true;
        found
    };
    let flow = flow.clone();
    thread::spawn(move || {
        change(&flow, |inner| {
            inner.phase = Phase::Downloading;
            inner.progress = 0.0;
        });
        let result = download(&flow, &found).and_then(|installer| {
            change(&flow, |inner| inner.phase = Phase::Installing);
            start_installer(&flow, &installer)
        });
        match result {
            Ok(()) => {
                // A moment for the page to say so.
                thread::sleep(Duration::from_millis(400));
                flow.app.exit(0);
            }
            Err(failure) => {
                flow.log.error(&format!("The update failed ({}).", failure.code()));
                change(&flow, |inner| {
                    inner.busy = false;
                    inner.phase = Phase::Error;
                    inner.failure = Some(failure);
                });
            }
        }
    });
}

/// Puts the card away until the next check finds something.
pub fn dismiss(flow: &Flow) -> Value {
    change(flow, |inner| {
        if matches!(inner.phase, Phase::Available | Phase::Error) {
            inner.phase = Phase::Idle;
        }
    })
}

pub fn run(flow: &Flow) {
    thread::sleep(FIRST_CHECK);
    loop {
        check(flow, false);
        thread::sleep(CHECK_EVERY);
    }
}
