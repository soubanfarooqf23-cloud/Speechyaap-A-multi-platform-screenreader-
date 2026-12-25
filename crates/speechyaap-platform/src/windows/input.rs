//! WH_KEYBOARD_LL hook.

use speechyaap_core::LockExt;
use speechyaap_core::keys::{Key, KeyEvent, Mods};
use speechyaap_core::router::{Decision, InputRouter};
use std::collections::HashSet;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub(super) const INJECT_MAGIC: usize = 0x4C554D45;

static ROUTER: OnceLock<Arc<InputRouter>> = OnceLock::new();
/// Tick of the last hook callback; used to detect a hook Windows removed.
static LAST_HOOK_TICK: AtomicU32 = AtomicU32::new(0);
static DOWN: Mutex<Option<HashSet<u32>>> = Mutex::new(None);

pub fn map_vk(vk: u32, extended: bool) -> Key {
    match vk {
        0x41..=0x5A => Key::Char((vk as u8 - 0x41 + b'a') as char),
        0x30..=0x39 => Key::Char((vk as u8) as char),
        0x70..=0x87 => Key::F((vk - 0x70 + 1) as u8),
        0x08 => Key::Backspace,
        0x09 => Key::Tab,
        0x0D => if extended { Key::NumpadEnter } else { Key::Enter },
        0x1B => Key::Escape,
        0x20 => Key::Space,
        0x14 => Key::CapsLock,
        0x10 | 0xA0 | 0xA1 => Key::Shift,
        0x11 | 0xA2 | 0xA3 => Key::Control,
        0x12 | 0xA4 | 0xA5 => Key::Alt,
        0x5B | 0x5C => Key::Meta,
        // Navigation keys: the non-extended variants are the numpad keys with NumLock off.
        0x2D => if extended { Key::Insert } else { Key::Numpad(0) },
        0x2E => if extended { Key::Delete } else { Key::NumpadDelete },
        0x24 => if extended { Key::Home } else { Key::Numpad(7) },
        0x23 => if extended { Key::End } else { Key::Numpad(1) },
        0x21 => if extended { Key::PageUp } else { Key::Numpad(9) },
        0x22 => if extended { Key::PageDown } else { Key::Numpad(3) },
        0x26 => if extended { Key::Up } else { Key::Numpad(8) },
        0x28 => if extended { Key::Down } else { Key::Numpad(2) },
        0x25 => if extended { Key::Left } else { Key::Numpad(4) },
        0x27 => if extended { Key::Right } else { Key::Numpad(6) },
        0x0C => Key::Numpad(5),
        0x60..=0x69 => Key::Numpad((vk - 0x60) as u8),
        0x6A => Key::NumpadMultiply,
        0x6B => Key::NumpadPlus,
        0x6D => Key::NumpadMinus,
        0x6E => Key::NumpadDelete,
        0x6F => Key::NumpadDivide,
        0xBA => Key::Char(';'),
        0xBB => Key::Char('='),
        0xBC => Key::Char(','),
        0xBD => Key::Char('-'),
        0xBE => Key::Char('.'),
        0xBF => Key::Char('/'),
        0xC0 => Key::Char('`'),
        0xDB => Key::Char('['),
        0xDC => Key::Char('\\'),
        0xDD => Key::Char(']'),
        0xDE => Key::Char('\''),
        other => Key::Other(other),
    }
}

pub fn vk_for(key: Key) -> Option<(u16, bool)> {
    if key == Key::NumpadEnter {
        return Some((0x0D, true));
    }
    let ext = [0x6F, 0x2D, 0x2E, 0x24, 0x23, 0x21, 0x22, 0x26, 0x28, 0x25, 0x27];
    (1u32..0xFF).find_map(|vk| {
        let e = ext.contains(&vk);
        (map_vk(vk, e) == key).then_some((vk as u16, e))
    })
}

fn mods_now() -> Mods {
    let down = |vk: VIRTUAL_KEY| unsafe { (GetAsyncKeyState(vk.0 as i32) as u16 & 0x8000) != 0 };
    let mut m = Mods::NONE;
    if down(VK_SHIFT) {
        m = m.with(Mods::SHIFT);
    }
    if down(VK_CONTROL) {
        m = m.with(Mods::CTRL);
    }
    if down(VK_MENU) {
        m = m.with(Mods::ALT);
    }
    if down(VK_LWIN) || down(VK_RWIN) {
        m = m.with(Mods::META);
    }
    m
}

fn typed_char(vk: u32, mods: Mods) -> Option<char> {
    let c = unsafe { MapVirtualKeyW(vk, MAPVK_VK_TO_CHAR) } & 0xFFFF;
    let c = char::from_u32(c)?;
    if c.is_control() {
        return None;
    }
    Some(if mods.has(Mods::SHIFT) { c.to_ascii_uppercase() } else { c.to_ascii_lowercase() })
}

unsafe extern "system" fn hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    LAST_HOOK_TICK.store(GetTickCount(), Ordering::Relaxed);
    if code < 0 {
        return CallNextHookEx(None, code, wparam, lparam);
    }
    let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
    const LLKHF_EXTENDED: u32 = 0x01;
    const LLKHF_INJECTED: u32 = 0x10;
    if kb.flags.0 & LLKHF_INJECTED != 0 && kb.dwExtraInfo == INJECT_MAGIC {
        return CallNextHookEx(None, code, wparam, lparam);
    }
    let Some(router) = ROUTER.get() else { return CallNextHookEx(None, code, wparam, lparam) };
    let msg = wparam.0 as u32;
    let down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
    // VK_PACKET: a character sent as text (on-screen keyboards, IMEs,
    // dictation, AutoHotkey). The character is in the scan code.
    const VK_PACKET: u32 = 0xE7;
    let packet = (kb.vkCode == VK_PACKET).then(|| char::from_u32(kb.scanCode)).flatten().filter(|c| !c.is_control());
    let key = match packet {
        Some(c) => Key::Char(c.to_lowercase().next().unwrap_or(c)),
        None => map_vk(kb.vkCode, kb.flags.0 & LLKHF_EXTENDED != 0),
    };
    let vk = kb.vkCode;
    let d = std::panic::catch_unwind(|| {
        let repeat = {
            let mut g = DOWN.lock_ok();
            let set = g.get_or_insert_with(HashSet::new);
            if down { !set.insert(vk) } else {
                set.remove(&vk);
                false
            }
        };
        let mods = mods_now();
        let text = if !down {
            None
        } else if packet.is_some() {
            packet
        } else {
            typed_char(vk, mods)
        };
        router.handle(KeyEvent { key, down, mods, text, repeat })
    })
    .unwrap_or(Decision::Pass);
    match d {
        Decision::Pass => CallNextHookEx(None, code, wparam, lparam),
        Decision::Swallow => LRESULT(1),
        Decision::SwallowAndToggleCapsLock => {
            toggle_caps_lock();
            LRESULT(1)
        }
    }
}

pub fn toggle_caps_lock() {
    let mk = |up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: VK_CAPITAL, wScan: 0, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, time: 0, dwExtraInfo: INJECT_MAGIC },
        },
    };
    unsafe {
        SendInput(&[mk(false), mk(true)], std::mem::size_of::<INPUT>() as i32);
    }
}

/// Reset the router's held-key state (e.g. after the secure desktop).
pub fn reset_held_keys() {
    if let Some(r) = ROUTER.get() {
        r.reset_held_keys();
    }
}

pub fn spawn(router: Arc<InputRouter>) -> Result<(), String> {
    let _ = ROUTER.set(router);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("kbd-hook".into())
        .spawn(move || unsafe {
            let hmod = GetModuleHandleW(None).ok().map(|m| m.into());
            let mut hhook = match SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), hmod, 0) {
                Ok(h) => {
                    LAST_HOOK_TICK.store(GetTickCount(), Ordering::Relaxed);
                    let _ = tx.send(Ok(()));
                    h
                }
                Err(e) => {
                    let _ = tx.send(Err(e.to_string()));
                    return;
                }
            };
            // Wake every 5 s to notice a hook Windows removed after a timeout.
            SetTimer(None, 0, 5000, None);
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                if msg.message == WM_TIMER {
                    let mut li = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
                    if GetLastInputInfo(&mut li).as_bool()
                        && speechyaap_core::router::hook_looks_dead(li.dwTime, LAST_HOOK_TICK.load(Ordering::Relaxed))
                    {
                        // Mouse input also advances last-input time, so this is
                        // usually a harmless reinstall: debug only, or the log
                        // fills every 5 s while the mouse moves.
                        log::debug!("keyboard hook silent while input continues; reinstalling");
                        let _ = UnhookWindowsHookEx(hhook);
                        if let Ok(h) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), hmod, 0) {
                            hhook = h;
                        }
                        LAST_HOOK_TICK.store(GetTickCount(), Ordering::Relaxed);
                    }
                    continue;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        })
        .map_err(|e| e.to_string())?;
    rx.recv().map_err(|e| e.to_string())?
}
