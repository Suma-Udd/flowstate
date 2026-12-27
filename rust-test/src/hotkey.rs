//! Hold Win + Alt anywhere in Windows. A low-level keyboard hook, because
//! Windows' normal shortcuts can neither be held nor made of two modifiers.
//! Keys are only looked at, never stored and never swallowed.

use std::cell::RefCell;
use std::sync::mpsc::Sender;

use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VK_LMENU,
    VK_LWIN, VK_MENU, VK_RMENU, VK_RWIN,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, SetWindowsHookExW, HC_ACTION, KBDLLHOOKSTRUCT, MSG, WH_KEYBOARD_LL,
    WM_KEYDOWN, WM_SYSKEYDOWN,
};

use crate::dictation::Event;

/// Marks key presses this app sends itself, so the hook ignores them.
const OWN_INPUT: usize = 0x464c_4f57;
/// A key code no program reacts to.
const VK_NOTHING: u16 = 0xe8;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Key {
    Win,
    Alt,
    Other,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Signal {
    Down,
    Up,
    /// Another key joined in: it was an ordinary shortcut such as Win+Alt+R.
    Cancel,
}

#[derive(Default)]
pub struct Chord {
    win: bool,
    alt: bool,
    active: bool,
    blocked: bool,
}

impl Chord {
    /// `win` and `alt` are what Windows says is held, which repairs a key-up
    /// that was missed (for example on the lock screen).
    pub fn handle(&mut self, key: Key, down: bool, win: bool, alt: bool) -> Option<Signal> {
        self.win = if key == Key::Win { down } else { win };
        self.alt = if key == Key::Alt { down } else { alt };
        if !self.win && !self.alt {
            self.blocked = false;
        }
        if key == Key::Other {
            if down && (self.win || self.alt) {
                self.blocked = true;
                if std::mem::take(&mut self.active) {
                    return Some(Signal::Cancel);
                }
            }
            return None;
        }
        if self.active && !(self.win && self.alt) {
            self.active = false;
            return Some(Signal::Up);
        }
        if !self.active && !self.blocked && down && self.win && self.alt {
            self.active = true;
            return Some(Signal::Down);
        }
        None
    }
}

thread_local! {
    static HOOK: RefCell<Option<(Chord, Sender<Event>)>> = const { RefCell::new(None) };
}

fn held(key: u16) -> bool {
    unsafe { GetAsyncKeyState(key as i32) as u16 & 0x8000 != 0 }
}

unsafe extern "system" fn on_key(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let event = &*(data as *const KBDLLHOOKSTRUCT);
        let vk = event.vkCode as u16;
        if event.dwExtraInfo != OWN_INPUT && vk != VK_NOTHING {
            let key = match vk {
                VK_LWIN | VK_RWIN => Key::Win,
                VK_MENU | VK_LMENU | VK_RMENU => Key::Alt,
                _ => Key::Other,
            };
            let down = matches!(message as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            HOOK.with_borrow_mut(|hook| {
                if let Some((chord, events)) = hook {
                    let win = held(VK_LWIN) || held(VK_RWIN);
                    if let Some(signal) = chord.handle(key, down, win, held(VK_MENU)) {
                        let _ = events.send(Event::Shortcut(signal));
                    }
                }
            });
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, message, data)
}

/// Runs for as long as the app does.
pub fn run(events: Sender<Event>) {
    HOOK.set(Some((Chord::default(), events.clone())));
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

/// Windows held or let go right now, for "do not paste while keys are down".
pub fn modifiers_held() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_CONTROL, VK_SHIFT};
    [VK_LWIN, VK_RWIN, VK_MENU, VK_CONTROL, VK_SHIFT]
        .into_iter()
        .any(held)
}

/// Sends key presses. False when Windows refused them.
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
/// moves the focus to the menu bar.
pub fn keep_start_menu_closed() {
    send_keys(&[(VK_NOTHING, true), (VK_NOTHING, false)]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hold_and_let_go_in_either_order() {
        let mut chord = Chord::default();
        assert_eq!(chord.handle(Key::Win, true, false, false), None);
        assert_eq!(chord.handle(Key::Alt, true, true, false), Some(Signal::Down));
        assert_eq!(chord.handle(Key::Alt, true, true, true), None, "key repeat");
        assert_eq!(chord.handle(Key::Win, false, true, true), Some(Signal::Up));
        assert_eq!(chord.handle(Key::Alt, false, false, true), None);
        assert_eq!(chord.handle(Key::Alt, true, false, false), None);
        assert_eq!(chord.handle(Key::Win, true, false, true), Some(Signal::Down));
    }

    #[test]
    fn a_third_key_cancels_until_everything_is_released() {
        let mut chord = Chord::default();
        chord.handle(Key::Win, true, false, false);
        chord.handle(Key::Alt, true, true, false);
        assert_eq!(chord.handle(Key::Other, true, true, true), Some(Signal::Cancel));
        assert_eq!(chord.handle(Key::Alt, false, true, true), None);
        assert_eq!(chord.handle(Key::Alt, true, true, false), None, "still blocked");
        chord.handle(Key::Alt, false, true, true);
        chord.handle(Key::Win, false, true, false);
        chord.handle(Key::Win, true, false, false);
        assert_eq!(chord.handle(Key::Alt, true, true, false), Some(Signal::Down));
    }

    #[test]
    fn a_missed_key_up_does_not_stick() {
        let mut chord = Chord::default();
        chord.handle(Key::Win, true, false, false);
        // Win was let go on the lock screen; Windows says it is not held.
        assert_eq!(chord.handle(Key::Alt, true, false, false), None);
    }
}
