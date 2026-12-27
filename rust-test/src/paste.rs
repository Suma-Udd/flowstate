//! Pastes into the window where dictation started and puts the old clipboard
//! back. Never pastes into any other window.

use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{GlobalFree, HWND};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData, GetClipboardSequenceNumber,
    OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_CONTROL, VK_V};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, GetForegroundWindow, PeekMessageW, HWND_MESSAGE, MSG,
    PM_REMOVE,
};

use crate::hotkey;

const CF_UNICODETEXT: u32 = 13;
const RETRY_MS: [u64; 6] = [0, 10, 25, 50, 100, 200];
/// How long the other app gets to read the clipboard. Same as today's app.
const RESTORE_DELAY: Duration = Duration::from_millis(120);
const RELEASE_LIMIT: Duration = Duration::from_millis(1500);

/// A window handle, kept as a number so it can move between threads.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Target(isize);

pub fn current_target() -> Target {
    Target(unsafe { GetForegroundWindow() } as isize)
}

/// Owns the clipboard while pasting. Without an owner window Windows may
/// refuse the data.
struct Owner(HWND);

impl Owner {
    fn new() -> Self {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        Self(unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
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

type Saved = Vec<(u32, Vec<u8>)>;

impl Clipboard {
    /// Every format that is plain memory. Pictures are included as DIB; the
    /// formats that are drawing handles are made again by Windows itself.
    fn save(&self) -> Saved {
        let mut saved = Saved::new();
        let mut format = 0;
        loop {
            format = unsafe { EnumClipboardFormats(format) };
            if format == 0 {
                return saved;
            }
            let handle_format = matches!(format, 2 | 3 | 9 | 14 | 0x80..=0x8f | 0x200..=0x3ff);
            if handle_format {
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
                    saved.push((
                        format,
                        std::slice::from_raw_parts(memory as *const u8, size).to_vec(),
                    ));
                    GlobalUnlock(data);
                }
            }
        }
    }

    fn write(&self, formats: &[(u32, Vec<u8>)]) -> bool {
        unsafe {
            if EmptyClipboard() == 0 {
                return false;
            }
            let mut complete = true;
            for (format, bytes) in formats {
                let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1));
                if memory.is_null() {
                    complete = false;
                    continue;
                }
                let target = GlobalLock(memory) as *mut u8;
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), target, bytes.len());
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

/// `Err` says in plain words why nothing was pasted.
pub fn paste(text: &str, target: Target) -> Result<(), String> {
    let owner = Owner::new();
    let deadline = Instant::now() + RELEASE_LIMIT;
    while hotkey::modifiers_held() {
        if Instant::now() > deadline {
            return Err("Not pasted: a key was still held down.".into());
        }
        owner.wait(Duration::from_millis(10));
    }
    let moved = || Err("Not pasted: you switched to another window.".to_string());
    if current_target() != target {
        return moved();
    }

    let bytes = text
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    let busy = "Not pasted: another app is using the clipboard.";
    let saved = {
        let clipboard = owner.open().ok_or(busy)?;
        let saved = clipboard.save();
        if !clipboard.write(&[(CF_UNICODETEXT, bytes)]) {
            clipboard.write(&saved);
            return Err(busy.into());
        }
        saved
    };
    let written = unsafe { GetClipboardSequenceNumber() };

    let result = if current_target() != target {
        moved()
    } else if hotkey::send_keys(&[
        (VK_CONTROL, true),
        (VK_V, true),
        (VK_V, false),
        (VK_CONTROL, false),
    ]) {
        owner.wait(RESTORE_DELAY);
        Ok(())
    } else {
        Err("Not pasted: Windows blocked it.".into())
    };

    // Something newer was copied in the meantime: that one stays.
    if unsafe { GetClipboardSequenceNumber() } == written {
        if let Some(clipboard) = owner.open() {
            clipboard.write(&saved);
        }
    }
    result
}
