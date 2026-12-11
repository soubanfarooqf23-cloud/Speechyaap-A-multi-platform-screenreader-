#![allow(non_upper_case_globals)]
//! Global keyboard hook via a CGEventTap, plus CapsLock-as-modifier support.
//!
//! macOS does not deliver key-up for CapsLock, so it cannot be held as a
//! modifier. Speechyaap remaps CapsLock → F18 at the HID layer with `hidutil`
//! (non-persistent, restored on exit) and treats F18 as the Speechyaap key,
//! which gives the same "CapsLock + key" gestures as Windows and Linux.

use speechyaap_core::LockExt;
use super::ffi::*;
use speechyaap_core::keys::{Key, KeyEvent, Mods};
use speechyaap_core::router::{Decision, InputRouter};
use std::ffi::c_void;
use std::process::Command;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::{Arc, Mutex};

/// Marks events Speechyaap itself injects so the tap lets them through.
pub const INJECT_MAGIC: i64 = 0x4C554D45; // "LUME"

const KVK_F18: u16 = 0x4F;

static TAP: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

pub fn map_keycode(code: u16) -> Key {
    let ch = |c: char| Key::Char(c);
    match code {
        0x00 => ch('a'), 0x01 => ch('s'), 0x02 => ch('d'), 0x03 => ch('f'), 0x04 => ch('h'), 0x05 => ch('g'),
        0x06 => ch('z'), 0x07 => ch('x'), 0x08 => ch('c'), 0x09 => ch('v'), 0x0B => ch('b'), 0x0C => ch('q'),
        0x0D => ch('w'), 0x0E => ch('e'), 0x0F => ch('r'), 0x10 => ch('y'), 0x11 => ch('t'), 0x12 => ch('1'),
        0x13 => ch('2'), 0x14 => ch('3'), 0x15 => ch('4'), 0x16 => ch('6'), 0x17 => ch('5'), 0x18 => ch('='),
        0x19 => ch('9'), 0x1A => ch('7'), 0x1B => ch('-'), 0x1C => ch('8'), 0x1D => ch('0'), 0x1E => ch(']'),
        0x1F => ch('o'), 0x20 => ch('u'), 0x21 => ch('['), 0x22 => ch('i'), 0x23 => ch('p'), 0x25 => ch('l'),
        0x26 => ch('j'), 0x27 => ch('\''), 0x28 => ch('k'), 0x29 => ch(';'), 0x2A => ch('\\'), 0x2B => ch(','),
        0x2C => ch('/'), 0x2D => ch('n'), 0x2E => ch('m'), 0x2F => ch('.'), 0x32 => ch('`'),
        0x24 => Key::Enter,
        0x30 => Key::Tab,
        0x31 => Key::Space,
        0x33 => Key::Backspace,
        0x35 => Key::Escape,
        0x37 | 0x36 => Key::Meta,
        0x38 | 0x3C => Key::Shift,
        0x39 => Key::CapsLock,
        0x3A | 0x3D => Key::Alt,
        0x3B | 0x3E => Key::Control,
        KVK_F18 => Key::CapsLock, // remapped CapsLock
        0x72 => Key::Insert,      // "Help" key = Insert on PC keyboards
        0x73 => Key::Home,
        0x74 => Key::PageUp,
        0x75 => Key::Delete,
        0x77 => Key::End,
        0x79 => Key::PageDown,
        0x7B => Key::Left,
        0x7C => Key::Right,
        0x7D => Key::Down,
        0x7E => Key::Up,
        0x7A => Key::F(1), 0x78 => Key::F(2), 0x63 => Key::F(3), 0x76 => Key::F(4), 0x60 => Key::F(5),
        0x61 => Key::F(6), 0x62 => Key::F(7), 0x64 => Key::F(8), 0x65 => Key::F(9), 0x6D => Key::F(10),
        0x67 => Key::F(11), 0x6F => Key::F(12),
        0x52 => Key::Numpad(0), 0x53 => Key::Numpad(1), 0x54 => Key::Numpad(2), 0x55 => Key::Numpad(3),
        0x56 => Key::Numpad(4), 0x57 => Key::Numpad(5), 0x58 => Key::Numpad(6), 0x59 => Key::Numpad(7),
        0x5B => Key::Numpad(8), 0x5C => Key::Numpad(9),
        0x4C => Key::NumpadEnter, 0x45 => Key::NumpadPlus, 0x4E => Key::NumpadMinus,
        0x43 => Key::NumpadMultiply, 0x4B => Key::NumpadDivide, 0x41 => Key::NumpadDelete,
        other => Key::Other(other as u32),
    }
}

/// Reverse mapping for key injection.
pub fn keycode_for(key: Key) -> Option<u16> {
    (0u16..0x80).find(|c| *c != KVK_F18 && map_keycode(*c) == key)
}

fn mods_from_flags(f: u64) -> Mods {
    let mut m = Mods::NONE;
    if f & kCGEventFlagMaskShift != 0 {
        m = m.with(Mods::SHIFT);
    }
    if f & kCGEventFlagMaskControl != 0 {
        m = m.with(Mods::CTRL);
    }
    if f & kCGEventFlagMaskAlternate != 0 {
        m = m.with(Mods::ALT);
    }
    if f & kCGEventFlagMaskCommand != 0 {
        m = m.with(Mods::META);
    }
    m
}

fn modifier_flag(key: Key) -> u64 {
    match key {
        Key::Shift => kCGEventFlagMaskShift,
        Key::Control => kCGEventFlagMaskControl,
        Key::Alt => kCGEventFlagMaskAlternate,
        Key::Meta => kCGEventFlagMaskCommand,
        Key::CapsLock => kCGEventFlagMaskAlphaShift,
        _ => 0,
    }
}

struct Ctx {
    router: Arc<InputRouter>,
    on_toggle_caps: Box<dyn Fn() + Send>,
    debug: bool,
}

extern "C" fn tap_cb(_proxy: CGEventTapProxy, ty: u32, event: CGEventRef, user: *mut c_void) -> CGEventRef {
    if ty == kCGEventTapDisabledByTimeout || ty == kCGEventTapDisabledByUserInput {
        let t = TAP.load(Ordering::SeqCst);
        if !t.is_null() {
            let ctx = unsafe { &*(user as *const Ctx) };
            ctx.router.reset_held_keys();
            unsafe { CGEventTapEnable(t, true) };
        }
        return event;
    }
    let res = std::panic::catch_unwind(|| unsafe {
        if CGEventGetIntegerValueField(event, kCGEventSourceUserData) == INJECT_MAGIC {
            return Decision::Pass;
        }
        let ctx = &*(user as *const Ctx);
        let code = CGEventGetIntegerValueField(event, kCGKeyboardEventKeycode) as u16;
        if ctx.debug {
            log::debug!("tap: type {ty} key {code}");
        }
        let flags = CGEventGetFlags(event);
        let key = map_keycode(code);
        let (down, text) = match ty {
            kCGEventKeyDown => {
                let mut buf = [0u16; 4];
                let mut n = 0usize;
                CGEventKeyboardGetUnicodeString(event, 4, &mut n, buf.as_mut_ptr());
                let text = char::decode_utf16(buf[..n.min(4)].iter().copied()).next().and_then(|r| r.ok());
                (true, text)
            }
            kCGEventKeyUp => (false, None),
            kCGEventFlagsChanged => {
                if key == Key::CapsLock && code == 0x39 {
                    // Raw CapsLock (remap not active): its flag toggles; treat as tap.
                    return Decision::Pass;
                }
                let f = modifier_flag(key);
                (f != 0 && flags & f != 0, None)
            }
            _ => return Decision::Pass,
        };
        let repeat = CGEventGetIntegerValueField(event, kCGKeyboardEventAutorepeat) != 0;
        let d = ctx.router.handle(KeyEvent { key, down, mods: mods_from_flags(flags), text, repeat });
        if d == Decision::SwallowAndToggleCapsLock {
            (ctx.on_toggle_caps)();
        }
        d
    });
    match res {
        Ok(Decision::Pass) | Err(_) => event,
        Ok(_) => std::ptr::null_mut(),
    }
}

pub fn spawn(router: Arc<InputRouter>, on_toggle_caps: Box<dyn Fn() + Send>) -> Result<(), String> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("key-tap".into())
        .spawn(move || unsafe {
            let ctx = Box::into_raw(Box::new(Ctx { router, on_toggle_caps, debug: std::env::var_os("SPEECHYAAP_TAP_DEBUG").or_else(|| std::env::var_os("LUMEN_TAP_DEBUG")).is_some() }));
            let mask = (1u64 << kCGEventKeyDown) | (1u64 << kCGEventKeyUp) | (1u64 << kCGEventFlagsChanged);
            let tap = CGEventTapCreate(kCGSessionEventTap, kCGHeadInsertEventTap, kCGEventTapOptionDefault, mask, tap_cb, ctx as *mut c_void);
            if tap.is_null() {
                let _ = tx.send(Err("could not create keyboard event tap: grant Accessibility and Input Monitoring permission".to_string()));
                drop(Box::from_raw(ctx));
                return;
            }
            TAP.store(tap, Ordering::SeqCst);
            let src = CFMachPortCreateRunLoopSource(std::ptr::null(), tap, 0);
            CFRunLoopAddSource(CFRunLoopGetCurrent(), src, kCFRunLoopCommonModes);
            CGEventTapEnable(tap, true);
            let _ = tx.send(Ok(()));
            CFRunLoopRun();
        })
        .map_err(|e| e.to_string())?;
    rx.recv().map_err(|e| e.to_string())?
}

// --- CapsLock → F18 remap (hidutil) -------------------------------------

// Save only the CapsLock entry so changes to other mappings survive exit.
static SAVED_CAPS: Mutex<Option<Vec<(u64, u64)>>> = Mutex::new(None);

const CAPS_SRC: u64 = 0x7_0000_0039;
const F18_DST: u64 = 0x7_0000_006D;

fn current_mapping() -> Result<Vec<(u64, u64)>, String> {
    let out = Command::new("hidutil").args(["property", "--get", "UserKeyMapping"]).output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).into());
    }
    checked_mapping(&String::from_utf8_lossy(&out.stdout))
}

pub fn remap_capslock() -> Result<(), String> {
    let mut entries = current_mapping()?;
    let saved = entries.iter().copied().filter(|(s, _)| *s == CAPS_SRC).collect();
    entries.retain(|(s, _)| *s != CAPS_SRC);
    entries.push((CAPS_SRC, F18_DST));
    set_mapping(&entries)?;
    *SAVED_CAPS.lock_ok() = Some(saved);
    Ok(())
}

pub fn restore_capslock() {
    if let Some(saved) = SAVED_CAPS.lock_ok().take() {
        let result = current_mapping().and_then(|mut entries| {
            if entries.contains(&(CAPS_SRC, F18_DST)) {
                entries.retain(|entry| *entry != (CAPS_SRC, F18_DST));
                entries.extend(saved.into_iter().filter(|e| *e != (CAPS_SRC, F18_DST)));
                set_mapping(&entries)?;
            }
            Ok(())
        });
        if let Err(e) = result {
            log::warn!("could not restore CapsLock mapping: {e}");
        }
    }
}

fn set_mapping(entries: &[(u64, u64)]) -> Result<(), String> {
    let body: Vec<String> = entries
        .iter()
        .map(|(s, d)| format!("{{\"HIDKeyboardModifierMappingSrc\":{s},\"HIDKeyboardModifierMappingDst\":{d}}}"))
        .collect();
    let json = format!("{{\"UserKeyMapping\":[{}]}}", body.join(","));
    let st = Command::new("hidutil").args(["property", "--set", &json]).output().map_err(|e| e.to_string())?;
    if st.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&st.stderr).into())
    }
}

/// Parses hidutil's plist-ish output: `HIDKeyboardModifierMappingSrc = 30064771129;`
pub fn parse_mapping(s: &str) -> Vec<(u64, u64)> {
    checked_mapping(s).unwrap_or_default()
}

fn checked_mapping(s: &str) -> Result<Vec<(u64, u64)>, String> {
    // Newer macOS prints one table row per keyboard device:
    // `RegistryID  Key  Value` then `1000009  UserKeyMapping  ( ... )`.
    // Merge them without duplicates, so the global list never grows.
    let mut merged: Vec<(u64, u64)> = vec![];
    let mut add = |entries: Vec<(u64, u64)>| {
        for e in entries {
            if !merged.contains(&e) {
                merged.push(e);
            }
        }
    };
    if s.trim_start().starts_with("RegistryID") {
        let mut block = String::new();
        for line in s.lines().skip(1) {
            if let Some(rest) = line.split_once("UserKeyMapping").map(|(_, r)| r) {
                if !block.trim().is_empty() {
                    add(checked_list(&block)?);
                }
                block = rest.to_string();
            } else {
                block.push('\n');
                block.push_str(line);
            }
        }
        if !block.trim().is_empty() {
            add(checked_list(&block)?);
        }
    } else {
        add(checked_list(s)?);
    }
    Ok(merged)
}

fn checked_list(s: &str) -> Result<Vec<(u64, u64)>, String> {
    let invalid = || "unrecognised hidutil mapping format".to_string();
    if s.trim().is_empty() || s.trim() == "(null)" {
        return Ok(vec![]);
    }
    let list = s.trim().strip_prefix('(').and_then(|s| s.strip_suffix(')')).ok_or_else(invalid)?;
    if list.trim().is_empty() {
        return Ok(vec![]);
    }
    list.split(',').map(|entry| {
        let fields = entry.trim().strip_prefix('{').and_then(|s| s.strip_suffix('}')).ok_or_else(invalid)?;
        let (mut src, mut dst) = (None, None);
        for field in fields.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            let (key, value) = field.split_once('=').ok_or_else(invalid)?;
            let value = value.trim();
            let number = match value.strip_prefix("0x") {
                Some(hex) => u64::from_str_radix(hex, 16),
                None => value.parse(),
            }.map_err(|_| invalid())?;
            match key.trim() {
                "HIDKeyboardModifierMappingSrc" if src.is_none() => src = Some(number),
                "HIDKeyboardModifierMappingDst" if dst.is_none() => dst = Some(number),
                _ => return Err(invalid()),
            }
        }
        src.zip(dst).ok_or_else(invalid)
    }).collect()
}

/// Toggle the real CapsLock state through IOKit (double-tap of the Speechyaap key).
pub fn toggle_caps_lock() {
    unsafe {
        let service = IOServiceGetMatchingService(0, IOServiceMatching(c"IOHIDSystem".as_ptr()));
        if service == 0 {
            return;
        }
        let mut conn = 0u32;
        if IOServiceOpen(service, mach_task_self_, 1, &mut conn) == 0 {
            let mut state = false;
            IOHIDGetModifierLockState(conn, 1, &mut state);
            IOHIDSetModifierLockState(conn, 1, !state);
            IOServiceClose(conn);
        }
        IOObjectRelease(service);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keycodes() {
        assert_eq!(map_keycode(0x6F), Key::F(12));
        assert_eq!(map_keycode(KVK_F18), Key::CapsLock);
        assert_eq!(keycode_for(Key::Char('t')), Some(0x11));
        assert_eq!(keycode_for(Key::Enter), Some(0x24));
    }
    #[test]
    fn hidutil_parse() {
        let s = "(\n    {\n        HIDKeyboardModifierMappingDst = 30064771181;\n        HIDKeyboardModifierMappingSrc = 30064771129;\n    }\n)";
        assert_eq!(parse_mapping(s), vec![(CAPS_SRC, F18_DST)]);
        assert!(checked_mapping(&s.replace("30064771181", "unknown")).is_err());
        assert_eq!(parse_mapping("(null)"), vec![]);
        // macOS 26+: one row per device, with copies left by older builds.
        let entry = "        {\n        HIDKeyboardModifierMappingDst = 30064771181;\n        HIDKeyboardModifierMappingSrc = 30064771129;\n    }";
        let table = format!("RegistryID  Key                   Value\n100000953   UserKeyMapping   (\n{entry},\n{entry}\n)\n100000a12   UserKeyMapping   (\n{entry}\n)\n");
        assert_eq!(checked_mapping(&table), Ok(vec![(CAPS_SRC, F18_DST)]));
        let mixed = table.replacen("(\n", "(\n        {\n        HIDKeyboardModifierMappingDst = 30064771300;\n        HIDKeyboardModifierMappingSrc = 30064771301;\n    },\n", 1);
        assert_eq!(parse_mapping(&mixed), vec![(30064771301, 30064771300), (CAPS_SRC, F18_DST)]);
    }
}
