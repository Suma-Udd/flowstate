//! The shortcut: which keys it may have, and when it counts as held. Works on
//! plain Windows key codes, so it can be tested without a keyboard.

use std::collections::BTreeSet;

const MODIFIERS: [(&str, &[u16]); 4] = [
    ("Alt", &[0xa4, 0xa5, 0x12]),
    ("Ctrl", &[0xa2, 0xa3, 0x11]),
    ("Meta", &[0x5b, 0x5c]),
    ("Shift", &[0xa0, 0xa1, 0x10]),
];
const SPACE: u16 = 0x20;

/// Shortcuts Windows keeps for itself, with their keys in alphabetical order.
const RESERVED: [&str; 14] = [
    "L+Meta",
    "D+Meta",
    "E+Meta",
    "R+Meta",
    "I+Meta",
    "Meta+X",
    "Meta+U",
    "A+Meta",
    "Meta+S",
    "Meta+V",
    "M+Meta",
    "Meta+N",
    "Meta+Space",
    "Meta+S+Shift",
];

fn normalise(key: &str) -> Result<String, String> {
    let key = key.trim();
    let name = match key.to_lowercase().as_str() {
        "control" | "ctrl" => "Ctrl",
        "win" | "windows" | "command" | "cmd" | "meta" => "Meta",
        "option" | "alt" => "Alt",
        "shift" => "Shift",
        "space" => "Space",
        _ if key.len() == 1 && key.chars().all(|c| c.is_ascii_alphanumeric()) => {
            return Ok(key.to_uppercase());
        }
        _ => return Err(format!("Unsupported hotkey key: {key}.")),
    };
    Ok(name.into())
}

fn is_modifier(key: &str) -> bool {
    MODIFIERS.iter().any(|(name, _)| *name == key)
}

/// The keys in the form they are saved in, or why they cannot be used.
pub fn validate(chord: &[String]) -> Result<Vec<String>, String> {
    let keys = chord.iter().map(|key| normalise(key)).collect::<Result<Vec<_>, _>>()?;
    if keys.len() == 1 && is_modifier(&keys[0]) {
        return Err("A modifier key cannot be used on its own. Add another key.".into());
    }
    if !(2..=4).contains(&keys.len()) {
        return Err("A hotkey chord must contain between 2 and 4 keys.".into());
    }
    let sorted: BTreeSet<&String> = keys.iter().collect();
    if sorted.len() != keys.len() {
        return Err("A hotkey chord cannot contain the same key twice.".into());
    }
    let signature = sorted.into_iter().map(String::as_str).collect::<Vec<_>>().join("+");
    if RESERVED.contains(&signature.as_str()) {
        return Err(format!(
            "Windows reserves {}. Choose a different shortcut.",
            keys.join("+")
        ));
    }
    Ok(keys)
}

/// The name of a key, by its Windows key code.
fn name_of(code: u16) -> Option<String> {
    if code == SPACE {
        return Some("Space".into());
    }
    if let Some((name, _)) = MODIFIERS.iter().find(|(_, codes)| codes.contains(&code)) {
        return Some((*name).into());
    }
    char::from_u32(code.into())
        .filter(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        .map(Into::into)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Signal {
    /// The first key is down: the microphone can start opening.
    Arm,
    /// It turned out to be something else, such as Ctrl+C.
    Disarm,
    Down,
    Up,
    /// The keys pressed for a new shortcut, or why they cannot be used.
    Rebound(Result<Vec<String>, String>),
}

#[derive(Default)]
struct Rebind {
    keys: Vec<String>,
    unknown: Option<u16>,
}

/// Turns key presses into signals.
pub struct Latch {
    chord: Vec<String>,
    pressed: BTreeSet<u16>,
    armed: bool,
    active: bool,
    rebind: Option<Rebind>,
}

impl Latch {
    pub fn new(chord: Vec<String>) -> Self {
        Self {
            chord,
            pressed: BTreeSet::new(),
            armed: false,
            active: false,
            rebind: None,
        }
    }

    pub fn chord(&self) -> &[String] {
        &self.chord
    }

    /// Lets go of everything first. `Some` when a dictation has to end.
    pub fn set_chord(&mut self, chord: Vec<String>) -> Option<Signal> {
        self.chord = chord;
        self.let_go()
    }

    fn let_go(&mut self) -> Option<Signal> {
        self.pressed.clear();
        let armed = std::mem::take(&mut self.armed);
        if std::mem::take(&mut self.active) {
            Some(Signal::Up)
        } else {
            armed.then_some(Signal::Disarm)
        }
    }

    pub fn start_rebind(&mut self) -> Result<(), String> {
        if self.rebind.is_some() {
            return Err("Hotkey rebind capture is already active.".into());
        }
        if self.active {
            return Err("Release the current hotkey before rebinding it.".into());
        }
        self.let_go();
        self.rebind = Some(Rebind::default());
        Ok(())
    }

    pub fn cancel_rebind(&mut self) -> bool {
        self.pressed.clear();
        self.rebind.take().is_some()
    }

    fn holds(&self, key: &str) -> bool {
        self.pressed.iter().any(|code| name_of(*code).as_deref() == Some(key))
    }

    fn complete(&self) -> bool {
        self.chord.iter().all(|key| self.holds(key))
    }

    /// `held` asks Windows whether a key is really down right now, which
    /// repairs a key-up that was missed, for example on the lock screen.
    pub fn handle(&mut self, code: u16, down: bool, held: impl Fn(u16) -> bool) -> Option<Signal> {
        self.pressed.retain(|other| *other == code || held(*other));
        if down {
            self.pressed.insert(code);
        } else {
            self.pressed.remove(&code);
        }

        if let Some(rebind) = &mut self.rebind {
            if down {
                match name_of(code) {
                    Some(key) if !rebind.keys.contains(&key) => rebind.keys.push(key),
                    None => rebind.unknown = rebind.unknown.or(Some(code)),
                    _ => {}
                }
                return None;
            }
            if !self.pressed.is_empty() || (rebind.keys.is_empty() && rebind.unknown.is_none()) {
                return None;
            }
            let rebind = self.rebind.take()?;
            return Some(Signal::Rebound(match rebind.unknown {
                Some(code) => Err(format!("That key is not supported (code {code}).")),
                None => validate(&rebind.keys),
            }));
        }

        if self.active {
            if !self.complete() {
                self.active = false;
                return Some(Signal::Up);
            }
            return None;
        }
        if down && self.complete() {
            self.armed = false;
            self.active = true;
            return Some(Signal::Down);
        }
        let own_key = name_of(code).is_some_and(|name| self.chord.contains(&name));
        if down && own_key {
            return (!std::mem::replace(&mut self.armed, true)).then_some(Signal::Arm);
        }
        if self.armed && (down || !self.chord.iter().any(|key| self.holds(key))) {
            self.armed = false;
            return Some(Signal::Disarm);
        }
        None
    }

    /// Ends a dictation that ran into the time limit. The next one needs the
    /// keys to be pressed again.
    pub fn time_out(&mut self) {
        self.active = false;
        self.pressed.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CTRL: u16 = 0xa2;
    const WIN: u16 = 0x5b;
    const C: u16 = 0x43;

    fn keys(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).into()).collect()
    }

    fn latch() -> Latch {
        Latch::new(keys(&["Ctrl", "Meta"]))
    }

    fn all(_: u16) -> bool {
        true
    }

    #[test]
    fn holds_and_lets_go_in_either_order() {
        let mut latch = latch();
        assert_eq!(latch.handle(CTRL, true, all), Some(Signal::Arm));
        assert_eq!(latch.handle(CTRL, true, all), None, "key repeat");
        assert_eq!(latch.handle(WIN, true, all), Some(Signal::Down));
        assert_eq!(latch.handle(WIN, true, all), None, "key repeat");
        assert_eq!(latch.handle(CTRL, false, all), Some(Signal::Up));
        assert_eq!(latch.handle(WIN, false, all), None);
        assert_eq!(latch.handle(WIN, true, all), Some(Signal::Arm));
        assert_eq!(latch.handle(CTRL, true, all), Some(Signal::Down));
    }

    #[test]
    fn an_ordinary_shortcut_closes_the_microphone_again() {
        let mut latch = latch();
        latch.handle(CTRL, true, all);
        assert_eq!(latch.handle(C, true, all), Some(Signal::Disarm));
        assert_eq!(latch.handle(C, false, all), None);
        assert_eq!(latch.handle(CTRL, false, all), None);
        latch.handle(CTRL, true, all);
        assert_eq!(latch.handle(CTRL, false, all), Some(Signal::Disarm));
    }

    #[test]
    fn a_missed_key_up_does_not_stick() {
        let mut latch = latch();
        latch.handle(WIN, true, all);
        // Win was let go on the lock screen; Windows says it is not held.
        assert_eq!(latch.handle(CTRL, true, |code| code != WIN), None);
    }

    #[test]
    fn learns_a_new_shortcut() {
        let mut latch = latch();
        latch.start_rebind().unwrap();
        assert!(latch.start_rebind().is_err());
        assert_eq!(latch.handle(0xa4, true, all), None);
        assert_eq!(latch.handle(0x20, true, all), None);
        assert_eq!(latch.handle(0x20, false, all), None);
        assert_eq!(
            latch.handle(0xa4, false, all),
            Some(Signal::Rebound(Ok(keys(&["Alt", "Space"]))))
        );
        latch.start_rebind().unwrap();
        latch.handle(0x70, true, all);
        assert!(matches!(latch.handle(0x70, false, all), Some(Signal::Rebound(Err(_)))));
        latch.start_rebind().unwrap();
        assert!(latch.cancel_rebind());
        assert!(!latch.cancel_rebind());
    }

    #[test]
    fn refuses_shortcuts_windows_needs() {
        for bad in [&["Meta", "L"][..], &["X", "Win"], &["Ctrl"], &["A", "A"], &["F1", "Ctrl"], &[]] {
            assert!(validate(&keys(bad)).is_err(), "{bad:?}");
        }
        assert_eq!(validate(&keys(&["windows", "h"])).unwrap(), keys(&["Meta", "H"]));
    }
}
