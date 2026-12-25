//! Windows system services: clipboard, power, GDI capture, WinRT OCR,
//! Magnification-API screen curtain, SendInput.

use super::input::{vk_for, INJECT_MAGIC};
use crate::png_util;
use speechyaap_core::keys::{Gesture, Mods};
use speechyaap_core::model::Rect;
use speechyaap_core::platform::{Battery, MouseButton, SyntheticInput};
use std::time::Duration;
use windows::core::{HSTRING, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HGLOBAL, HWND};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Magnification::{MagInitialize, MagSetFullscreenColorEffect, MagSetFullscreenTransform, MAGCOLOREFFECT};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, GetWindowRect, SM_CXSCREEN, SM_CYSCREEN};

const CF_UNICODETEXT: u32 = 13;

pub fn clipboard_text() -> Option<String> {
    unsafe {
        OpenClipboard(None).ok()?;
        let res = (|| {
            let h = GetClipboardData(CF_UNICODETEXT).ok()?;
            let g = HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u16;
            if p.is_null() {
                return None;
            }
            let mut n = 0;
            while *p.add(n) != 0 {
                n += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
            let _ = GlobalUnlock(g);
            Some(s)
        })();
        let _ = CloseClipboard();
        res
    }
}

pub fn set_clipboard_text(text: &str) -> bool {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        if OpenClipboard(None).is_err() {
            return false;
        }
        let ok = (|| {
            EmptyClipboard().ok()?;
            let g = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2).ok()?;
            let p = GlobalLock(g) as *mut u16;
            if p.is_null() {
                return None;
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
            let _ = GlobalUnlock(g);
            SetClipboardData(CF_UNICODETEXT, Some(HANDLE(g.0))).ok()?;
            Some(())
        })()
        .is_some();
        let _ = CloseClipboard();
        ok
    }
}

pub fn battery() -> Option<Battery> {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s).ok()? };
    if s.BatteryFlag == 128 {
        return None; // no system battery
    }
    Some(Battery {
        percent: (s.BatteryLifePercent <= 100).then_some(s.BatteryLifePercent),
        charging: s.BatteryFlag & 8 != 0,
        on_ac: s.ACLineStatus == 1,
        minutes_left: (s.BatteryLifeTime != u32::MAX).then_some(s.BatteryLifeTime / 60),
    })
}

pub fn process_name(pid: u32) -> String {
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(h);
        if !ok {
            return String::new();
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        path.rsplit('\\').next().unwrap_or("").trim_end_matches(".exe").to_string()
    }
}

pub fn window_rect(hwnd: HWND) -> Option<Rect> {
    let mut r = Default::default();
    unsafe { GetWindowRect(hwnd, &mut r).ok()? };
    Some(Rect { x: r.left as f64, y: r.top as f64, w: (r.right - r.left) as f64, h: (r.bottom - r.top) as f64 })
}

/// GDI screen capture of a rectangle → PNG.
pub fn screenshot_png(r: Rect) -> Result<Vec<u8>, String> {
    let (w, h) = (r.w.max(1.0) as i32, r.h.max(1.0) as i32);
    unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(mem, bmp.into());
        let res = BitBlt(mem, 0, 0, w, h, Some(screen), r.x as i32, r.y as i32, SRCCOPY);
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = w;
        bi.bmiHeader.biHeight = -h; // top-down
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        let mut px = vec![0u8; (w * h * 4) as usize];
        let lines = GetDIBits(mem, bmp, 0, h as u32, Some(px.as_mut_ptr() as *mut _), &mut bi, DIB_RGB_COLORS);
        SelectObject(mem, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        res.map_err(|e| e.to_string())?;
        if lines == 0 {
            return Err("GetDIBits failed".into());
        }
        for p in px.chunks_mut(4) {
            p.swap(0, 2); // BGRA → RGBA
            p[3] = 255;
        }
        png_util::encode(&png_util::Image { width: w as u32, height: h as u32, data: px })
    }
}

/// Windows.Media.Ocr (on-device, ships with Windows 10+).
pub fn ocr(png: &[u8], origin: Rect) -> Result<Vec<(String, Rect)>, String> {
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Security::Cryptography::CryptographicBuffer;
    let img = png_util::decode(png)?;
    let mut bgra = img.data.clone();
    for p in bgra.chunks_mut(4) {
        p.swap(0, 2);
    }
    let e = |e: windows::core::Error| e.to_string();
    let buffer = CryptographicBuffer::CreateFromByteArray(&bgra).map_err(e)?;
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(&buffer, BitmapPixelFormat::Bgra8, img.width as i32, img.height as i32).map_err(e)?;
    let engine = OcrEngine::TryCreateFromUserProfileLanguages().map_err(e)?;
    let result = engine.RecognizeAsync(&bitmap).map_err(e)?.join().map_err(e)?;
    let sx = origin.w / img.width as f64;
    let sy = origin.h / img.height as f64;
    let mut out = vec![];
    for line in result.Lines().map_err(e)? {
        let text = line.Text().map_err(e)?.to_string();
        let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, 0f64, 0f64);
        for w in line.Words().map_err(e)? {
            let r = w.BoundingRect().map_err(e)?;
            x0 = x0.min(r.X as f64);
            y0 = y0.min(r.Y as f64);
            x1 = x1.max((r.X + r.Width) as f64);
            y1 = y1.max((r.Y + r.Height) as f64);
        }
        out.push((text, Rect { x: origin.x + x0 * sx, y: origin.y + y0 * sy, w: (x1 - x0) * sx, h: (y1 - y0) * sy }));
    }
    Ok(out)
}

pub fn screen_size() -> (f64, f64) {
    unsafe { (GetSystemMetrics(SM_CXSCREEN) as f64, GetSystemMetrics(SM_CYSCREEN) as f64) }
}

/// Full-screen magnifier via the Magnification API (as NVDA's magnifier).
pub fn magnify(level: f64, center: (f64, f64), filter: speechyaap_core::platform::ColorFilter) -> Result<(), String> {
    use speechyaap_core::platform::ColorFilter;
    unsafe {
        if !MagInitialize().as_bool() {
            return Err("Magnification API unavailable".into());
        }
        let (sw, sh) = screen_size();
        let level = level.clamp(1.0, 20.0);
        let (vw, vh) = (sw / level, sh / level);
        let x = (center.0 - vw / 2.0).clamp(0.0, (sw - vw).max(0.0));
        let y = (center.1 - vh / 2.0).clamp(0.0, (sh - vh).max(0.0));
        if !MagSetFullscreenTransform(level as f32, x as i32, y as i32).as_bool() {
            return Err("could not magnify the screen".into());
        }
        let mut m = MAGCOLOREFFECT::default();
        match filter {
            ColorFilter::Normal => {
                for i in 0..5 {
                    m.transform[i * 5 + i] = 1.0;
                }
            }
            ColorFilter::Grayscale => {
                for r in 0..3 {
                    m.transform[r * 5] = 0.3;
                    m.transform[r * 5 + 1] = 0.59;
                    m.transform[r * 5 + 2] = 0.11;
                }
                m.transform[18] = 1.0;
                m.transform[24] = 1.0;
            }
            ColorFilter::Inverted => {
                for i in 0..3 {
                    m.transform[i * 5 + i] = -1.0;
                    m.transform[20 + i] = 1.0;
                }
                m.transform[18] = 1.0;
                m.transform[24] = 1.0;
            }
        }
        let _ = MagSetFullscreenColorEffect(&m);
    }
    Ok(())
}

/// Screen curtain via the Magnification API colour effect (as NVDA does).
pub fn set_screen_curtain(on: bool) -> Result<(), String> {
    unsafe {
        if !MagInitialize().as_bool() {
            return Err("Magnification API unavailable".into());
        }
        let mut m = MAGCOLOREFFECT::default();
        if !on {
            for i in 0..5 {
                m.transform[i * 5 + i] = 1.0;
            }
        } else {
            m.transform[24] = 1.0;
        }
        if MagSetFullscreenColorEffect(&m).as_bool() {
            Ok(())
        } else {
            Err("could not apply screen curtain".into())
        }
    }
}

fn key_input(vk: u16, ext: bool, up: bool) -> INPUT {
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    if ext {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: INJECT_MAGIC } } }
}

fn chord_inputs(chord: &str, down: bool, up: bool) -> Result<Vec<INPUT>, String> {
    let g: Gesture = chord.parse()?;
    let (vk, ext) = vk_for(g.key).ok_or_else(|| format!("no virtual key for {chord}"))?;
    let mods: Vec<u16> = [(Mods::CTRL, VK_CONTROL), (Mods::ALT, VK_MENU), (Mods::SHIFT, VK_SHIFT), (Mods::META, VK_LWIN)]
        .iter()
        .filter(|(m, _)| g.mods.has(*m))
        .map(|(_, v)| v.0)
        .collect();
    let mut v = vec![];
    if down {
        v.extend(mods.iter().map(|m| key_input(*m, false, false)));
        v.push(key_input(vk, ext, false));
    }
    if up {
        v.push(key_input(vk, ext, true));
        v.extend(mods.iter().rev().map(|m| key_input(*m, false, true)));
    }
    Ok(v)
}

fn send(inputs: &[INPUT]) {
    unsafe {
        SendInput(inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

/// A mouse event at the current pointer position (no movement).
fn wheel(flags: MOUSE_EVENT_FLAGS, data: u32) -> INPUT {
    INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: data, dwFlags: flags, time: 0, dwExtraInfo: 0 } } }
}

fn mouse(x: f64, y: f64, flags: MOUSE_EVENT_FLAGS) -> INPUT {
    let (sw, sh) = unsafe { (GetSystemMetrics(SM_CXSCREEN).max(1) as f64, GetSystemMetrics(SM_CYSCREEN).max(1) as f64) };
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: (x * 65535.0 / sw) as i32,
                dy: (y * 65535.0 / sh) as i32,
                mouseData: 0,
                dwFlags: flags | MOUSEEVENTF_ABSOLUTE,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

pub fn inject(input: &SyntheticInput) -> Result<(), String> {
    match input {
        SyntheticInput::Click { x, y, button } => {
            let (d, u) = match button {
                MouseButton::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
                MouseButton::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
            };
            send(&[mouse(*x, *y, MOUSEEVENTF_MOVE), mouse(*x, *y, d), mouse(*x, *y, u)]);
        }
        SyntheticInput::MoveMouse { x, y } => send(&[mouse(*x, *y, MOUSEEVENTF_MOVE)]),
        SyntheticInput::Key(chord) => send(&chord_inputs(chord, true, true)?),
        SyntheticInput::HoldKey { key, millis } => {
            send(&chord_inputs(key, true, false)?);
            std::thread::sleep(Duration::from_millis((*millis).min(10_000)));
            send(&chord_inputs(key, false, true)?);
        }
        SyntheticInput::MouseButton { button, down } => {
            let f = match (button, down) {
                (MouseButton::Left, true) => MOUSEEVENTF_LEFTDOWN,
                (MouseButton::Left, false) => MOUSEEVENTF_LEFTUP,
                (MouseButton::Right, true) => MOUSEEVENTF_RIGHTDOWN,
                (MouseButton::Right, false) => MOUSEEVENTF_RIGHTUP,
            };
            send(&[wheel(f, 0)]);
        }
        SyntheticInput::Scroll { dx, dy } => {
            let mut v = vec![];
            if *dy != 0 {
                // WHEEL_DELTA (120) per line; positive mouseData scrolls up.
                v.push(wheel(MOUSEEVENTF_WHEEL, (-*dy * 120) as u32));
            }
            if *dx != 0 {
                v.push(wheel(MOUSEEVENTF_HWHEEL, (*dx * 120) as u32));
            }
            send(&v);
        }
        SyntheticInput::Type(text) => {
            let mut v = vec![];
            for u in text.encode_utf16() {
                for up in [false, true] {
                    let mut flags = KEYEVENTF_UNICODE;
                    if up {
                        flags |= KEYEVENTF_KEYUP;
                    }
                    v.push(INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(0), wScan: u, dwFlags: flags, time: 0, dwExtraInfo: INJECT_MAGIC } } });
                }
            }
            send(&v);
        }
    }
    Ok(())
}

fn powershell(script: &str) -> Option<String> {
    let out = std::process::Command::new("powershell").args(["-NoProfile", "-NonInteractive", "-Command", script]).output().ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!s.is_empty()).then_some(s)
}

pub fn prompt_text(title: &str, message: &str) -> Option<String> {
    let q = |s: &str| s.replace('\'', "''");
    powershell(&format!(
        "Add-Type -AssemblyName Microsoft.VisualBasic; [Microsoft.VisualBasic.Interaction]::InputBox('{}', '{}')",
        q(message),
        q(title)
    ))
}

pub fn choose_from_list(title: &str, items: &[String]) -> Option<usize> {
    // A numbered input box is reliably accessible with every screen reader.
    let listing: Vec<String> = items.iter().take(60).enumerate().map(|(i, t)| format!("{}. {t}", i + 1)).collect();
    let answer = prompt_text(title, &format!("Type a number:\n{}", listing.join("\n")))?;
    answer.trim().parse::<usize>().ok().filter(|n| *n >= 1 && *n <= items.len()).map(|n| n - 1)
}

pub fn hstring(s: &str) -> HSTRING {
    HSTRING::from(s)
}

/// Folder of the foreground File Explorer window, via the Shell COM object.
pub fn explorer_folder() -> Option<std::path::PathBuf> {
    let hwnd = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() }.0 as isize;
    let script = format!(
        "$w = (New-Object -ComObject Shell.Application).Windows() | Where-Object {{ $_.HWND -eq {hwnd} }} | Select-Object -First 1; if ($w) {{ $w.Document.Folder.Self.Path }}"
    );
    powershell(&script).map(std::path::PathBuf::from).filter(|p| p.is_dir())
}

/// Windows' "a screen reader is running" flag (SPI_SETSCREENREADER), as
/// NVDA sets it. Chrome, Edge, Firefox, Electron apps (Slack, Discord, VS
/// Code, Teams), WhatsApp and Office check it to build their full
/// accessibility trees; without it pages and apps expose little or nothing.
/// Returns the previous value so it can be restored on exit.
pub fn set_screen_reader_flag(on: bool) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SPI_GETSCREENREADER, SPI_SETSCREENREADER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS};
    unsafe {
        let mut prev = windows::core::BOOL(0);
        let _ = SystemParametersInfoW(SPI_GETSCREENREADER, 0, Some(&mut prev as *mut _ as *mut core::ffi::c_void), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        let _ = SystemParametersInfoW(SPI_SETSCREENREADER, on as u32, None, SPIF_SENDCHANGE | SPIF_UPDATEINIFILE);
        prev.as_bool()
    }
}

/// Test driver (as on macOS): sends *unmarked* key events, so Speechyaap's own
/// keyboard hook treats them exactly like physical key presses. Items
/// separated by `|`: `key:<gesture>` (speechyaap = Caps Lock), `type:<text>`,
/// `sleep:<ms>`.
pub fn send_test_keys(spec: &str) -> Result<(), String> {
    fn key(vk: u16, ext: bool, up: bool) -> INPUT {
        let mut flags = KEYBD_EVENT_FLAGS(0);
        if up {
            flags |= KEYEVENTF_KEYUP;
        }
        if ext {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 } } }
    }
    fn unicode(c: u16, up: bool) -> INPUT {
        let mut flags = KEYEVENTF_UNICODE;
        if up {
            flags |= KEYEVENTF_KEYUP;
        }
        INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(0), wScan: c, dwFlags: flags, time: 0, dwExtraInfo: 0 } } }
    }
    let send = |v: &[INPUT]| unsafe {
        SendInput(v, std::mem::size_of::<INPUT>() as i32);
    };
    for item in spec.split('|') {
        let (kind, arg) = item.split_once(':').ok_or_else(|| format!("bad item {item}"))?;
        match kind {
            "sleep" => std::thread::sleep(Duration::from_millis(arg.parse().unwrap_or(100))),
            "type" => {
                for c in arg.encode_utf16() {
                    send(&[unicode(c, false)]);
                    send(&[unicode(c, true)]);
                    std::thread::sleep(Duration::from_millis(35));
                }
            }
            "key" => {
                let g: Gesture = arg.parse()?;
                let (vk, ext) = vk_for(g.key).ok_or_else(|| format!("no virtual key for {arg}"))?;
                let mut mods: Vec<u16> = [(Mods::CTRL, VK_CONTROL), (Mods::ALT, VK_MENU), (Mods::SHIFT, VK_SHIFT), (Mods::META, VK_LWIN)]
                    .iter()
                    .filter(|(m, _)| g.mods.has(*m))
                    .map(|(_, v)| v.0)
                    .collect();
                if g.mods.has(Mods::SPEECHYAAP) {
                    mods.insert(0, VK_CAPITAL.0);
                }
                for m in &mods {
                    send(&[key(*m, false, false)]);
                    std::thread::sleep(Duration::from_millis(25));
                }
                send(&[key(vk, ext, false)]);
                std::thread::sleep(Duration::from_millis(25));
                send(&[key(vk, ext, true)]);
                for m in mods.iter().rev() {
                    std::thread::sleep(Duration::from_millis(25));
                    send(&[key(*m, false, true)]);
                }
            }
            other => return Err(format!("unknown item {other}")),
        }
        std::thread::sleep(Duration::from_millis(60));
    }
    Ok(())
}
