//! macOS backend: AX API, CGEventTap, Vision OCR.

pub mod ax;
pub mod events;
pub mod ffi;
pub mod input;
pub mod system;

use speechyaap_core::LockExt;
use ax::{application, system_wide, MacNode};
use ffi::*;
use speechyaap_core::events::EventSink;
use speechyaap_core::model::{Accessible, Node, Rect};
use speechyaap_core::platform::{Battery, Platform, SyntheticInput};
use speechyaap_core::router::InputRouter;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub struct MacPlatform {
    pub follow_mouse: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    remap_capslock: bool,
    remapped: AtomicBool,
    /// Zoom level and filter last applied through macOS Zoom.
    zoom: std::sync::Mutex<(f64, speechyaap_core::platform::ColorFilter)>,
}

impl MacPlatform {
    pub fn new(remap_capslock: bool) -> Self {
        MacPlatform {
            follow_mouse: Arc::new(AtomicBool::new(false)),
            stop: Arc::new(AtomicBool::new(false)),
            remap_capslock,
            remapped: AtomicBool::new(false),
            zoom: std::sync::Mutex::new((1.0, Default::default())),
        }
    }
}

impl Platform for MacPlatform {
    fn name(&self) -> &'static str {
        "macos"
    }

    fn check_permissions(&self, prompt: bool) -> Result<(), String> {
        let trusted = unsafe {
            match prompt.then(|| CF::retained(kAXTrustedCheckOptionPrompt)).flatten() {
                Some(key) => {
                    let opts = cfdict(&[(&key, kCFBooleanTrue)]);
                    AXIsProcessTrustedWithOptions(opts.0) != 0
                }
                None => AXIsProcessTrusted() != 0,
            }
        };
        if trusted {
            Ok(())
        } else {
            Err("Speechyaap needs Accessibility permission. In System Settings, open Privacy and Security, then Device Control and Data Access (Accessibility on earlier macOS versions). Enable Speechyaap. Then restart Speechyaap.".into())
        }
    }

    fn start_events(&self, sink: EventSink) -> Result<(), String> {
        events::spawn(sink, self.follow_mouse.clone(), self.stop.clone()).map_err(|e| e.to_string())
    }

    fn start_input(&self, router: Arc<InputRouter>) -> Result<(), String> {
        let remap = self.remap_capslock && router.config.speechyaap_keys.contains(&speechyaap_core::keys::Key::CapsLock);
        input::spawn(router, Box::new(input::toggle_caps_lock))?;
        if remap {
            match input::remap_capslock() {
                Ok(()) => self.remapped.store(true, Ordering::SeqCst),
                Err(e) => log::warn!("CapsLock remap failed ({e}); use Control+Option as the Speechyaap key"),
            }
        }
        Ok(())
    }

    fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        if self.remapped.swap(false, Ordering::SeqCst) {
            input::restore_capslock();
        }
        let _ = system::set_screen_curtain(false);
    }

    fn focused(&self) -> Option<Node> {
        system_wide()
            .get_element("AXFocusedUIElement")
            .or_else(|| application(events::focused_app_pid()?).get_element("AXFocusedUIElement"))
            .map(|n| Arc::new(n) as Node)
    }

    fn shell_items(&self, part: &str) -> Vec<Node> {
        let pid_of = |name: &str| {
            std::process::Command::new("pgrep").args(["-x", name]).output().ok()
                .and_then(|o| String::from_utf8_lossy(&o.stdout).lines().next().and_then(|l| l.trim().parse::<i32>().ok()))
        };
        let kids = |n: Option<ax::MacNode>| -> Vec<Node> {
            n.map(|n| speechyaap_core::model::Accessible::children(&n)).unwrap_or_default()
        };
        match part {
            "dock" => {
                let Some(pid) = pid_of("Dock") else { return vec![] };
                // Dock → AXList → items (apps, separators, folders, trash).
                kids(Some(application(pid))).into_iter().flat_map(|l| l.children()).filter(|n| !n.info().name.is_empty()).collect()
            }
            "notify" => pid_of("NotificationCenter").map(|pid| {
                let app = application(pid);
                let mut v: Vec<Node> = app.get("AXWindows").map(|w| w.array().into_iter().filter(|c| c.is_element()).map(MacNode::node).collect()).unwrap_or_default();
                v.extend(kids(Some(app)));
                v
            }).unwrap_or_default(),
            "menubar" => events::focused_app_pid().map(|pid| kids(application(pid).get_element("AXMenuBar"))).unwrap_or_default(),
            "extras" => {
                // Status items belong to many processes (Control Center, each
                // app's own icon): find them where they are, along the right
                // side of the menu bar, right to left.
                let width = self.screen_size().map(|(w, _)| w).unwrap_or(1440.0);
                let mut v: Vec<Node> = vec![];
                let mut seen = std::collections::HashSet::new();
                let mut x = width - 4.0;
                while x > width * 0.3 {
                    if let Some(n) = events::element_at(x, 12.0) {
                        let sub = n.get_string("AXSubrole");
                        let role = n.role_str();
                        let key = Accessible::key(&n);
                        if (sub == "AXMenuExtra" || role == "AXMenuBarItem") && seen.insert(key) && sub != "AXMenuBarItem" && sub == "AXMenuExtra" {
                            v.push(Arc::new(n) as Node);
                        }
                    }
                    x -= 10.0;
                }
                v
            }
            _ => vec![],
        }
    }

    fn foreground_window(&self) -> Option<Node> {
        let pid = events::focused_app_pid()?;
        application(pid).get_element("AXFocusedWindow").map(|n| Arc::new(n) as Node)
    }

    fn current_folder(&self) -> Option<std::path::PathBuf> {
        // Finder windows expose their folder as AXDocument (a file:// URL).
        let pid = events::focused_app_pid()?;
        let win = application(pid).get_element("AXFocusedWindow")?;
        let url = win.get_string("AXDocument");
        if let Some(path) = url.strip_prefix("file://") {
            return Some(std::path::PathBuf::from(percent_decode(path)));
        }
        // Finder: no AXDocument, but every file row carries its own AXURL;
        // the folder is that file's parent.
        let list = application(pid).get_element("AXFocusedUIElement")?;
        let rows: Vec<ax::MacNode> = list
            .get("AXSelectedRows")
            .or_else(|| list.get("AXRows"))
            .or_else(|| list.get("AXChildren"))
            .map(|a| a.array().into_iter().filter(|c| c.is_element()).take(3).map(|el| ax::MacNode { el }).collect())
            .unwrap_or_default();
        fn find_url(n: &ax::MacNode, depth: u32) -> Option<String> {
            if let Some(u) = n.get("AXURL").and_then(|u| file_path_of(&u)) {
                return Some(u);
            }
            if depth == 0 {
                return None;
            }
            let kids = n.get("AXChildren")?;
            kids.array().into_iter().filter(|c| c.is_element()).take(6).find_map(|el| find_url(&ax::MacNode { el }, depth - 1))
        }
        let path = rows.iter().find_map(|r| find_url(r, 3))?;
        let p = std::path::PathBuf::from(path.trim_end_matches('/'));
        p.parent().filter(|d| d.is_dir()).map(|d| d.to_path_buf())
    }

    fn foreground_app(&self) -> String {
        events::focused_app_pid().map(|p| application(p).get_string("AXTitle")).unwrap_or_default()
    }

    fn element_at(&self, x: f64, y: f64) -> Option<Node> {
        events::element_at(x, y).map(|n| Arc::new(n) as Node)
    }

    fn mouse_position(&self) -> Option<(f64, f64)> {
        events::mouse_location()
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
        let rect = match region {
            Some(r) => r,
            None => self
                .foreground_window()
                .and_then(|w| w.info().bounds)
                .ok_or("no foreground window to capture")?,
        };
        Ok((system::screenshot_png(rect)?, rect))
    }

    fn ocr(&self, png: &[u8], origin: Rect) -> Result<Vec<(String, Rect)>, String> {
        system::ocr(png, origin, false)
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
    fn other_screen_reader(&self) -> Option<(String, String)> {
        let running = std::process::Command::new("/usr/bin/pgrep").args(["-x", "VoiceOver"]).output().ok().is_some_and(|o| o.status.success());
        let running = running && system::voiceover_enabled();
        running.then(|| ("VoiceOver".to_string(), "press Command F5".to_string()))
    }

    fn screen_size(&self) -> Option<(f64, f64)> {
        let r = unsafe { CGDisplayBounds(CGMainDisplayID()) };
        Some((r.size.width, r.size.height))
    }

    fn magnify(&self, level: f64, _center: (f64, f64), filter: speechyaap_core::platform::ColorFilter) -> Result<(), String> {
        // macOS has no public magnification API: drive the built-in Zoom
        // (which follows focus and the text cursor by itself) with its
        // keyboard shortcuts, and invert colours with the display transfer.
        let mut z = self.zoom.lock_ok();
        let key = |k: &str| system::inject(&SyntheticInput::Key(k.into()));
        if level > 1.0 && z.0 <= 1.0 {
            if !system::zoom_shortcuts_enabled() {
                return Err("To use the magnifier, turn on System Settings, Accessibility, Zoom, Use keyboard shortcuts to zoom. Then press this key again".into());
            }
            key("command+alt+8")?;
        }
        if level > 1.0 {
            // Each Zoom step is roughly a factor of 1.4.
            let steps = ((level / z.0.max(1.0)).ln() / 1.4f64.ln()).round() as i32;
            for _ in 0..steps.unsigned_abs() {
                key(if steps > 0 { "command+alt+=" } else { "command+alt+-" })?;
                std::thread::sleep(std::time::Duration::from_millis(60));
            }
        } else if z.0 > 1.0 {
            key("command+alt+8")?;
        }
        z.0 = level;
        if filter != z.1 {
            use speechyaap_core::platform::ColorFilter;
            z.1 = filter;
            match filter {
                ColorFilter::Inverted => system::set_inverted(true)?,
                ColorFilter::Normal => system::set_inverted(false)?,
                ColorFilter::Grayscale => {
                    system::set_inverted(false)?;
                    return Err("grayscale: turn on Color Filters in System Settings, Accessibility, Display".into());
                }
            }
        }
        Ok(())
    }

    fn other_apps_audio(&self, volume: f32, _left: f32, _right: f32) -> Result<(), String> {
        // No per-app volume API on macOS; ducking lowers the system output
        // except while Speechyaap itself plays (Speechyaap raises its own gain).
        if (volume - 1.0).abs() < f32::EPSILON {
            return Ok(());
        }
        Err("macOS does not let other apps' volume be changed; Speechyaap's own sound split still works".into())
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
}

impl Drop for MacPlatform {
    fn drop(&mut self) {
        Platform::stop(self);
    }
}

/// Used by `speechyaap --dump-tree`.
pub fn dump(node: &MacNode, depth: usize, max: usize, out: &mut String) {
    let i = node.info();
    out.push_str(&format!("{}{:?} {:?} {:?}\n", "  ".repeat(depth), i.role, i.name, i.value));
    if depth < max {
        for c in node.get("AXChildren").map(|a| a.array()).unwrap_or_default() {
            if c.is_element() {
                dump(&MacNode { el: c }, depth + 1, max, out);
            }
        }
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFURLCreateFilePathURL(alloc: *const std::ffi::c_void, url: *const std::ffi::c_void, err: *mut *const std::ffi::c_void) -> *const std::ffi::c_void;
    fn CFURLCopyFileSystemPath(url: *const std::ffi::c_void, style: i64) -> *const std::ffi::c_void;
}

/// POSIX path of a file URL, resolving Finder's file-reference URLs
/// (file:///.file/id=...) through CFURLCreateFilePathURL.
fn file_path_of(u: &ffi::CF) -> Option<String> {
    unsafe {
        if ffi::CFGetTypeID(u.0) != ffi::CFURLGetTypeID() {
            return None;
        }
        let path_url = ffi::CF::owned(CFURLCreateFilePathURL(std::ptr::null(), u.0, std::ptr::null_mut()))?;
        let s = ffi::CF::owned(CFURLCopyFileSystemPath(path_url.0, 0))?;
        s.as_string().filter(|p| p.starts_with('/'))
    }
}

#[cfg(test)]
mod folder_tests {
    #[test]
    fn decodes_file_urls() {
        assert_eq!(super::percent_decode("/Users/me/My%20Files/"), "/Users/me/My Files/");
    }
}
