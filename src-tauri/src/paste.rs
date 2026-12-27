//! Pastes into the window where dictation started and puts the old clipboard
//! back. Never pastes into any other window.

use std::time::{Duration, Instant};

use serde_json::{json, Value};
use windows_sys::Win32::Foundation::{CloseHandle, GlobalFree, HWND};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData, GetClipboardSequenceNumber,
    OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_CONTROL, VK_V};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId,
    PeekMessageW, HWND_MESSAGE, MSG, PM_REMOVE,
};

use crate::hotkey;
use crate::system::wide;

const CF_UNICODETEXT: u32 = 13;
const RETRY_MS: [u64; 6] = [0, 10, 25, 50, 100, 200];
/// How long the other app gets to read the clipboard. VS Code needs it.
const RESTORE_DELAY: Duration = Duration::from_millis(120);
const RELEASE_LIMIT: Duration = Duration::from_millis(1500);

/// The window that was in front when dictation started.
#[derive(Clone, Debug, Default)]
pub struct Target {
    /// A window handle, as a number so it can move between threads.
    window: isize,
    pub process: u32,
    pub path: String,
    pub title: String,
}

impl Target {
    pub fn current() -> Self {
        unsafe {
            let window = GetForegroundWindow();
            let mut process = 0;
            GetWindowThreadProcessId(window, &mut process);
            let mut title = [0u16; 512];
            let length = GetWindowTextW(window, title.as_mut_ptr(), title.len() as i32);
            Self {
                window: window as isize,
                process,
                path: program(process).unwrap_or_default(),
                title: String::from_utf16_lossy(&title[..length.max(0) as usize]),
            }
        }
    }

    /// "Code.exe"
    pub fn exe(&self) -> &str {
        self.path.rsplit('\\').next().unwrap_or("")
    }

    fn in_front(&self) -> bool {
        self.window != 0 && unsafe { GetForegroundWindow() } as isize == self.window
    }
}

unsafe fn program(process: u32) -> Option<String> {
    let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process);
    if handle.is_null() {
        return None;
    }
    let mut path = vec![0u16; 32_768];
    let mut length = path.len() as u32;
    let found = QueryFullProcessImageNameW(handle, 0, path.as_mut_ptr(), &mut length);
    CloseHandle(handle);
    (found != 0).then(|| String::from_utf16_lossy(&path[..length as usize]))
}

/// Why nothing was pasted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Problem {
    pub code: &'static str,
    pub message: &'static str,
}

pub const NOT_SAVED: Problem = Problem {
    code: "history-write-failed",
    message: "The transcript could not be saved, so it was not pasted.",
};
pub const SCRATCHPAD_GONE: Problem = Problem {
    code: "scratchpad-unavailable",
    message: "The Scratchpad could not take the text. It is saved in History.",
};
const KEY_HELD: Problem = Problem {
    code: "modifier-held",
    message: "Release the dictation shortcut before pasting.",
};
const MOVED: Problem = Problem {
    code: "target-not-foreground",
    message: "The window where dictation started is no longer in the foreground.",
};
const BUSY: Problem = Problem {
    code: "clipboard-unavailable",
    message: "The clipboard is busy. The transcript remains in history.",
};
const BLOCKED: Problem = Problem {
    code: "paste-rejected",
    message: "Paste was blocked. The transcript is on the clipboard for manual paste.",
};

/// What the window is told about a paste.
pub fn outcome(result: Result<(), Problem>) -> Value {
    match result {
        Ok(()) => json!({ "ok": true, "code": "pasted" }),
        Err(problem) => json!({ "ok": false, "code": problem.code, "message": problem.message }),
    }
}

/// Owns the clipboard while pasting. Without an owner window Windows may
/// refuse the data.
struct Owner(HWND);

impl Owner {
    fn new() -> Self {
        let class = wide("STATIC");
        let (none, null) = (std::ptr::null(), std::ptr::null_mut());
        Self(unsafe {
            CreateWindowExW(0, class.as_ptr(), none, 0, 0, 0, 0, 0, HWND_MESSAGE, null, null, std::ptr::null())
        })
    }

    /// Waits while answering messages, so no other app hangs on this window.
    fn wait(&self, time: Duration) {
        let until = Instant::now() + time;
        while Instant::now() < until {
            unsafe {
                let mut message: MSG = std::mem::zeroed();
                while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    DispatchMessageW(&message);
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn open(&self) -> Option<Clipboard> {
        for delay in RETRY_MS {
            std::thread::sleep(Duration::from_millis(delay));
            if unsafe { OpenClipboard(self.0) } != 0 {
                return Some(Clipboard);
            }
        }
        None
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.0) };
    }
}

struct Clipboard;

type Formats = Vec<(u32, Vec<u8>)>;

impl Clipboard {
    /// Every format that is plain memory. Pictures are included as DIB; the
    /// formats that are drawing handles are made again by Windows itself.
    fn save(&self) -> Formats {
        let mut saved = Formats::new();
        let mut format = 0;
        loop {
            format = unsafe { EnumClipboardFormats(format) };
            if format == 0 {
                return saved;
            }
            if matches!(format, 2 | 3 | 9 | 14 | 0x80..=0x8f | 0x200..=0x3ff) {
                continue;
            }
            unsafe {
                let data = GetClipboardData(format);
                if data.is_null() {
                    continue;
                }
                let size = GlobalSize(data);
                let memory = GlobalLock(data);
                if !memory.is_null() {
                    let bytes = std::slice::from_raw_parts(memory as *const u8, size).to_vec();
                    saved.push((format, bytes));
                    GlobalUnlock(data);
                }
            }
        }
    }

    fn write(&self, formats: &Formats) -> bool {
        unsafe {
            if EmptyClipboard() == 0 {
                return false;
            }
            let mut complete = true;
            for (format, bytes) in formats {
                let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1));
                let target = if memory.is_null() { memory } else { GlobalLock(memory) };
                if target.is_null() {
                    complete = false;
                    continue;
                }
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), target as *mut u8, bytes.len());
                GlobalUnlock(memory);
                if SetClipboardData(*format, memory).is_null() {
                    GlobalFree(memory);
                    complete = false;
                }
            }
            complete
        }
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        unsafe { CloseClipboard() };
    }
}

fn as_text(text: &str) -> Formats {
    let bytes = wide(text).into_iter().flat_map(u16::to_le_bytes).collect();
    vec![(CF_UNICODETEXT, bytes)]
}

fn press_paste() -> bool {
    hotkey::send_keys(&[(VK_CONTROL, true), (VK_V, true), (VK_V, false), (VK_CONTROL, false)])
}

pub fn paste(text: &str, target: &Target) -> Result<(), Problem> {
    let owner = Owner::new();
    let deadline = Instant::now() + RELEASE_LIMIT;
    while hotkey::modifiers_held() {
        if Instant::now() > deadline {
            return Err(KEY_HELD);
        }
        owner.wait(Duration::from_millis(10));
    }
    if !target.in_front() {
        return Err(MOVED);
    }

    let saved = {
        let clipboard = owner.open().ok_or(BUSY)?;
        let saved = clipboard.save();
        if !clipboard.write(&as_text(text)) {
            clipboard.write(&saved);
            return Err(BUSY);
        }
        saved
    };
    let written = unsafe { GetClipboardSequenceNumber() };

    let result = if !target.in_front() {
        Err(MOVED)
    } else if hotkey::modifiers_held() {
        Err(KEY_HELD)
    } else if press_paste() {
        owner.wait(RESTORE_DELAY);
        Ok(())
    } else {
        // The words stay on the clipboard, so they can be pasted by hand.
        return Err(BLOCKED);
    };

    // Something newer was copied in the meantime: that one stays.
    if unsafe { GetClipboardSequenceNumber() } == written {
        if let Some(clipboard) = owner.open() {
            clipboard.write(&saved);
        }
    }
    result
}

pub fn copy(text: &str) -> Result<(), String> {
    let owner = Owner::new();
    let copied = owner.open().is_some_and(|clipboard| clipboard.write(&as_text(text)));
    if copied { Ok(()) } else { Err("The clipboard is busy.".into()) }
}

/// Pastes something from the history. `step_aside` gives the focus back to
/// the app that was in front before. The text stays on the clipboard, because
/// the user asked for exactly this text.
pub fn paste_again(text: &str, step_aside: impl FnOnce()) -> Value {
    let failed = |code: &str, on_clipboard: bool| json!({ "ok": false, "code": code, "onClipboard": on_clipboard });
    if copy(text).is_err() {
        return failed("clipboard-busy", false);
    }
    if hotkey::modifiers_held() {
        return failed("modifier-held", true);
    }
    step_aside();
    std::thread::sleep(Duration::from_millis(350));
    // Still our own window: there was no other app to go back to.
    if Target::current().process == std::process::id() || !press_paste() {
        return failed("paste-rejected", true);
    }
    std::thread::sleep(RESTORE_DELAY);
    json!({ "ok": true, "code": "pasted" })
}
