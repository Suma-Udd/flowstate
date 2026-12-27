//! Measures the installed Flowstate and this test one after the other, in
//! exactly the same way: start it, wait, look at it with the window open,
//! close the window, wait, look again. Runs as its own process so that
//! measuring does not count for either app.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{channel, Sender};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use winreg::enums::HKEY_CURRENT_USER;
use winreg::RegKey;

use crate::{model, pill, proc};

const START_LIMIT: Duration = Duration::from_secs(60);
/// Time to load the speech model and calm down.
const SETTLE: Duration = Duration::from_secs(25);
const WATCH: Duration = Duration::from_secs(20);

pub struct Options {
    pub flowstate: Option<PathBuf>,
    pub wait_for: Option<u32>,
    pub reopen: bool,
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Sample {
    /// Without the speech model, which is the same in both.
    pub memory_mb: f64,
    pub speech_mb: f64,
    /// Share of the whole processor.
    pub cpu_percent: f64,
    pub processes: usize,
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Measured {
    pub start_ms: u64,
    pub open: Sample,
    pub idle: Sample,
    pub disk_mb: f64,
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Report {
    pub flowstate: Option<Measured>,
    pub rust: Option<Measured>,
    pub error: Option<String>,
}

pub fn report_path() -> PathBuf {
    model::data_directory().join("compare.json")
}

pub fn last_report() -> Option<Report> {
    serde_json::from_slice(&std::fs::read(report_path()).ok()?).ok()
}

/// Where Flowstate is installed, from Windows' list of installed apps.
pub fn installed_flowstate() -> Option<PathBuf> {
    let apps = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall")
        .ok()?;
    let found = apps.enum_keys().flatten().find_map(|name| {
        let app = apps.open_subkey(name).ok()?;
        let icon: String = app.get_value("DisplayIcon").ok()?;
        let path = PathBuf::from(icon.trim_end_matches(",0").trim_matches('"'));
        (path.file_name()?.eq_ignore_ascii_case("Flowstate.exe") && path.is_file()).then_some(path)
    });
    found.or_else(|| {
        let path =
            PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Programs\\flowstate\\Flowstate.exe");
        path.is_file().then_some(path)
    })
}

pub fn flowstate_is_running() -> bool {
    proc::all()
        .iter()
        .any(|process| process.name.eq_ignore_ascii_case("Flowstate.exe"))
}

fn is_speech(pid: u32) -> bool {
    let line = proc::command_line(pid);
    line.contains("--speech-worker") || line.contains("node.mojom.NodeService")
}

fn folder_mb(path: &Path) -> f64 {
    fn size(path: &Path) -> u64 {
        std::fs::read_dir(path).map_or(0, |entries| {
            entries
                .flatten()
                .map(|entry| match entry.metadata() {
                    Ok(details) if details.is_dir() => size(&entry.path()),
                    Ok(details) => details.len(),
                    Err(_) => 0,
                })
                .sum()
        })
    }
    size(path) as f64 / 1e6
}

fn watch(root: u32) -> Sample {
    let before = proc::cpu_seconds(&proc::tree(root));
    let started = Instant::now();
    std::thread::sleep(WATCH);
    let pids = proc::tree(root);
    let used: f64 = proc::cpu_seconds(&pids)
        .iter()
        .map(|(pid, seconds)| seconds - before.get(pid).copied().unwrap_or(0.0))
        .sum();
    let cores = std::thread::available_parallelism().map_or(1, |count| count.get()) as f64;
    let mut sample = Sample {
        cpu_percent: used / started.elapsed().as_secs_f64() / cores * 100.0,
        ..Sample::default()
    };
    for pid in pids {
        let megabytes = proc::memory(pid).unwrap_or(0) as f64 / 1e6;
        if is_speech(pid) {
            sample.speech_mb += megabytes;
        } else {
            sample.memory_mb += megabytes;
            sample.processes += 1;
        }
    }
    sample
}

/// Leaves the app running in the tray, as it is after a normal start.
fn measure(exe: &Path, name: &str) -> Result<Measured, String> {
    let started = Instant::now();
    let child = Command::new(exe)
        .spawn()
        .map_err(|error| format!("{name} could not start: {error}"))?;
    let root = child.id();
    let window = loop {
        if let Some(window) = proc::main_window(&proc::tree(root)) {
            break window;
        }
        if started.elapsed() > START_LIMIT {
            return Err(format!("{name} did not open its window."));
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let start_ms = started.elapsed().as_millis() as u64;
    std::thread::sleep(SETTLE);
    let open = watch(root);
    proc::close_window(window);
    std::thread::sleep(SETTLE);
    if proc::main_window(&proc::tree(root)).is_some() {
        return Err(format!("{name} did not close its window."));
    }
    let idle = watch(root);
    if idle.processes == 0 || idle.memory_mb == 0.0 {
        return Err(format!("{name} stopped while it was measured."));
    }
    let disk_mb = exe.parent().map_or(0.0, folder_mb);
    Ok(Measured {
        start_ms,
        open,
        idle,
        disk_mb,
    })
}

fn measure_both(options: &Options, pill: &Sender<pill::Show>, report: &mut Report) -> Result<(), String> {
    let flowstate = options
        .flowstate
        .clone()
        .or_else(installed_flowstate)
        .ok_or("Flowstate is not installed on this PC.")?;
    if flowstate_is_running() {
        return Err("Flowstate was still running. Quit it first.".into());
    }
    let own = std::env::current_exe().map_err(|error| error.to_string())?;
    let _ = pill.send(pill::Show::Note("Measuring Flowstate, 1 of 2".into()));
    report.flowstate = Some(measure(&flowstate, "Flowstate")?);
    let _ = pill.send(pill::Show::Note("Measuring the Rust test, 2 of 2".into()));
    report.rust = Some(measure(&own, "The Rust test")?);
    Ok(())
}

pub fn run(options: Options) {
    if let Some(pid) = options.wait_for {
        proc::wait_for_exit(pid, 15_000);
    }
    let (pill, shows) = channel();
    std::thread::spawn(move || pill::run(shows));

    let mut report = Report::default();
    report.error = measure_both(&options, &pill, &mut report).err();
    let _ = std::fs::create_dir_all(model::data_directory());
    let _ = std::fs::write(
        report_path(),
        serde_json::to_vec_pretty(&report).unwrap_or_default(),
    );

    // Starting it again only brings back the window of the running one.
    if options.reopen {
        if let Ok(own) = std::env::current_exe() {
            let _ = Command::new(own).spawn();
        }
    }
}
