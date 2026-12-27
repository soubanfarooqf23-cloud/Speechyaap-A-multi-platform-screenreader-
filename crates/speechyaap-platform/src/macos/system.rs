//! macOS system services.

use super::ffi::*;
use super::input::{keycode_for, INJECT_MAGIC};
use speechyaap_core::keys::{Gesture, Mods};
use speechyaap_core::model::Rect;
use speechyaap_core::platform::{Battery, MouseButton, SyntheticInput};
use objc2::encode::{Encode, Encoding};
use objc2::rc::{autoreleasepool, Allocated, Retained};
use objc2::runtime::{AnyObject, Bool};
use objc2::{class, msg_send};
use std::ffi::{c_char, CStr, CString};
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Duration;

#[link(name = "Vision", kind = "framework")]
extern "C" {}

pub fn clipboard_text() -> Option<String> {
    let out = Command::new("pbpaste").output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn set_clipboard_text(text: &str) -> bool {
    let Ok(mut child) = Command::new("pbcopy").stdin(Stdio::piped()).spawn() else { return false };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(text.as_bytes());
    }
    child.wait().map(|s| s.success()).unwrap_or(false)
}

pub fn parse_pmset(s: &str) -> Option<Battery> {
    let on_ac = s.contains("'AC Power'");
    let line = s.lines().find(|l| l.contains("InternalBattery"))?;
    let percent = line.split_whitespace().find(|w| w.ends_with("%;")).and_then(|w| w.trim_end_matches("%;").parse().ok());
    let charging = line.contains("; charging;") || line.contains("; charged;") && on_ac;
    let minutes_left = line.split_whitespace().find(|w| w.contains(':') && w.chars().all(|c| c.is_ascii_digit() || c == ':')).and_then(|t| {
        let mut p = t.split(':');
        let h: u32 = p.next()?.parse().ok()?;
        let m: u32 = p.next()?.parse().ok()?;
        Some(h * 60 + m)
    });
    Some(Battery { percent, charging, on_ac, minutes_left })
}

pub fn battery() -> Option<Battery> {
    let out = Command::new("pmset").args(["-g", "batt"]).output().ok()?;
    parse_pmset(&String::from_utf8_lossy(&out.stdout))
}

pub fn screenshot_png(region: Rect) -> Result<Vec<u8>, String> {
    unsafe {
        if !CGPreflightScreenCaptureAccess() {
            CGRequestScreenCaptureAccess();
            // macOS shows its own prompt only once: after that, open the exact
            // settings page (once per run) so nobody has to hunt for it.
            static OPENED: std::sync::Once = std::sync::Once::new();
            OPENED.call_once(|| {
                let _ = Command::new("open").arg("x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture").spawn();
            });
            return Err("Screen Recording permission is needed for text recognition. System Settings is open at Screen Recording: turn on Speechyaap, then try again".into());
        }
    }
    let path = std::env::temp_dir().join(format!("speechyaap-shot-{}.png", std::process::id()));
    let r = format!("{},{},{},{}", region.x as i64, region.y as i64, region.w.max(1.0) as i64, region.h.max(1.0) as i64);
    let st = Command::new("screencapture").args(["-x", "-R", &r]).arg(&path).status().map_err(|e| e.to_string())?;
    if !st.success() {
        return Err("screencapture failed".into());
    }
    let data = std::fs::read(&path).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&path);
    Ok(data)
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct NSPoint {
    x: f64,
    y: f64,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct NSSize {
    w: f64,
    h: f64,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct NSRect {
    origin: NSPoint,
    size: NSSize,
}
unsafe impl Encode for NSPoint {
    const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
}
unsafe impl Encode for NSSize {
    const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
}
unsafe impl Encode for NSRect {
    const ENCODING: Encoding = Encoding::Struct("CGRect", &[NSPoint::ENCODING, NSSize::ENCODING]);
}

fn ns(s: &str) -> Retained<AnyObject> {
    let c = CString::new(s).unwrap_or_default();
    unsafe { msg_send![class!(NSString), stringWithUTF8String: c.as_ptr()] }
}

fn rs(obj: &AnyObject) -> String {
    unsafe {
        let p: *const c_char = msg_send![obj, UTF8String];
        if p.is_null() {
            String::new()
        } else {
            CStr::from_ptr(p).to_string_lossy().into_owned()
        }
    }
}

/// On-device OCR with Apple Vision. Lines are returned top-to-bottom with
/// screen coordinates relative to `origin`.
pub fn ocr(png: &[u8], origin: Rect, fast: bool) -> Result<Vec<(String, Rect)>, String> {
    let path = std::env::temp_dir().join(format!("speechyaap-ocr-{}-{}.png", std::process::id(), png.len()));
    std::fs::write(&path, png).map_err(|e| e.to_string())?;
    let res = autoreleasepool(|_| unsafe {
        let url: Retained<AnyObject> = msg_send![class!(NSURL), fileURLWithPath: &*ns(&path.to_string_lossy())];
        let dict: Retained<AnyObject> = msg_send![class!(NSDictionary), dictionary];
        let alloc: Allocated<AnyObject> = msg_send![class!(VNImageRequestHandler), alloc];
        let handler: Retained<AnyObject> = msg_send![alloc, initWithURL: &*url, options: &*dict];
        let req: Retained<AnyObject> = msg_send![class!(VNRecognizeTextRequest), new];
        // VNRequestTextRecognitionLevelAccurate = 0, Fast = 1
        let _: () = msg_send![&req, setRecognitionLevel: if fast { 1isize } else { 0isize }];
        let _: () = msg_send![&req, setUsesLanguageCorrection: Bool::new(!fast)];
        let arr: Retained<AnyObject> = msg_send![class!(NSArray), arrayWithObject: &*req];
        let mut err: *mut AnyObject = std::ptr::null_mut();
        let ok: Bool = msg_send![&handler, performRequests: &*arr, error: &mut err];
        if !ok.as_bool() {
            return Err("Vision text recognition failed".to_string());
        }
        let results: Option<Retained<AnyObject>> = msg_send![&req, results];
        let Some(results) = results else { return Ok(vec![]) };
        let n: usize = msg_send![&results, count];
        let mut lines = Vec::with_capacity(n);
        for i in 0..n {
            let obs: Retained<AnyObject> = msg_send![&results, objectAtIndex: i];
            let cands: Retained<AnyObject> = msg_send![&obs, topCandidates: 1usize];
            let first: Option<Retained<AnyObject>> = msg_send![&cands, firstObject];
            let Some(first) = first else { continue };
            let s: Retained<AnyObject> = msg_send![&first, string];
            let bb: NSRect = msg_send![&obs, boundingBox];
            // Vision boxes are normalised with a bottom-left origin.
            let rect = Rect {
                x: origin.x + bb.origin.x * origin.w,
                y: origin.y + (1.0 - bb.origin.y - bb.size.h) * origin.h,
                w: bb.size.w * origin.w,
                h: bb.size.h * origin.h,
            };
            lines.push((rs(&s), rect));
        }
        lines.sort_by_key(|line| (line.1.y as i64 / 8, line.1.x as i64));
        Ok(lines)
    });
    let _ = std::fs::remove_file(&path);
    res
}

pub fn set_screen_curtain(on: bool) -> Result<(), String> {
    unsafe {
        if on {
            // Gamma to zero: the screen goes black but apps keep rendering, so
            // screenshots/OCR still work. macOS restores gamma if Speechyaap dies.
            let r = CGSetDisplayTransferByFormula(CGMainDisplayID(), 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0);
            if r != 0 {
                return Err(format!("CGSetDisplayTransferByFormula failed: {r}"));
            }
        } else {
            CGDisplayRestoreColorSyncSettings();
        }
    }
    Ok(())
}

unsafe fn post(e: CGEventRef) {
    post_with(e, true)
}

unsafe fn post_with(e: CGEventRef, marked: bool) {
    if e.is_null() {
        return;
    }
    if marked {
        CGEventSetIntegerValueField(e, kCGEventSourceUserData, INJECT_MAGIC);
    }
    CGEventPost(kCGHIDEventTap, e);
    CFRelease(e as CFTypeRef);
}

/// Test driver: posts *unmarked* events, so Speechyaap's own keyboard hook treats
/// them exactly like physical key presses. Spec items separated by `|`:
/// `key:<gesture>` (speechyaap = the remapped CapsLock/F18), `type:<text>`, `sleep:<ms>`.
pub fn send_test_keys(spec: &str) -> Result<(), String> {
    const F18: u16 = 0x4F;
    for item in spec.split('|') {
        let (kind, arg) = item.split_once(':').ok_or_else(|| format!("bad item {item}"))?;
        unsafe {
            match kind {
                "sleep" => std::thread::sleep(Duration::from_millis(arg.parse().unwrap_or(100))),
                "type" => {
                    for c in arg.chars() {
                        let g: Gesture = if c == ' ' { "space".parse()? } else if c.is_ascii_uppercase() { format!("shift+{}", c.to_ascii_lowercase()).parse()? } else { c.to_string().parse()? };
                        let code = keycode_for(g.key).ok_or_else(|| format!("no key for {c}"))?;
                        for down in [true, false] {
                            let e = CGEventCreateKeyboardEvent(std::ptr::null(), code, down);
                            CGEventSetFlags(e, flags_for(g.mods));
                            // Synthetic events otherwise take their text from the
                            // previous modifier state (one character late).
                            let mut buf = [0u16; 2];
                            let enc = c.encode_utf16(&mut buf);
                            CGEventKeyboardSetUnicodeString(e, enc.len(), enc.as_ptr());
                            post_with(e, false);
                        }
                        std::thread::sleep(Duration::from_millis(35));
                    }
                }
                "key" => {
                    let g: Gesture = arg.parse()?;
                    let speechyaap = g.mods.has(Mods::SPEECHYAAP);
                    let code = keycode_for(g.key).ok_or_else(|| format!("no key for {arg}"))?;
                    if speechyaap {
                        post_with(CGEventCreateKeyboardEvent(std::ptr::null(), F18, true), false);
                        std::thread::sleep(Duration::from_millis(30));
                    }
                    for down in [true, false] {
                        let e = CGEventCreateKeyboardEvent(std::ptr::null(), code, down);
                        CGEventSetFlags(e, flags_for(g.mods));
                        post_with(e, false);
                        std::thread::sleep(Duration::from_millis(25));
                    }
                    if speechyaap {
                        post_with(CGEventCreateKeyboardEvent(std::ptr::null(), F18, false), false);
                    }
                }
                other => return Err(format!("unknown item {other}")),
            }
        }
        std::thread::sleep(Duration::from_millis(60));
    }
    Ok(())
}

fn flags_for(m: Mods) -> u64 {
    let mut f = 0;
    if m.has(Mods::SHIFT) {
        f |= kCGEventFlagMaskShift;
    }
    if m.has(Mods::CTRL) {
        f |= kCGEventFlagMaskControl;
    }
    if m.has(Mods::ALT) {
        f |= kCGEventFlagMaskAlternate;
    }
    if m.has(Mods::META) {
        f |= kCGEventFlagMaskCommand;
    }
    f
}

pub fn inject(input: &SyntheticInput) -> Result<(), String> {
    unsafe {
        match input {
            SyntheticInput::Click { x, y, button } => {
                let p = CGPoint { x: *x, y: *y };
                let (d, u, b) = match button {
                    MouseButton::Left => (kCGEventLeftMouseDown, kCGEventLeftMouseUp, 0),
                    MouseButton::Right => (kCGEventRightMouseDown, kCGEventRightMouseUp, 1),
                };
                post(CGEventCreateMouseEvent(std::ptr::null(), kCGEventMouseMoved, p, 0));
                std::thread::sleep(Duration::from_millis(20));
                post(CGEventCreateMouseEvent(std::ptr::null(), d, p, b));
                std::thread::sleep(Duration::from_millis(30));
                post(CGEventCreateMouseEvent(std::ptr::null(), u, p, b));
            }
            SyntheticInput::MoveMouse { x, y } => {
                post(CGEventCreateMouseEvent(std::ptr::null(), kCGEventMouseMoved, CGPoint { x: *x, y: *y }, 0));
            }
            SyntheticInput::Key(chord) => {
                let (code, flags) = parse_chord(chord)?;
                let d = CGEventCreateKeyboardEvent(std::ptr::null(), code, true);
                CGEventSetFlags(d, flags);
                post(d);
                let u = CGEventCreateKeyboardEvent(std::ptr::null(), code, false);
                CGEventSetFlags(u, flags);
                post(u);
            }
            SyntheticInput::HoldKey { key, millis } => {
                let (code, flags) = parse_chord(key)?;
                let d = CGEventCreateKeyboardEvent(std::ptr::null(), code, true);
                CGEventSetFlags(d, flags);
                post(d);
                std::thread::sleep(Duration::from_millis((*millis).min(10_000)));
                let u = CGEventCreateKeyboardEvent(std::ptr::null(), code, false);
                CGEventSetFlags(u, flags);
                post(u);
            }
            SyntheticInput::MouseButton { button, down } => {
                let e = CGEventCreate(std::ptr::null());
                let p = CGEventGetLocation(e);
                CFRelease(e as CFTypeRef);
                let (ty, b) = match (button, down) {
                    (MouseButton::Left, true) => (kCGEventLeftMouseDown, 0),
                    (MouseButton::Left, false) => (kCGEventLeftMouseUp, 0),
                    (MouseButton::Right, true) => (kCGEventRightMouseDown, 1),
                    (MouseButton::Right, false) => (kCGEventRightMouseUp, 1),
                };
                post(CGEventCreateMouseEvent(std::ptr::null(), ty, p, b));
            }
            SyntheticInput::Scroll { dx, dy } => {
                // Units: 1 = lines. Wheel 1 is vertical (positive = up).
                post(CGEventCreateScrollWheelEvent(std::ptr::null(), 1, 2, -*dy, -*dx));
            }
            SyntheticInput::Type(text) => {
                for c in text.chars() {
                    let mut buf = [0u16; 2];
                    let enc = c.encode_utf16(&mut buf);
                    for down in [true, false] {
                        let e = CGEventCreateKeyboardEvent(std::ptr::null(), 0, down);
                        CGEventKeyboardSetUnicodeString(e, enc.len(), enc.as_ptr());
                        post(e);
                    }
                    std::thread::sleep(Duration::from_millis(4));
                }
            }
        }
    }
    Ok(())
}

fn parse_chord(chord: &str) -> Result<(u16, u64), String> {
    let g: Gesture = chord.parse()?;
    let code = keycode_for(g.key).ok_or_else(|| format!("no key code for {chord}"))?;
    Ok((code, flags_for(g.mods)))
}

pub fn prompt_text(title: &str, message: &str) -> Option<String> {
    let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let script = format!(
        "text returned of (display dialog \"{}\" default answer \"\" with title \"{}\" buttons {{\"Cancel\", \"OK\"}} default button \"OK\")",
        esc(message),
        esc(title)
    );
    let out = Command::new("osascript").args(["-e", &script]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// Native list chooser. Items are numbered so duplicates map back uniquely.
pub fn choose_from_list(title: &str, items: &[String]) -> Option<usize> {
    if items.is_empty() {
        return None;
    }
    let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let list: Vec<String> = items.iter().enumerate().map(|(i, t)| format!("\"{}. {}\"", i + 1, esc(t))).collect();
    let script = format!(
        "set r to choose from list {{{}}} with title \"Speechyaap\" with prompt \"{}\" default items {{\"1. {}\"}}\nif r is false then return \"\"\nreturn item 1 of r",
        list.join(", "),
        esc(title),
        esc(&items[0])
    );
    let out = Command::new("osascript").args(["-e", &script]).output().ok()?;
    let s = String::from_utf8_lossy(&out.stdout);
    s.trim().split('.').next()?.parse::<usize>().ok().map(|n| n - 1).filter(|i| *i < items.len())
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> super::ffi::CFArrayRef;
}

/// PID of the app owning the frontmost normal window (window list order is
/// front to back). Always current, needs no run loop and no AX IPC.
pub fn front_window_pid() -> Option<i32> {
    use super::ffi::*;
    const ON_SCREEN_ONLY: u32 = 1;
    const EXCLUDE_DESKTOP: u32 = 1 << 4;
    let me = std::process::id() as i64;
    unsafe {
        let arr = CF::owned(CGWindowListCopyWindowInfo(ON_SCREEN_ONLY | EXCLUDE_DESKTOP, 0) as CFTypeRef)?;
        let (k_layer, k_pid, k_alpha) = (cfstr("kCGWindowLayer"), cfstr("kCGWindowOwnerPID"), cfstr("kCGWindowAlpha"));
        for d in arr.array() {
            let get = |k: &CF| CF::retained(CFDictionaryGetValue(d.0 as CFDictionaryRef, k.0));
            let layer = get(&k_layer).and_then(|v| v.as_i64()).unwrap_or(-1);
            let alpha = get(&k_alpha).and_then(|v| v.as_f64()).unwrap_or(1.0);
            let pid = get(&k_pid).and_then(|v| v.as_i64()).unwrap_or(0);
            if layer == 0 && alpha > 0.0 && pid > 0 && pid != me {
                return Some(pid as i32);
            }
        }
        None
    }
}

/// Whether `pid` owns an on-screen normal (layer 0) window.
pub fn has_onscreen_window(pid: i32) -> bool {
    use super::ffi::*;
    const ON_SCREEN_ONLY: u32 = 1;
    const EXCLUDE_DESKTOP: u32 = 1 << 4;
    unsafe {
        let Some(arr) = CF::owned(CGWindowListCopyWindowInfo(ON_SCREEN_ONLY | EXCLUDE_DESKTOP, 0) as CFTypeRef) else { return false };
        let (k_layer, k_pid, k_alpha) = (cfstr("kCGWindowLayer"), cfstr("kCGWindowOwnerPID"), cfstr("kCGWindowAlpha"));
        for d in arr.array() {
            let get = |k: &CF| CF::retained(CFDictionaryGetValue(d.0 as CFDictionaryRef, k.0));
            let layer = get(&k_layer).and_then(|v| v.as_i64()).unwrap_or(-1);
            let alpha = get(&k_alpha).and_then(|v| v.as_f64()).unwrap_or(1.0);
            if layer == 0 && alpha > 0.0 && get(&k_pid).and_then(|v| v.as_i64()) == Some(pid as i64) {
                return true;
            }
        }
        false
    }
}

/// PID of the frontmost app from NSWorkspace. AppKit needs no accessibility
/// IPC, so this works even when the system-wide AX element doesn't answer.
pub fn frontmost_pid() -> Option<i32> {
    autoreleasepool(|_| unsafe {
        let ws: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        if ws.is_null() {
            return None;
        }
        let app: *mut AnyObject = msg_send![ws, frontmostApplication];
        if app.is_null() {
            return None;
        }
        let pid: i32 = msg_send![app, processIdentifier];
        (pid > 0).then_some(pid)
    })
}

#[link(name = "AppKit", kind = "framework")]
extern "C" {}

/// Turn on System Settings → Keyboard → "Keyboard navigation"
/// (`AppleKeyboardUIMode` = 2), so Tab and Shift+Tab move through every
/// control in dialogs and windows, the way Windows and NVDA users expect.
/// Without it macOS stops Tab only on text fields and lists, and buttons,
/// check boxes and pop-up menus can never get focus from the keyboard.
pub fn enable_keyboard_navigation() {
    let current = std::process::Command::new("/usr/bin/defaults")
        .args(["read", "-g", "AppleKeyboardUIMode"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(0);
    if current & 2 != 0 {
        return;
    }
    let ok = std::process::Command::new("/usr/bin/defaults")
        .args(["write", "-g", "AppleKeyboardUIMode", "-int", &(current | 2).to_string()])
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        log::warn!("could not turn on macOS keyboard navigation");
        return;
    }
    // Running apps re-read the setting when System Settings posts this.
    unsafe {
        let name = cfstr("com.apple.KeyboardUIModeDidChange");
        CFNotificationCenterPostNotification(CFNotificationCenterGetDistributedCenter(), name.0, std::ptr::null(), std::ptr::null(), 1);
    }
    log::info!("turned on macOS keyboard navigation (Tab reaches every control)");
}

/// Whether Zoom's keyboard shortcuts (command+option+8, =, -) are on. macOS
/// ships them off, and the setting is protected: only the user can turn it
/// on in System Settings. Without them the keys would reach the front app
/// (Safari's "Make Text Bigger"), so Speechyaap must not send them.
pub fn zoom_shortcuts_enabled() -> bool {
    std::process::Command::new("/usr/bin/defaults")
        .args(["read", "com.apple.universalaccess", "closeViewHotkeysEnabled"])
        .output()
        .ok()
        .is_some_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "1")
}

/// Inverted colours through the display transfer table (no permission
/// needed, restored on exit with the curtain reset).
pub fn set_inverted(on: bool) -> Result<(), String> {
    let (lo, hi) = if on { (1.0, 0.0) } else { (0.0, 1.0) };
    let r = unsafe { CGSetDisplayTransferByFormula(CGMainDisplayID(), lo, hi, 1.0, lo, hi, 1.0, lo, hi, 1.0) };
    if r == 0 {
        Ok(())
    } else {
        Err("could not invert the display".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pmset() {
        let s = "Now drawing from 'Battery Power'\n -InternalBattery-0 (id=1234)\t85%; discharging; 4:12 remaining present: true\n";
        let b = parse_pmset(s).unwrap();
        assert_eq!(b.percent, Some(85));
        assert!(!b.charging);
        assert_eq!(b.minutes_left, Some(252));
        let s = "Now drawing from 'AC Power'\n -InternalBattery-0 (id=1)\t100%; charged; 0:00 remaining present: true\n";
        let b = parse_pmset(s).unwrap();
        assert!(b.on_ac && b.charging);
        assert!(parse_pmset("Now drawing from 'AC Power'\n").is_none());
    }
}

/// Whether VoiceOver is switched on. Its process alone says nothing: on
/// macOS 27 the system voices (Eloquence among them) start a VoiceOver
/// process to speak, with VoiceOver itself off.
pub fn voiceover_enabled() -> bool {
    autoreleasepool(|_| unsafe {
        let ws: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        if ws.is_null() {
            return false;
        }
        let on: bool = msg_send![ws, isVoiceOverEnabled];
        on
    })
}
