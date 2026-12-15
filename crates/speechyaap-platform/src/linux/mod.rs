//! Linux backend: AT-SPI2, evdev/uinput, speech-dispatcher, Tesseract.

pub mod atspi;
pub mod input;

use speechyaap_core::LockExt;
use speechyaap_core::events::EventSink;
use speechyaap_core::model::{Node, Rect};
use speechyaap_core::platform::{Battery, MouseButton, Platform, SyntheticInput};
use speechyaap_core::router::InputRouter;
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use zbus::blocking::Connection;

pub struct LinuxPlatform {
    conn: OnceLock<Option<Arc<Connection>>>,
    last_focus: Arc<Mutex<Option<Node>>>,
    last_window: Arc<Mutex<Option<Node>>>,
}

impl LinuxPlatform {
    pub fn new() -> Self {
        LinuxPlatform { conn: OnceLock::new(), last_focus: Default::default(), last_window: Default::default() }
    }
    pub fn conn(&self) -> Option<Arc<Connection>> {
        self.conn
            .get_or_init(|| match atspi::connect() {
                Ok(c) => Some(Arc::new(c)),
                Err(e) => {
                    log::error!("{e}");
                    None
                }
            })
            .clone()
    }
}

impl Default for LinuxPlatform {
    fn default() -> Self {
        Self::new()
    }
}

fn run_out(cmd: &str, args: &[&str]) -> Option<Vec<u8>> {
    let out = Command::new(cmd).args(args).stderr(Stdio::null()).output().ok()?;
    out.status.success().then_some(out.stdout)
}

fn wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some()
}

/// Tell applications a screen reader is running (org.a11y.Status on the
/// session bus), as Orca does. Chrome, Electron apps (Slack, Discord, VS
/// Code) and Qt apps only build their accessibility trees once this is set.
fn set_a11y_status(on: bool) {
    let Ok(session) = Connection::session() else { return };
    for prop in ["IsEnabled", "ScreenReaderEnabled"] {
        if !on && prop == "IsEnabled" {
            // Other assistive tools may still need the bus.
            continue;
        }
        let r = session.call_method(
            Some("org.a11y.Bus"),
            "/org/a11y/bus",
            Some("org.freedesktop.DBus.Properties"),
            "Set",
            &("org.a11y.Status", prop, zbus::zvariant::Value::from(on)),
        );
        if let Err(e) = r {
            log::warn!("could not set {prop}: {e}");
        }
    }
}

impl Platform for LinuxPlatform {
    fn name(&self) -> &'static str {
        "linux"
    }

    fn check_permissions(&self, _prompt: bool) -> Result<(), String> {
        self.conn().map(|_| ()).ok_or_else(|| "The accessibility bus is not running. Enable accessibility in your desktop settings (for GNOME: gsettings set org.gnome.desktop.interface toolkit-accessibility true).".into())
    }

    fn start_events(&self, sink: EventSink) -> Result<(), String> {
        set_a11y_status(true);
        let conn = self.conn().ok_or("no accessibility bus")?;
        // Track the active window from focus events for screenshots/title.
        let (tx, rx) = std::sync::mpsc::channel();
        atspi::spawn_events(conn, tx, self.last_focus.clone())?;
        let last_window = self.last_window.clone();
        std::thread::spawn(move || {
            for ev in rx {
                if let speechyaap_core::events::AppEvent::Foreground { window: Some(w), .. } = &ev {
                    *last_window.lock_ok() = Some(w.clone());
                }
                if sink.send(ev).is_err() {
                    return;
                }
            }
        });
        Ok(())
    }

    fn stop(&self) {
        set_a11y_status(false);
    }

    fn start_input(&self, router: Arc<InputRouter>) -> Result<(), String> {
        input::spawn(router)
    }

    fn focused(&self) -> Option<Node> {
        self.last_focus.lock_ok().clone()
    }

    fn foreground_window(&self) -> Option<Node> {
        if let Some(w) = self.last_window.lock_ok().clone() {
            return Some(w);
        }
        // Walk up from the focus to its frame/window.
        let mut cur = self.focused();
        while let Some(n) = cur {
            let r = n.info().role;
            if matches!(r, speechyaap_core::model::Role::Window | speechyaap_core::model::Role::Dialog) {
                return Some(n);
            }
            cur = n.parent();
        }
        None
    }

    fn foreground_app(&self) -> String {
        self.focused().map(|f| f.app_name()).unwrap_or_default()
    }

    fn clipboard_text(&self) -> Option<String> {
        let out = if wayland() { run_out("wl-paste", &["--no-newline"]) } else { run_out("xclip", &["-o", "-selection", "clipboard"]) }?;
        Some(String::from_utf8_lossy(&out).into_owned())
    }

    fn set_clipboard_text(&self, text: &str) -> bool {
        let (cmd, args): (&str, &[&str]) = if wayland() { ("wl-copy", &[]) } else { ("xclip", &["-selection", "clipboard"]) };
        let Ok(mut child) = Command::new(cmd).args(args).stdin(Stdio::piped()).spawn() else { return false };
        if let Some(mut s) = child.stdin.take() {
            let _ = s.write_all(text.as_bytes());
        }
        child.wait().map(|s| s.success()).unwrap_or(false)
    }

    fn battery(&self) -> Option<Battery> {
        let dir = std::fs::read_dir("/sys/class/power_supply").ok()?.flatten().find(|e| e.file_name().to_string_lossy().starts_with("BAT"))?.path();
        let read = |f: &str| std::fs::read_to_string(dir.join(f)).ok().map(|s| s.trim().to_string());
        let status = read("status").unwrap_or_default();
        Some(Battery {
            percent: read("capacity").and_then(|c| c.parse().ok()),
            charging: status == "Charging" || status == "Full",
            on_ac: status != "Discharging",
            minutes_left: None,
        })
    }

    fn inject(&self, input: &SyntheticInput) -> Result<(), String> {
        // xdotool (X11) / ydotool (Wayland) keep this simple and robust.
        let tool = if wayland() { "ydotool" } else { "xdotool" };
        let st = match input {
            SyntheticInput::Click { x, y, button } => {
                let b = if *button == MouseButton::Left { "1" } else { "3" };
                Command::new(tool).args(["mousemove", &format!("{x:.0}"), &format!("{y:.0}"), "click", b]).status()
            }
            SyntheticInput::MoveMouse { x, y } => Command::new(tool).args(["mousemove", &format!("{x:.0}"), &format!("{y:.0}")]).status(),
            SyntheticInput::Key(chord) => Command::new(tool).args(["key", &xdo_chord(chord)]).status(),
            SyntheticInput::HoldKey { key, millis } => {
                let k = xdo_chord(key);
                let _ = Command::new(tool).args(["keydown", &k]).status();
                std::thread::sleep(std::time::Duration::from_millis((*millis).min(10_000)));
                Command::new(tool).args(["keyup", &k]).status()
            }
            SyntheticInput::Type(t) => Command::new(tool).args(["type", "--", t]).status(),
            SyntheticInput::MouseButton { button, down } => {
                let b = if *button == MouseButton::Left { "1" } else { "3" };
                Command::new(tool).args([if *down { "mousedown" } else { "mouseup" }, b]).status()
            }
            SyntheticInput::Scroll { dx, dy } => {
                // X11 buttons 4/5 scroll up/down, 6/7 left/right.
                let mut args = vec!["click".to_string(), "--repeat".into(), dy.unsigned_abs().max(dx.unsigned_abs()).to_string()];
                args.push(if *dy < 0 { "4" } else if *dy > 0 { "5" } else if *dx < 0 { "6" } else { "7" }.into());
                Command::new(tool).args(&args).status()
            }
        };
        match st {
            Ok(s) if s.success() => Ok(()),
            Ok(_) => Err(format!("{tool} failed")),
            Err(e) => Err(format!("{tool} not available: {e}")),
        }
    }

    fn screenshot_png(&self, region: Option<Rect>) -> Result<(Vec<u8>, Rect), String> {
        let r = match region {
            Some(r) => r,
            None => self.foreground_window().and_then(|w| w.info().bounds).ok_or("no foreground window")?,
        };
        let geom = format!("{}x{}+{}+{}", r.w as i64, r.h as i64, r.x as i64, r.y as i64);
        let png = if wayland() {
            run_out("grim", &["-g", &format!("{},{} {}x{}", r.x as i64, r.y as i64, r.w as i64, r.h as i64), "-"])
        } else {
            run_out("import", &["-window", "root", "-crop", &geom, "png:-"])
        }
        .ok_or("screen capture failed (install grim on Wayland or ImageMagick on X11)")?;
        Ok((png, r))
    }

    fn ocr(&self, png: &[u8], origin: Rect) -> Result<Vec<(String, Rect)>, String> {
        let mut child = Command::new("tesseract")
            .args(["stdin", "stdout", "tsv"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("tesseract not available: {e}"))?;
        child.stdin.take().ok_or("stdin")?.write_all(png).map_err(|e| e.to_string())?;
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        let img = crate::png_util::decode(png)?;
        Ok(parse_tesseract_tsv(&String::from_utf8_lossy(&out.stdout), origin, img.width, img.height))
    }

    fn beep(&self, _hz: u32, _ms: u32) {
        crate::sounds::play(speechyaap_core::platform::Earcon::Tick)
    }
    fn play(&self, sound: speechyaap_core::platform::Earcon) {
        crate::sounds::play(sound)
    }

    fn other_screen_reader(&self) -> Option<(String, String)> {
        let running = Command::new("pgrep").args(["-x", "orca"]).output().ok().is_some_and(|o| o.status.success());
        running.then(|| ("Orca".to_string(), "press Super Alt S".to_string()))
    }

    fn screen_size(&self) -> Option<(f64, f64)> {
        let out = run_out("xdotool", &["getdisplaygeometry"])?;
        let s = String::from_utf8_lossy(&out);
        let mut it = s.split_whitespace().filter_map(|v| v.parse::<f64>().ok());
        Some((it.next()?, it.next()?))
    }

    fn magnify(&self, level: f64, _center: (f64, f64), filter: speechyaap_core::platform::ColorFilter) -> Result<(), String> {
        // GNOME's built-in magnifier follows focus and the caret itself.
        use speechyaap_core::platform::ColorFilter;
        let gs = |schema: &str, key: &str, val: &str| Command::new("gsettings").args(["set", schema, key, val]).status().is_ok_and(|s| s.success());
        let on = level > 1.0;
        if !gs("org.gnome.desktop.a11y.applications", "screen-magnifier-enabled", if on { "true" } else { "false" }) {
            return Err("the magnifier needs GNOME (gsettings was not found)".into());
        }
        if on {
            gs("org.gnome.desktop.a11y.magnifier", "mag-factor", &format!("{level:.2}"));
            gs("org.gnome.desktop.a11y.magnifier", "mouse-tracking", "'centered'");
            gs("org.gnome.desktop.a11y.magnifier", "focus-tracking", "'centered'");
            gs("org.gnome.desktop.a11y.magnifier", "caret-tracking", "'centered'");
        }
        gs("org.gnome.desktop.a11y.magnifier", "invert-lightness", if filter == ColorFilter::Inverted { "true" } else { "false" });
        gs("org.gnome.desktop.a11y.magnifier", "color-saturation", if filter == ColorFilter::Grayscale { "0.0" } else { "1.0" });
        Ok(())
    }

    fn other_apps_audio(&self, volume: f32, left: f32, right: f32) -> Result<(), String> {
        // PulseAudio / PipeWire: every sink input except Speechyaap's own.
        let out = run_out("pactl", &["-f", "json", "list", "sink-inputs"]).ok_or("pactl (PulseAudio or PipeWire) is not available")?;
        let text = String::from_utf8_lossy(&out);
        let me = std::process::id().to_string();
        // Light parsing: each object has "index": N and properties with
        // "application.process.id": "PID".
        for obj in text.split("{\"index\":").skip(1) {
            let id: String = obj.chars().take_while(|c| c.is_ascii_digit()).collect();
            if id.is_empty() || obj.contains(&format!("\"application.process.id\":\"{me}\"")) {
                continue;
            }
            let l = format!("{}%", (volume * left * 100.0).round());
            let r = format!("{}%", (volume * right * 100.0).round());
            let _ = Command::new("pactl").args(["set-sink-input-volume", &id, &l, &r]).status();
        }
        Ok(())
    }

    fn prompt_text(&self, title: &str, message: &str) -> Option<String> {
        let out = run_out("zenity", &["--entry", "--title", title, "--text", message])?;
        let s = String::from_utf8_lossy(&out).trim().to_string();
        (!s.is_empty()).then_some(s)
    }

    fn choose_from_list(&self, title: &str, items: &[String]) -> Option<usize> {
        let mut args = vec!["--list".to_string(), "--title".into(), title.into(), "--column".into(), "#".into(), "--column".into(), "Item".into(), "--hide-column=1".into(), "--print-column=1".into()];
        for (i, it) in items.iter().enumerate() {
            args.push(i.to_string());
            args.push(it.clone());
        }
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let out = run_out("zenity", &refs)?;
        String::from_utf8_lossy(&out).trim().parse().ok()
    }
}

fn xdo_chord(chord: &str) -> String {
    chord
        .split('+')
        .map(|p| match p.to_ascii_lowercase().as_str() {
            "control" | "ctrl" => "ctrl".to_string(),
            "uparrow" => "Up".into(),
            "downarrow" => "Down".into(),
            "leftarrow" => "Left".into(),
            "rightarrow" => "Right".into(),
            "enter" => "Return".into(),
            "escape" => "Escape".into(),
            "space" => "space".into(),
            "tab" => "Tab".into(),
            "backspace" => "BackSpace".into(),
            "command" | "meta" => "super".into(),
            "delete" => "Delete".into(),
            "home" => "Home".into(),
            "end" => "End".into(),
            "pageup" => "Prior".into(),
            "pagedown" => "Next".into(),
            f if f.len() <= 3 && f.starts_with('f') && f[1..].parse::<u8>().is_ok() => f.to_uppercase(),
            o => o.to_string(),
        })
        .collect::<Vec<_>>()
        .join("+")
}

/// Group Tesseract word rows into lines with bounding boxes.
pub fn parse_tesseract_tsv(tsv: &str, origin: Rect, img_w: u32, img_h: u32) -> Vec<(String, Rect)> {
    use std::collections::BTreeMap;
    let sx = origin.w / img_w.max(1) as f64;
    let sy = origin.h / img_h.max(1) as f64;
    // The words of one line and its box (left, top, right, bottom).
    type Line = (Vec<String>, [f64; 4]);
    let mut lines: BTreeMap<(i64, i64, i64), Line> = BTreeMap::new();
    for row in tsv.lines().skip(1) {
        let c: Vec<&str> = row.split('\t').collect();
        if c.len() < 12 || c[0] != "5" {
            continue;
        }
        let word = c[11].trim();
        let conf: f64 = c[10].parse().unwrap_or(-1.0);
        if word.is_empty() || conf < 30.0 {
            continue;
        }
        let key = (c[2].parse().unwrap_or(0), c[3].parse().unwrap_or(0), c[4].parse().unwrap_or(0));
        let (l, t, w, h): (f64, f64, f64, f64) = (c[6].parse().unwrap_or(0.0), c[7].parse().unwrap_or(0.0), c[8].parse().unwrap_or(0.0), c[9].parse().unwrap_or(0.0));
        let e = lines.entry(key).or_insert((vec![], [f64::MAX, f64::MAX, 0.0, 0.0]));
        e.0.push(word.to_string());
        e.1 = [e.1[0].min(l), e.1[1].min(t), e.1[2].max(l + w), e.1[3].max(t + h)];
    }
    lines
        .into_values()
        .map(|(words, b)| (words.join(" "), Rect { x: origin.x + b[0] * sx, y: origin.y + b[1] * sy, w: (b[2] - b[0]) * sx, h: (b[3] - b[1]) * sy }))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tsv() {
        let tsv = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n\
5\t1\t1\t1\t1\t1\t10\t20\t30\t10\t96\tHello\n\
5\t1\t1\t1\t1\t2\t45\t20\t40\t10\t95\tworld\n\
5\t1\t1\t1\t2\t1\t10\t40\t30\t10\t10\tjunk\n";
        let r = parse_tesseract_tsv(tsv, Rect { x: 100.0, y: 0.0, w: 200.0, h: 100.0 }, 200, 100);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].0, "Hello world");
        assert_eq!(r[0].1.x, 110.0);
        assert_eq!(r[0].1.w, 75.0);
        assert_eq!(xdo_chord("control+s"), "ctrl+s");
        assert_eq!(xdo_chord("f2"), "F2");
        assert_eq!(xdo_chord("alt+upArrow"), "alt+Up");
    }
}
