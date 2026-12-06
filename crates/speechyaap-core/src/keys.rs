//! Platform-neutral key identifiers and gestures.

use std::fmt;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    /// Letters (lower-case), digits and punctuation on the main block.
    Char(char),
    F(u8),
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Enter,
    Escape,
    Tab,
    Backspace,
    Delete,
    Space,
    Insert,
    CapsLock,
    Shift,
    Control,
    Alt,
    Meta,
    /// Numpad keys 0-9.
    Numpad(u8),
    NumpadEnter,
    NumpadPlus,
    NumpadMinus,
    NumpadMultiply,
    NumpadDivide,
    NumpadDelete,
    Other(u32),
}

impl Key {
    pub fn is_modifier(self) -> bool {
        matches!(self, Key::Shift | Key::Control | Key::Alt | Key::Meta | Key::CapsLock)
    }
    pub fn name(self) -> String {
        match self {
            Key::Char(' ') | Key::Space => "space".into(),
            Key::Char(c) => c.to_string(),
            Key::F(n) => format!("f{n}"),
            Key::Up => "upArrow".into(),
            Key::Down => "downArrow".into(),
            Key::Left => "leftArrow".into(),
            Key::Right => "rightArrow".into(),
            Key::Home => "home".into(),
            Key::End => "end".into(),
            Key::PageUp => "pageUp".into(),
            Key::PageDown => "pageDown".into(),
            Key::Enter => "enter".into(),
            Key::Escape => "escape".into(),
            Key::Tab => "tab".into(),
            Key::Backspace => "backspace".into(),
            Key::Delete => "delete".into(),
            Key::Insert => "insert".into(),
            Key::CapsLock => "capsLock".into(),
            Key::Shift => "shift".into(),
            Key::Control => "control".into(),
            Key::Alt => "alt".into(),
            Key::Meta => "meta".into(),
            Key::Numpad(n) => format!("numpad{n}"),
            Key::NumpadEnter => "numpadEnter".into(),
            Key::NumpadPlus => "numpadPlus".into(),
            Key::NumpadMinus => "numpadMinus".into(),
            Key::NumpadMultiply => "numpadMultiply".into(),
            Key::NumpadDivide => "numpadDivide".into(),
            Key::NumpadDelete => "numpadDelete".into(),
            Key::Other(c) => format!("key{c}"),
        }
    }
    /// Human-friendly spoken name.
    pub fn spoken(self) -> String {
        match self {
            Key::Up => "up arrow".into(),
            Key::Down => "down arrow".into(),
            Key::Left => "left arrow".into(),
            Key::Right => "right arrow".into(),
            Key::PageUp => "page up".into(),
            Key::PageDown => "page down".into(),
            Key::CapsLock => "caps lock".into(),
            Key::Char('.') => "period".into(),
            Key::Char(',') => "comma".into(),
            Key::Char('[') => "left bracket".into(),
            Key::Char(']') => "right bracket".into(),
            Key::Char('-') => "dash".into(),
            Key::Char('=') => "equals".into(),
            Key::Char('/') => "slash".into(),
            Key::Char(';') => "semicolon".into(),
            other => other.name(),
        }
    }
}

impl FromStr for Key {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let l = s.to_ascii_lowercase();
        Ok(match l.as_str() {
            "uparrow" | "up" => Key::Up,
            "downarrow" | "down" => Key::Down,
            "leftarrow" | "left" => Key::Left,
            "rightarrow" | "right" => Key::Right,
            "home" => Key::Home,
            "end" => Key::End,
            "pageup" => Key::PageUp,
            "pagedown" => Key::PageDown,
            "enter" | "return" => Key::Enter,
            "escape" | "esc" => Key::Escape,
            "tab" => Key::Tab,
            "backspace" => Key::Backspace,
            "delete" | "del" => Key::Delete,
            "space" => Key::Space,
            "insert" => Key::Insert,
            "capslock" => Key::CapsLock,
            "control" | "ctrl" => Key::Control,
            "shift" => Key::Shift,
            "alt" | "option" => Key::Alt,
            "meta" | "command" | "cmd" => Key::Meta,
            "numpadenter" => Key::NumpadEnter,
            "numpadplus" => Key::NumpadPlus,
            "numpadminus" => Key::NumpadMinus,
            "numpadmultiply" => Key::NumpadMultiply,
            "numpaddivide" => Key::NumpadDivide,
            "numpaddelete" => Key::NumpadDelete,
            _ => {
                if let Some(n) = l.strip_prefix("numpad").and_then(|n| n.parse().ok()) {
                    Key::Numpad(n)
                } else if let Some(n) = l.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()) {
                    Key::F(n)
                } else if l.chars().count() == 1 {
                    Key::Char(l.chars().next().unwrap())
                } else {
                    return Err(format!("unknown key '{s}'"));
                }
            }
        })
    }
}

/// Modifier bitset. `SPEECHYAAP` is the screen reader modifier (CapsLock on every OS;
/// additionally Insert on Windows/Linux and Control+Option on macOS).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Mods(pub u8);

impl Mods {
    pub const NONE: Mods = Mods(0);
    pub const SPEECHYAAP: Mods = Mods(1);
    pub const CTRL: Mods = Mods(2);
    pub const ALT: Mods = Mods(4);
    pub const SHIFT: Mods = Mods(8);
    pub const META: Mods = Mods(16);

    pub fn has(self, m: Mods) -> bool {
        self.0 & m.0 == m.0
    }
    pub fn with(self, m: Mods) -> Mods {
        Mods(self.0 | m.0)
    }
    pub fn without(self, m: Mods) -> Mods {
        Mods(self.0 & !m.0)
    }
}

impl std::ops::BitOr for Mods {
    type Output = Mods;
    fn bitor(self, rhs: Mods) -> Mods {
        Mods(self.0 | rhs.0)
    }
}

impl fmt::Debug for Mods {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.describe("+"))
    }
}

impl Mods {
    fn describe(self, sep: &str) -> String {
        let mut parts = vec![];
        if self.has(Mods::SPEECHYAAP) {
            parts.push("speechyaap");
        }
        if self.has(Mods::CTRL) {
            parts.push("control");
        }
        if self.has(Mods::ALT) {
            parts.push("alt");
        }
        if self.has(Mods::SHIFT) {
            parts.push("shift");
        }
        if self.has(Mods::META) {
            parts.push("meta");
        }
        parts.join(sep)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Gesture {
    pub mods: Mods,
    pub key: Key,
}

impl Gesture {
    pub fn new(mods: Mods, key: Key) -> Self {
        Gesture { mods, key }
    }
    pub fn spoken(&self) -> String {
        let m = self.mods.describe(" ");
        if m.is_empty() {
            self.key.spoken()
        } else {
            format!("{m} {}", self.key.spoken())
        }
    }
}

impl fmt::Debug for Gesture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self}")
    }
}

impl fmt::Display for Gesture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let m = self.mods.describe("+");
        if m.is_empty() {
            write!(f, "{}", self.key.name())
        } else {
            write!(f, "{m}+{}", self.key.name())
        }
    }
}

impl FromStr for Gesture {
    type Err = String;
    /// Parses NVDA-style gesture ids: `speechyaap+shift+upArrow`, `nvda+f12`, `control+home`.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let s = s.trim().trim_start_matches("kb:");
        let parts: Vec<&str> = s.split('+').collect();
        let (key_part, mod_parts) = match parts.split_last() {
            // "speechyaap+shift++" style for the plus key
            Some((last, rest)) if last.is_empty() && !rest.is_empty() => ("+", &rest[..rest.len() - 1]),
            Some((last, rest)) => (*last, rest),
            None => return Err("empty gesture".into()),
        };
        let mut mods = Mods::NONE;
        for m in mod_parts {
            mods = mods.with(match m.to_ascii_lowercase().as_str() {
                "speechyaap" | "lumen" | "nvda" | "sr" => Mods::SPEECHYAAP,
                "control" | "ctrl" => Mods::CTRL,
                "alt" | "option" | "opt" => Mods::ALT,
                "shift" => Mods::SHIFT,
                "meta" | "cmd" | "command" | "windows" | "super" => Mods::META,
                other => return Err(format!("unknown modifier '{other}'")),
            });
        }
        Ok(Gesture { mods, key: key_part.parse()? })
    }
}

/// A raw key event delivered by a platform input hook.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeyEvent {
    pub key: Key,
    pub down: bool,
    /// Physical modifiers held (not including SPEECHYAAP; the router tracks that).
    pub mods: Mods,
    /// Character the key would type with the current layout, if any.
    pub text: Option<char>,
    /// OS auto-repeat.
    pub repeat: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_gestures() {
        let g: Gesture = "nvda+shift+upArrow".parse().unwrap();
        assert_eq!(g, Gesture::new(Mods::SPEECHYAAP | Mods::SHIFT, Key::Up));
        let g: Gesture = "speechyaap+f12".parse().unwrap();
        assert_eq!(g.key, Key::F(12));
        let g: Gesture = "kb:control+home".parse().unwrap();
        assert_eq!(g, Gesture::new(Mods::CTRL, Key::Home));
        let g: Gesture = "speechyaap+.".parse().unwrap();
        assert_eq!(g.key, Key::Char('.'));
        assert_eq!(g.to_string(), "speechyaap+.");
        assert_eq!("lumen+.".parse::<Gesture>().unwrap(), g);
        assert_eq!("speechyaap+control+shift+upArrow".parse::<Gesture>().unwrap().to_string(), "speechyaap+control+shift+upArrow");
        assert!("hyper+x".parse::<Gesture>().is_err());
    }

    #[test]
    fn spoken_gesture() {
        let g: Gesture = "speechyaap+shift+upArrow".parse().unwrap();
        assert_eq!(g.spoken(), "speechyaap shift up arrow");
    }
}
