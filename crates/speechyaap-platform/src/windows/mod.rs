//! Windows backend: UI Automation, low-level keyboard hook, WinRT OCR.

pub mod audio;
pub mod input;
pub mod system;
pub mod uia;

use speechyaap_core::LockExt;
use speechyaap_core::events::{AppEvent, EventSink};
use speechyaap_core::model::{Node, Rect};
use speechyaap_core::platform::{Battery, Platform, SyntheticInput};
use speechyaap_core::router::InputRouter;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use uia::{ensure_com, uia, UiaNode};
use windows::Win32::Foundation::{HANDLE, POINT};
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, GetUserObjectInformationW, OpenInputDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS, UOI_NAME,
};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetForegroundWindow, GetWindowThreadProcessId};

/// Name of the current input desktop; `None` when it cannot be opened
/// (a secure desktop such as UAC or the lock screen).
fn input_desktop_name() -> Option<String> {
    unsafe {
        let h = OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS).ok()?;
        let mut buf = [0u16; 128];
        let mut needed = 0u32;
        let r = GetUserObjectInformationW(
            HANDLE(h.0),
            UOI_NAME,
            Some(buf.as_mut_ptr() as *mut _),
            std::mem::size_of_val(&buf) as u32,
            Some(&mut needed),
        );
        let _ = CloseDesktop(h);
        r.ok()?;
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]))
    }
}

pub struct WinPlatform {
    /// The screen reader flag before Speechyaap set it (restored on exit).
    screen_reader_was: Mutex<Option<bool>>,
    last_focus: Arc<Mutex<Option<Node>>>,
    follow_mouse: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
}

impl WinPlatform {
    pub fn new() -> Self {
        WinPlatform { screen_reader_was: Default::default(), last_focus: Default::default(), follow_mouse: Default::default(), stop: Default::default() }
    }
}

impl Default for WinPlatform {
    fn default() -> Self {
        Self::new()
    }
}

impl Platform for WinPlatform {
    fn name(&self) -> &'static str {
        "windows"
    }

    fn check_permissions(&self, _prompt: bool) -> Result<(), String> {
        // UIA needs no grant. (UIAccess for elevated windows requires a signed
        // build installed under Program Files, as with NVDA.)
        uia().map(|_| ()).ok_or_else(|| "UI Automation is not available".into())
    }

    fn start_events(&self, sink: EventSink) -> Result<(), String> {
        *self.screen_reader_was.lock_ok() = Some(system::set_screen_reader_flag(true));
        uia::register(sink.clone(), self.last_focus.clone())?;
        let stop = self.stop.clone();
        let follow = self.follow_mouse.clone();
        std::thread::Builder::new()
            .name("foreground".into())
            .spawn(move || {
                ensure_com();
                let mut last_hwnd = 0isize;
                let mut last_mouse_key = 0u64;
                let mut desktop_default = true;
                let mut ticks = 0u32;
                while !stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(60));
                    ticks = ticks.wrapping_add(1);
                    if ticks.is_multiple_of(5) {
                        let now_default = speechyaap_core::router::desktop_is_default(input_desktop_name().as_deref());
                        if speechyaap_core::router::should_reset_after_desktop(desktop_default, now_default) {
                            log::info!("returned from secure desktop; resetting held keys");
                            input::reset_held_keys();
                        }
                        desktop_default = now_default;
                    }
                    let hwnd = unsafe { GetForegroundWindow() };
                    if hwnd.0 as isize != last_hwnd {
                        last_hwnd = hwnd.0 as isize;
                        if let Some(u) = uia() {
                            if let Ok(el) = unsafe { u.auto.ElementFromHandle(hwnd) } {
                                let mut pid = 0u32;
                                unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
                                let app = system::process_name(pid);
                                let _ = sink.send(AppEvent::Foreground { window: Some(UiaNode::node(el)), app });
                            }
                        }
                    }
                    if follow.load(Ordering::Relaxed) {
                        let mut p = POINT::default();
                        if unsafe { GetCursorPos(&mut p) }.is_ok() {
                            if let Some(el) = uia().and_then(|u| unsafe { u.auto.ElementFromPoint(p).ok() }) {
                                let n = UiaNode::node(el);
                                if n.key() != last_mouse_key {
                                    last_mouse_key = n.key();
                                    let _ = sink.send(AppEvent::MouseOver(n));
                                }
                            }
                        }
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn start_input(&self, router: Arc<InputRouter>) -> Result<(), String> {
        input::spawn(router)
    }

    fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(was) = self.screen_reader_was.lock_ok().take() {
            system::set_screen_reader_flag(was);
        }
        let _ = system::set_screen_curtain(false);
    }

    fn focused(&self) -> Option<Node> {
        ensure_com();
        let u = uia()?;
        unsafe { u.auto.GetFocusedElement().ok().map(UiaNode::node) }.or_else(|| self.last_focus.lock_ok().clone())
    }

    fn foreground_window(&self) -> Option<Node> {
        ensure_com();
        let u = uia()?;
        unsafe { u.auto.ElementFromHandle(GetForegroundWindow()).ok().map(UiaNode::node) }
    }

    fn foreground_app(&self) -> String {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
        system::process_name(pid)
    }

    fn element_at(&self, x: f64, y: f64) -> Option<Node> {
        ensure_com();
        let u = uia()?;
        unsafe { u.auto.ElementFromPoint(POINT { x: x as i32, y: y as i32 }).ok().map(UiaNode::node) }
    }

    fn mouse_position(&self) -> Option<(f64, f64)> {
        let mut p = POINT::default();
        unsafe { GetCursorPos(&mut p).ok()? };
        Some((p.x as f64, p.y as f64))
    }

    fn clipboard_text(&self) -> Option<String> {
        system::clipboard_text()
    }
    fn set_clipboard_text(&self, text: &str) -> bool {
        system::set_clipboard_text(text)
    }
    fn battery(&self) -> Option<Battery> {
        system::battery()
    }
    fn inject(&self, input: &SyntheticInput) -> Result<(), String> {
        system::inject(input)
    }
    fn screenshot_png(&self, region: Option<Rect>) -> Result<(Vec<u8>, Rect), String> {
        let r = match region {
            Some(r) => r,
            None => system::window_rect(unsafe { GetForegroundWindow() }).ok_or("no foreground window")?,
        };
        Ok((system::screenshot_png(r)?, r))
    }
    fn ocr(&self, png: &[u8], origin: Rect) -> Result<Vec<(String, Rect)>, String> {
        system::ocr(png, origin)
    }
    fn set_screen_curtain(&self, on: bool) -> Result<(), String> {
        system::set_screen_curtain(on)
    }
    fn toggle_caps_lock(&self) {
        input::toggle_caps_lock()
    }
    fn beep(&self, _hz: u32, _ms: u32) {
        crate::sounds::play(speechyaap_core::platform::Earcon::Tick)
    }
    fn play(&self, sound: speechyaap_core::platform::Earcon) {
        crate::sounds::play(sound)
    }
    fn current_folder(&self) -> Option<std::path::PathBuf> {
        system::explorer_folder()
    }

    fn prompt_text(&self, title: &str, message: &str) -> Option<String> {
        system::prompt_text(title, message)
    }
    fn choose_from_list(&self, title: &str, items: &[String]) -> Option<usize> {
        system::choose_from_list(title, items)
    }
    fn set_follow_mouse(&self, on: bool) {
        self.follow_mouse.store(on, Ordering::SeqCst);
    }
    fn other_screen_reader(&self) -> Option<(String, String)> {
        let out = std::process::Command::new("tasklist").args(["/FO", "CSV", "/NH"]).output().ok()?;
        let list = String::from_utf8_lossy(&out.stdout).to_lowercase();
        [("\"narrator.exe\"", "Narrator", "press Windows Control Enter"), ("\"nvda.exe\"", "NVDA", "press Insert Q"), ("\"jfw.exe\"", "JAWS", "press Insert F4")]
            .iter()
            .find(|(exe, _, _)| list.contains(exe))
            .map(|(_, n, k)| (n.to_string(), k.to_string()))
    }

    fn screen_size(&self) -> Option<(f64, f64)> {
        Some(system::screen_size())
    }
    fn magnify(&self, level: f64, center: (f64, f64), filter: speechyaap_core::platform::ColorFilter) -> Result<(), String> {
        system::magnify(level, center, filter)
    }
    fn other_apps_audio(&self, volume: f32, left: f32, right: f32) -> Result<(), String> {
        audio::set_other_apps(volume, left, right)
    }
}
