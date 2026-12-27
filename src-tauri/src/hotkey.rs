//! The shortcut works anywhere in Windows. It needs a low-level keyboard
//! hook, because Windows' normal shortcuts can neither be held nor made of
//! modifiers alone. Keys are only looked at, never stored or swallowed.

use std::sync::mpsc::Sender;
use std::sync::Mutex;

use flowstate_core::hotkey::Latch;
use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VK_CONTROL, VK_LWIN,
    VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, SetWindowsHookExW, UnhookWindowsHookEx, HC_ACTION, KBDLLHOOKSTRUCT, MSG, WH_KEYBOARD_LL, WM_KEYDOWN,
    WM_SYSKEYDOWN,
};

use crate::dictation::Event;
use crate::flow::lock;

/// Marks key presses this app sends itself, so the hook ignores them.
const OWN_INPUT: usize = 0x464c_4f57;
/// A key code no program reacts to.
const VK_NOTHING: u16 = 0xe8;

/// Windows can still say "not down" about a key that was pressed this short a
/// time ago, for example when both keys of the shortcut go down together.
const SETTLE_MS: u32 = 150;

/// The hook is a plain function, so what it needs has to be in one place.
static HOOK: Mutex<Option<(Latch, Sender<Event>)>> = Mutex::new(None);
/// The key that went down last, and when.
static LAST_DOWN: Mutex<(u16, u32)> = Mutex::new((0, 0));

fn held(key: u16) -> bool {
    unsafe { GetAsyncKeyState(key.into()) as u16 & 0x8000 != 0 }
}

unsafe extern "system" fn on_key(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let key = &*(data as *const KBDLLHOOKSTRUCT);
        let code = key.vkCode as u16;
        if key.dwExtraInfo != OWN_INPUT && code != VK_NOTHING {
            let down = matches!(message as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            if let Some((latch, events)) = lock(&HOOK).as_mut() {
                let mut last = lock(&LAST_DOWN);
                let (last_code, last_time) = *last;
                let just_pressed = |other| other == last_code && key.time.wrapping_sub(last_time) < SETTLE_MS;
                if let Some(signal) = latch.handle(code, down, |other| just_pressed(other) || held(other)) {
                    let _ = events.send(Event::Shortcut(signal));
                }
                if down {
                    *last = (code, key.time);
                }
            }
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, message, data)
}

/// Tries it for a moment, for the self-test.
pub fn can_listen() -> bool {
    unsafe {
        let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), GetModuleHandleW(std::ptr::null()), 0);
        !hook.is_null() && UnhookWindowsHookEx(hook) != 0
    }
}

/// Runs for as long as the app does.
pub fn run(chord: Vec<String>, events: Sender<Event>) {
    *lock(&HOOK) = Some((Latch::new(chord), events.clone()));
    unsafe {
        let module = GetModuleHandleW(std::ptr::null());
        if SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), module, 0).is_null() {
            let _ = events.send(Event::ShortcutFailed);
            return;
        }
        let mut message: MSG = std::mem::zeroed();
        while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {}
    }
}

pub fn set_chord(chord: Vec<String>) {
    if let Some((latch, events)) = lock(&HOOK).as_mut() {
        if latch.chord() != chord {
            if let Some(signal) = latch.set_chord(chord) {
                let _ = events.send(Event::Shortcut(signal));
            }
        }
    }
}

/// The next keys pressed become the shortcut.
pub fn start_rebind() -> Result<(), String> {
    match lock(&HOOK).as_mut() {
        Some((latch, _)) => latch.start_rebind(),
        None => Err("Hotkey capture is not available yet.".into()),
    }
}

pub fn cancel_rebind() -> bool {
    lock(&HOOK).as_mut().is_some_and(|(latch, _)| latch.cancel_rebind())
}

pub fn modifiers_held() -> bool {
    [VK_LWIN, VK_RWIN, VK_MENU, VK_CONTROL, VK_SHIFT].into_iter().any(held)
}

/// False when Windows refused them.
pub fn send_keys(keys: &[(u16, bool)]) -> bool {
    let inputs: Vec<INPUT> = keys
        .iter()
        .map(|(key, down)| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: *key,
                    wScan: 0,
                    dwFlags: if *down { 0 } else { KEYEVENTF_KEYUP },
                    time: 0,
                    dwExtraInfo: OWN_INPUT,
                },
            },
        })
        .collect();
    let sent = unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), size_of::<INPUT>() as i32) };
    sent as usize == inputs.len()
}

/// Without this, letting go of Win opens the Start menu and letting go of Alt
/// moves the focus to the menu bar. Windows may not know yet that the key is
/// down, so this doesn't ask and always sends it.
pub fn keep_menus_closed() {
    send_keys(&[(VK_NOTHING, true), (VK_NOTHING, false)]);
}
