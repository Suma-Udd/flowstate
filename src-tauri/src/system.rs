//! Small things only Windows can do: start with Windows, open a folder, ask
//! where to save, show a message.

use std::path::{Path, PathBuf};
use std::time::Duration;

use flowstate_core::model as model_files;
use serde_json::{json, Value};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetSaveFileNameW, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows_sys::Win32::UI::Shell::{
    ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_TIP, NIIF_NOSOUND, NIIF_USER, NIM_ADD, NIM_DELETE,
    NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetForegroundWindow, LoadIconW, MessageBoxW, HWND_MESSAGE, MB_ICONERROR, MB_OK,
    SW_SHOWNORMAL,
};
use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
use winreg::RegKey;

use crate::asr;

pub const AUTOSTART_FLAG: &str = "--autostart";
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_NAME: &str = "Flowstate";
/// The icon tauri-build puts into the program.
const APP_ICON: usize = 32512;

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Put there by the installer. A development build must not touch the user's
/// startup programs or install updates over itself.
pub fn installed() -> bool {
    std::env::current_exe().is_ok_and(|exe| exe.with_file_name("Uninstall Flowstate.exe").exists())
}

pub fn set_autostart(on: bool) -> Result<(), String> {
    let change = || -> std::io::Result<()> {
        let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(RUN_KEY)?;
        if on {
            let exe = std::env::current_exe()?;
            key.set_value(RUN_NAME, &format!("\"{}\" {AUTOSTART_FLAG}", exe.display()))
        } else {
            match key.delete_value(RUN_NAME) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            }
        }
    };
    change().map_err(|error| format!("Windows did not allow changing the startup programs: {error}"))
}

/// A folder, or an https address in the user's browser.
pub fn open(target: &str) -> Result<Value, String> {
    let (verb, target) = (wide("open"), wide(target));
    let none = std::ptr::null();
    let result = unsafe { ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), target.as_ptr(), none, none, SW_SHOWNORMAL) };
    // Windows answers with a number above 32 when it worked.
    if result as isize > 32 {
        Ok(json!({ "opened": true }))
    } else {
        Err("Windows could not open that.".into())
    }
}

pub fn open_folder(folder: &Path) -> Result<Value, String> {
    std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    open(&folder.to_string_lossy())
}

/// `None` when the user closed the dialog.
pub fn ask_where_to_save(title: &str, name: &str) -> Option<PathBuf> {
    let mut file = [0u16; 1024];
    for (slot, letter) in file.iter_mut().zip(name.encode_utf16()) {
        *slot = letter;
    }
    let (title, filter, extension) = (wide(title), wide("Text\0*.txt\0"), wide("txt"));
    let chosen = unsafe {
        let mut dialog: OPENFILENAMEW = std::mem::zeroed();
        dialog.lStructSize = size_of::<OPENFILENAMEW>() as u32;
        dialog.hwndOwner = GetForegroundWindow();
        dialog.lpstrFilter = filter.as_ptr();
        dialog.lpstrFile = file.as_mut_ptr();
        dialog.nMaxFile = file.len() as u32;
        dialog.lpstrTitle = title.as_ptr();
        dialog.lpstrDefExt = extension.as_ptr();
        dialog.Flags = OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
        GetSaveFileNameW(&mut dialog) != 0
    };
    let end = file.iter().position(|letter| *letter == 0).unwrap_or(0);
    chosen.then(|| PathBuf::from(String::from_utf16_lossy(&file[..end])))
}

pub fn show_error(title: &str, message: &str) {
    let (title, message) = (wide(title), wide(message));
    unsafe { MessageBoxW(std::ptr::null_mut(), message.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR) };
}

/// One Windows notification. Blocks for as long as it stays.
pub fn notify(title: &str, message: &str) {
    fn fill<const SIZE: usize>(field: &mut [u16; SIZE], text: &str) {
        for (slot, letter) in field[..SIZE - 1].iter_mut().zip(text.encode_utf16()) {
            *slot = letter;
        }
    }
    unsafe {
        let class = wide("STATIC");
        let (none, null) = (std::ptr::null(), std::ptr::null_mut());
        let window = CreateWindowExW(0, class.as_ptr(), none, 0, 0, 0, 0, 0, HWND_MESSAGE, null, null, std::ptr::null());
        let mut data: NOTIFYICONDATAW = std::mem::zeroed();
        data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = window;
        data.uFlags = NIF_ICON | NIF_TIP | NIF_INFO;
        data.hIcon = LoadIconW(GetModuleHandleW(std::ptr::null()), APP_ICON as *const u16);
        data.dwInfoFlags = NIIF_USER | NIIF_NOSOUND;
        fill(&mut data.szTip, "Flowstate");
        fill(&mut data.szInfoTitle, title);
        fill(&mut data.szInfo, message);
        if Shell_NotifyIconW(NIM_ADD, &data) != 0 {
            std::thread::sleep(std::time::Duration::from_secs(12));
            Shell_NotifyIconW(NIM_DELETE, &data);
        }
        DestroyWindow(window);
    }
}

fn machine() -> String {
    let read = |path: &str, name: &str| -> Option<String> {
        RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(path).ok()?.get_value(name).ok()
    };
    let build = read(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "CurrentBuild").unwrap_or_default();
    let processor = read(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString").unwrap_or_default();
    let mut memory: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    memory.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    unsafe { GlobalMemoryStatusEx(&mut memory) };
    let gigabytes = (memory.ullTotalPhys as f64 / f64::from(1 << 30)).round();
    format!("Windows 10.0.{build} \u{b7} {} \u{b7} {gigabytes} GB", processor.trim())
}

/// Facts for the About page. Nothing personal except the two folders, which
/// only the user sees.
pub fn versions(config: &Path, logs: &Path) -> Value {
    json!({
        "appVersion": env!("CARGO_PKG_VERSION"),
        "tauriVersion": tauri::VERSION,
        "webviewVersion": tauri::webview_version().unwrap_or_else(|_| "missing".into()),
        "modelVersion": model_files::NAME,
        "sherpaVersion": asr::SHERPA_VERSION,
        "platform": machine(),
        "configLocation": config,
        "logLocation": logs,
    })
}

/// Checks certificates the way Windows does.
pub fn web_agent(limit: Option<Duration>) -> ureq::Agent {
    let tls = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    ureq::Agent::config_builder()
        .timeout_global(limit)
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .http_status_as_error(false)
        .tls_config(tls)
        .build()
        .into()
}
