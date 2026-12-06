//! evdev keyboard capture with grab + uinput re-emit, so Speechyaap can swallow
//! its own chords on both X11 and Wayland. Needs membership of the `input`
//! group (and write access to /dev/uinput).

use evdev::{Device, EventType, InputEvent, KeyCode};
use speechyaap_core::keys::{Key, KeyEvent, Mods};
use speechyaap_core::router::{Decision, InputRouter};
use std::sync::Arc;

pub fn map_key(code: u16) -> Key {
    let letters = "qwertyuiop"; // 16..25
    let row2 = "asdfghjkl"; // 30..38
    let row3 = "zxcvbnm"; // 44..50
    match code {
        2..=10 => Key::Char((b'1' + (code - 2) as u8) as char),
        11 => Key::Char('0'),
        12 => Key::Char('-'),
        13 => Key::Char('='),
        14 => Key::Backspace,
        15 => Key::Tab,
        16..=25 => Key::Char(letters.as_bytes()[(code - 16) as usize] as char),
        26 => Key::Char('['),
        27 => Key::Char(']'),
        28 => Key::Enter,
        29 | 97 => Key::Control,
        30..=38 => Key::Char(row2.as_bytes()[(code - 30) as usize] as char),
        39 => Key::Char(';'),
        40 => Key::Char('\''),
        41 => Key::Char('`'),
        42 | 54 => Key::Shift,
        43 => Key::Char('\\'),
        44..=50 => Key::Char(row3.as_bytes()[(code - 44) as usize] as char),
        51 => Key::Char(','),
        52 => Key::Char('.'),
        53 => Key::Char('/'),
        55 => Key::NumpadMultiply,
        56 | 100 => Key::Alt,
        57 => Key::Space,
        58 => Key::CapsLock,
        59..=68 => Key::F((code - 58) as u8),
        87 => Key::F(11),
        88 => Key::F(12),
        71 => Key::Numpad(7),
        72 => Key::Numpad(8),
        73 => Key::Numpad(9),
        74 => Key::NumpadMinus,
        75 => Key::Numpad(4),
        76 => Key::Numpad(5),
        77 => Key::Numpad(6),
        78 => Key::NumpadPlus,
        79 => Key::Numpad(1),
        80 => Key::Numpad(2),
        81 => Key::Numpad(3),
        82 => Key::Numpad(0),
        83 => Key::NumpadDelete,
        96 => Key::NumpadEnter,
        98 => Key::NumpadDivide,
        102 => Key::Home,
        103 => Key::Up,
        104 => Key::PageUp,
        105 => Key::Left,
        106 => Key::Right,
        107 => Key::End,
        108 => Key::Down,
        109 => Key::PageDown,
        110 => Key::Insert,
        111 => Key::Delete,
        1 => Key::Escape,
        125 | 126 => Key::Meta,
        other => Key::Other(other as u32),
    }
}

pub fn code_for(key: Key) -> Option<u16> {
    (1u16..200).find(|c| map_key(*c) == key)
}

/// US-layout character for echo (the router only uses it for typed-char speech).
fn typed(key: Key, shift: bool) -> Option<char> {
    let Key::Char(c) = key else {
        return (key == Key::Space).then_some(' ');
    };
    if !shift {
        return Some(c);
    }
    Some(match c {
        'a'..='z' => c.to_ascii_uppercase(),
        '1' => '!',
        '2' => '@',
        '3' => '#',
        '4' => '$',
        '5' => '%',
        '6' => '^',
        '7' => '&',
        '8' => '*',
        '9' => '(',
        '0' => ')',
        '-' => '_',
        '=' => '+',
        '[' => '{',
        ']' => '}',
        ';' => ':',
        '\'' => '"',
        ',' => '<',
        '.' => '>',
        '/' => '?',
        '\\' => '|',
        '`' => '~',
        o => o,
    })
}

fn keyboards() -> Vec<(std::path::PathBuf, Device)> {
    evdev::enumerate().filter(|(_, d)| d.supported_keys().is_some_and(|k| k.contains(KeyCode::KEY_A) && k.contains(KeyCode::KEY_SPACE))).collect()
}

pub fn spawn(router: Arc<InputRouter>) -> Result<(), String> {
    let kbs = keyboards();
    if kbs.is_empty() {
        return Err("no readable keyboard devices; add your user to the 'input' group".into());
    }
    for (path, mut dev) in kbs {
        let router = router.clone();
        let grabbed = dev.grab().is_ok();
        let mut vdev = if grabbed {
            let keys = dev.supported_keys().map(|k| k.iter().collect::<evdev::AttributeSet<KeyCode>>());
            keys.and_then(|k| evdev::uinput::VirtualDevice::builder().ok()?.name("Speechyaap virtual keyboard").with_keys(&k).ok()?.build().ok())
        } else {
            None
        };
        if grabbed && vdev.is_none() {
            // Cannot re-emit: release the grab rather than eat the user's typing.
            let _ = dev.ungrab();
        }
        let swallow = vdev.is_some();
        if !swallow {
            log::warn!("{}: listen-only (no uinput); Speechyaap chords will also reach applications", path.display());
        }
        std::thread::Builder::new()
            .name("evdev".into())
            .spawn(move || {
                let mut mods = Mods::NONE;
                loop {
                    let Ok(events) = dev.fetch_events() else { return };
                    let batch: Vec<InputEvent> = events.collect();
                    let mut out: Vec<InputEvent> = vec![];
                    for ev in batch {
                        if ev.event_type() != EventType::KEY {
                            out.push(ev);
                            continue;
                        }
                        let key = map_key(ev.code());
                        let (down, repeat) = (ev.value() != 0, ev.value() == 2);
                        let flag = match key {
                            Key::Shift => Mods::SHIFT,
                            Key::Control => Mods::CTRL,
                            Key::Alt => Mods::ALT,
                            Key::Meta => Mods::META,
                            _ => Mods::NONE,
                        };
                        let before = mods;
                        if flag != Mods::NONE {
                            mods = if down { mods.with(flag) } else { mods.without(flag) };
                        }
                        let text = if down { typed(key, before.has(Mods::SHIFT)) } else { None };
                        let d = router.handle(KeyEvent { key, down, mods: before, text, repeat });
                        match d {
                            Decision::Pass => out.push(ev),
                            Decision::Swallow => {}
                            Decision::SwallowAndToggleCapsLock => {
                                out.push(InputEvent::new(EventType::KEY.0, 58, 1));
                                out.push(InputEvent::new(EventType::KEY.0, 58, 0));
                            }
                        }
                    }
                    if let Some(v) = vdev.as_mut() {
                        if !out.is_empty() {
                            if let Err(e) = v.emit(&out) {
                                log::error!("virtual keyboard output failed: {e}; releasing physical keyboard");
                                return;
                            }
                        }
                    }
                }
            })
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keymap() {
        assert_eq!(map_key(30), Key::Char('a'));
        assert_eq!(map_key(88), Key::F(12));
        assert_eq!(map_key(58), Key::CapsLock);
        assert_eq!(code_for(Key::Char('t')), Some(20));
        assert_eq!(typed(Key::Char('2'), true), Some('@'));
    }
}
