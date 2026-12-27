//! AXObserver event thread.

use super::ax::{application, system_wide, MacNode};
use super::ffi::*;
use speechyaap_core::events::{AppEvent, EventSink, Politeness};
use speechyaap_core::model::Node;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const APP_NOTIFICATIONS: &[&str] = &[
    "AXFocusedUIElementChanged",
    "AXFocusedWindowChanged",
    "AXMainWindowChanged",
    "AXValueChanged",
    "AXSelectedTextChanged",
    "AXTitleChanged",
    "AXMenuOpened",
    "AXMenuClosed",
    "AXMenuItemSelected",
    "AXSelectedChildrenChanged",
    "AXSelectedRowsChanged",
    "AXSelectedCellsChanged",
    "AXRowExpanded",
    "AXRowCollapsed",
    "AXAnnouncementRequested",
    "AXLiveRegionChanged",
    "AXLiveRegionCreated",
    "AXElementBusyChanged",
    "AXLoadComplete",
    "AXApplicationActivated",
    // Notification banners (watched in the Notification Center process).
    "AXWindowCreated",
];

thread_local! {
    static ACTIVE_PID: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
    /// A process showing UI for the active app (Open and Save dialogs).
    static GUEST_PID: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
    /// The Notification Center process, whose new windows are banners.
    static NOTIFY_PID: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
    static SINK: RefCell<Option<EventSink>> = const { RefCell::new(None) };
}

fn send(ev: AppEvent) {
    SINK.with(|s| {
        if let Some(s) = s.borrow().as_ref() {
            let _ = s.send(ev);
        }
    });
}

extern "C" fn observer_cb(_obs: AXObserverRef, element: AXUIElementRef, notification: CFStringRef, info: CFDictionaryRef, _refcon: *mut c_void) {
    // Never let a panic unwind across the FFI boundary into the run loop.
    let _ = std::panic::catch_unwind(|| unsafe {
        let name = cfstring_to_string(notification);
        let Some(el) = CF::retained(element) else { return };
        let source = MacNode { el };
        let pid = source.pid();
        if matches!(name.as_str(), "AXFocusedUIElementChanged" | "AXFocusedWindowChanged" | "AXMainWindowChanged"
            | "AXMenuOpened" | "AXMenuClosed" | "AXMenuItemSelected" | "AXSelectedChildrenChanged" | "AXSelectedRowsChanged" | "AXSelectedCellsChanged")
            && !ACTIVE_PID.with(|active| active.get() == Some(pid))
            && !GUEST_PID.with(|guest| guest.get() == Some(pid))
        {
            return;
        }
        if let Some(path) = std::env::var_os("SPEECHYAAP_EVENT_DEBUG") {
            // Diagnostics: event names, roles and text lengths only (no
            // content), so a dump of a chat or terminal reveals nothing.
            use std::io::Write as _;
            static T0: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
            let t0 = *T0.get_or_init(Instant::now);
            let t = Instant::now();
            let role = source.role_str();
            let vlen = if matches!(name.as_str(), "AXValueChanged" | "AXSelectedTextChanged") {
                source.get("AXNumberOfCharacters").and_then(|c| c.as_i64()).unwrap_or(-1)
            } else {
                -1
            };
            let cost = t.elapsed().as_micros();
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
                let _ = writeln!(f, "{:>8} ms pid {pid} {name} {role} chars:{vlen} ({cost} us)", t0.elapsed().as_millis());
            }
        }
        let node: Node = Arc::new(source);
        let ev = match name.as_str() {
            "AXFocusedUIElementChanged" => {
                let focused = application(pid).get_element("AXFocusedUIElement").map(|n| Arc::new(n) as Node);
                AppEvent::Focus(focused.unwrap_or(node))
            }
            "AXFocusedWindowChanged" | "AXMainWindowChanged" => {
                let app = node.app_name();
                let window = application(pid).get_element("AXFocusedWindow").map(|w| Arc::new(w) as Node);
                AppEvent::Foreground { window, app }
            }
            "AXValueChanged" => AppEvent::ValueChanged(node),
            "AXSelectedTextChanged" => AppEvent::CaretMoved(node),
            "AXTitleChanged" => AppEvent::NameChanged(node),
            "AXMenuOpened" => AppEvent::MenuOpened(node),
            "AXMenuClosed" => AppEvent::MenuClosed,
            "AXMenuItemSelected" => AppEvent::Focus(node),
            "AXSelectedChildrenChanged" | "AXSelectedRowsChanged" | "AXSelectedCellsChanged" => AppEvent::SelectionChanged(node),
            "AXRowExpanded" | "AXRowCollapsed" | "AXElementBusyChanged" => AppEvent::StateChanged(node),
            "AXLiveRegionChanged" | "AXLiveRegionCreated" => {
                let text = live_text(&node);
                if text.is_empty() {
                    return;
                }
                AppEvent::Announcement(text, Politeness::Polite)
            }
            "AXAnnouncementRequested" => {
                let text = if info.is_null() {
                    String::new()
                } else {
                    let key = cfstr("AXAnnouncementKey");
                    let v = CFDictionaryGetValue(info, key.0);
                    if v.is_null() {
                        String::new()
                    } else {
                        CF::retained(v).map(|c| c.to_text()).unwrap_or_default()
                    }
                };
                if text.is_empty() {
                    return;
                }
                AppEvent::Announcement(text, Politeness::Assertive)
            }
            // Banners are read by the Notification Center poll (once).
            "AXWindowCreated" => return,
            "AXApplicationActivated" => return,
            "AXLoadComplete" => AppEvent::TextChanged(node),
            _ => return,
        };
        send(ev);
    });
}

fn live_text(node: &Node) -> String {
    let info = node.info();
    if !info.name.is_empty() {
        return info.name;
    }
    if !info.value.is_empty() {
        return info.value;
    }
    node.children().iter().take(20).map(|c| c.info().display_text().to_string()).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Every piece of text in a notification banner, in order, once.
fn banner_text(window: &Node) -> String {
    fn walk(n: &Node, depth: u32, out: &mut Vec<String>) {
        if depth > 8 || out.len() > 12 {
            return;
        }
        let i = n.info();
        for t in [&i.name, &i.value, &i.description] {
            let t = t.trim();
            if !t.is_empty() && !out.iter().any(|o| o == t) && !matches!(i.role, speechyaap_core::model::Role::Button) {
                out.push(t.to_string());
            }
        }
        for k in n.children().into_iter().take(20) {
            walk(&k, depth + 1, out);
        }
    }
    let mut out = vec![];
    walk(window, 0, &mut out);
    out.retain(|t| t != "Notification Center");
    out.join(", ")
}

/// Cheap fingerprint of Notification Center's windows and their direct
/// children (element hashes + counts), so the text walk only runs on change.
fn banner_signature(wins: &[Node]) -> Vec<u64> {
    let mut sig = Vec::new();
    for w in wins {
        let kids = w.children();
        sig.push(w.key());
        sig.push(kids.len() as u64);
        sig.extend(kids.iter().map(|k| k.key()));
    }
    sig
}

/// Walk the banner text when the signature changed, or as a safety net when
/// the last walk is old (text can change inside an unchanged element tree).
fn banner_walk_due(last: Option<&[u64]>, now: &[u64], since_walk: Duration) -> bool {
    last != Some(now) || since_walk >= Duration::from_secs(10)
}

struct Observed {
    _observer: CF,
    rl: CFRunLoopRef,
    src: CFRunLoopSourceRef,
}

impl Drop for Observed {
    fn drop(&mut self) {
        // Dropped on the ax-events thread, which added the source to its own
        // run loop; the observer (dropped after this) owns the source.
        unsafe { CFRunLoopRemoveSource(self.rl, self.src, kCFRunLoopDefaultMode) };
    }
}

const MAX_OBSERVE_TRIES: u32 = 5;
const OBSERVE_RETRY: Duration = Duration::from_secs(2);

/// Observe `pid` unless already observed; a failed attempt (app not ready) is
/// retried on later polls, at most every 2 s and 5 times.
fn ensure_observed(observed: &mut HashMap<i32, Observed>, tries: &mut HashMap<i32, (u32, Instant)>, pid: i32) {
    if observed.contains_key(&pid) {
        return;
    }
    if let Some((n, at)) = tries.get(&pid) {
        if *n >= MAX_OBSERVE_TRIES || at.elapsed() < OBSERVE_RETRY {
            return;
        }
    }
    match observe_app(pid) {
        Some(o) => {
            observed.insert(pid, o);
            tries.remove(&pid);
        }
        None => {
            let n = tries.get(&pid).map_or(0, |t| t.0) + 1;
            tries.insert(pid, (n, Instant::now()));
        }
    }
}

pub struct EventThread {
    pub follow_mouse: Arc<AtomicBool>,
}

const CHROMIUM_APPS: &[&str] = &["Google Chrome", "Chrome", "Microsoft Edge", "Brave Browser", "Chromium", "Opera", "Vivaldi", "Arc"];

extern "C" {
    fn proc_pidpath(pid: i32, buf: *mut u8, size: u32) -> i32;
}

/// An app built on Chromium in any form: Electron (VS Code, Slack, Discord),
/// the Chromium Embedded Framework (Spotify, Steam) or a bundled Chromium.
/// They build their accessibility tree only when a screen reader asks.
fn is_chromium_based(pid: i32) -> bool {
    let mut buf = [0u8; 4096];
    let n = unsafe { proc_pidpath(pid, buf.as_mut_ptr(), buf.len() as u32) };
    if n <= 0 {
        return false;
    }
    let exe = std::path::PathBuf::from(String::from_utf8_lossy(&buf[..n as usize]).into_owned());
    // .../Foo.app/Contents/MacOS/Foo → .../Foo.app/Contents/Frameworks
    let Some(frameworks) = exe.parent().and_then(|p| p.parent()).map(|c| c.join("Frameworks")) else { return false };
    let Ok(entries) = std::fs::read_dir(frameworks) else { return false };
    entries.flatten().any(|e| {
        let n = e.file_name().to_string_lossy().to_lowercase();
        // Google Chrome keeps its helpers inside its framework bundle.
        if n.ends_with(".framework") {
            let fw = e.path();
            return [fw.join("Helpers"), fw.join("Versions/Current/Helpers")].iter().any(|d| {
                std::fs::read_dir(d).is_ok_and(|it| {
                    it.flatten().any(|h| h.file_name().to_string_lossy().to_lowercase().ends_with("helper (renderer).app"))
                })
            });
        }
        n.contains("electron") || n.contains("chromium") || n.contains("libcef") || n.starts_with("cef")
            // Every Chromium-based app ships its renderer as a helper app.
            || n.ends_with("helper (renderer).app")
    })
}

fn observe_app(pid: i32) -> Option<Observed> {
    unsafe {
        let mut obs: AXObserverRef = std::ptr::null_mut();
        if AXObserverCreateWithInfoCallback(pid, observer_cb, &mut obs) != kAXErrorSuccess || obs.is_null() {
            return None;
        }
        let observer = CF(obs as CFTypeRef);
        let app = application(pid);
        // Ask Electron/Chromium apps to build their accessibility trees, as VoiceOver does.
        app.set_bool("AXManualAccessibility", true);
        let title = app.get_string("AXTitle");
        // Chromium browsers and Electron apps (VS Code, Slack, Discord,
        // Teams, WhatsApp desktop builds) switch on their screen reader
        // support when they see this, as they do for VoiceOver: VS Code's
        // editor is otherwise "not accessible at this time".
        if CHROMIUM_APPS.contains(&title.as_str()) || is_chromium_based(pid) {
            app.set_bool("AXEnhancedUserInterface", true);
        }
        let mut ok = 0;
        for n in APP_NOTIFICATIONS {
            let s = cfstr(n);
            let e = AXObserverAddNotification(obs, app.el.0, s.0, std::ptr::null_mut());
            if e == kAXErrorSuccess || e == kAXErrorNotificationAlreadyRegistered {
                ok += 1;
            }
        }
        if ok == 0 {
            // `observer` releases on drop; the caller retries later.
            return None;
        }
        let src = AXObserverGetRunLoopSource(obs);
        let rl = CFRunLoopGetCurrent();
        CFRunLoopAddSource(rl, src, kCFRunLoopDefaultMode);
        Some(Observed { _observer: observer, rl, src })
    }
}

/// The last app the system named as active (see `focused_app_pid`).
static LAST_ACTIVE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

pub fn focused_app_pid() -> Option<i32> {
    let sw = system_wide();
    if let Some(app) = sw.get_element("AXFocusedApplication") {
        let pid = app.pid();
        LAST_ACTIVE.store(pid, Ordering::Relaxed);
        return Some(pid);
    }
    // The system names no app while the active one shows no window (its
    // last one was closed with command W). Ask that app itself: it says
    // whether it is still frontmost, where the owner of the frontmost
    // window is another app and NSWorkspace can lag off the main thread.
    let last = LAST_ACTIVE.load(Ordering::Relaxed);
    if last > 0 && application(last).get("AXFrontmost").and_then(|v| v.as_bool()) == Some(true) {
        return Some(last);
    }
    super::system::front_window_pid().or_else(super::system::frontmost_pid)
}

pub fn spawn(sink: EventSink, follow_mouse: Arc<AtomicBool>, stop: Arc<AtomicBool>) -> std::io::Result<()> {
    std::thread::Builder::new().name("ax-events".into()).spawn(move || {
        SINK.with(|s| *s.borrow_mut() = Some(sink.clone()));
        // Cap every AX IPC at 400ms so a hung app can never freeze Speechyaap
        // (NVDA needs a watchdog thread for this).
        unsafe { AXUIElementSetMessagingTimeout(system_wide().el.0, 0.4) };
        let mut observed: HashMap<i32, Observed> = HashMap::new();
        let mut tries: HashMap<i32, (u32, Instant)> = HashMap::new();
        let mut notify_checked = Instant::now() - Duration::from_secs(60);
        let mut banner_poll = Instant::now();
        let mut banners_seen: Option<Vec<String>> = None;
        let mut banner_sig: Option<Vec<u64>> = None;
        let mut banner_walked = Instant::now();
        let mut current_pid: Option<i32> = None;
        let mut last_focus = None;
        // Whether the active app had a window at the last look (see below).
        let mut had_window = true;
        let mut last_owner: Option<i32> = None;
        let mut last_focus_check = Instant::now();
        let mut last_mouse: Option<(i64, i64)> = None;
        let mut last_mouse_key = 0u64;
        let mut last_mouse_check = Instant::now();
        while !stop.load(Ordering::Relaxed) {
            let pid = focused_app_pid();
            if pid != current_pid {
                log::debug!(
                    "active app: {pid:?} (ax {:?}, front window {:?}, workspace {:?})",
                    system_wide().get_element("AXFocusedApplication").map(|a| a.pid()),
                    super::system::front_window_pid(),
                    super::system::frontmost_pid()
                );
                current_pid = pid;
                ACTIVE_PID.with(|active| active.set(pid));
                last_focus = None;
                last_owner = None;
                GUEST_PID.with(|g| g.set(None));
                if let Some(pid) = pid {
                    ensure_observed(&mut observed, &mut tries, pid);
                    let app = application(pid);
                    let win = app.get_element("AXFocusedWindow").map(|w| Arc::new(w) as Node);
                    had_window = win.is_some();
                    let _ = sink.send(AppEvent::Foreground { window: win, app: app.get_string("AXTitle") });
                    if let Some(f) = app.get_element("AXFocusedUIElement") {
                        last_focus = Some(speechyaap_core::model::Accessible::key(&f));
                        let _ = sink.send(AppEvent::Focus(Arc::new(f)));
                    }
                }
                // Drop observers for apps that have quit (keeps memory flat).
                if observed.len() > 32 {
                    observed.retain(|p, _| Some(*p) == current_pid || unsafe { libc_kill0(*p) });
                    tries.retain(|p, _| unsafe { libc_kill0(*p) });
                }
            }
            // Notification banners come from their own process: watch it
            // (and again if it restarts).
            if notify_checked.elapsed() > Duration::from_secs(20) {
                notify_checked = Instant::now();
                let pid = std::process::Command::new("pgrep").args(["-x", "NotificationCenter"]).output().ok()
                    .and_then(|o| String::from_utf8_lossy(&o.stdout).lines().next().and_then(|l| l.trim().parse::<i32>().ok()));
                if let Some(pid) = pid {
                    NOTIFY_PID.with(|p| p.set(Some(pid)));
                    ensure_observed(&mut observed, &mut tries, pid);
                }
            }
            // Banners do not always announce their window: look for new
            // Notification Center windows twice a second.
            if banner_poll.elapsed() >= Duration::from_millis(500) {
                banner_poll = Instant::now();
                if let Some(pid) = NOTIFY_PID.with(|p| p.get()) {
                    // Banners appear inside Notification Center's lasting
                    // window: read the text that is new since the last look.
                    let wins: Vec<Node> = application(pid).get("AXWindows").map(|v| v.array().into_iter().filter(|c| c.is_element()).map(MacNode::node).collect()).unwrap_or_default();
                    let sig = banner_signature(&wins);
                    if banner_walk_due(banner_sig.as_deref(), &sig, banner_walked.elapsed()) {
                    banner_walked = Instant::now();
                    banner_sig = Some(sig);
                    let now: Vec<String> = wins.iter().map(banner_text).filter(|t| !t.is_empty()).collect();
                    if let Some(before) = &banners_seen {
                        for t in now.iter().filter(|t| !before.contains(t)) {
                            let _ = sink.send(AppEvent::Announcement(t.clone(), Politeness::Assertive));
                        }
                    }
                    banners_seen = Some(now);
                    }
                }
            }
            unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.05, 0) };

            // Some applications change keyboard focus without posting AX notifications.
            // Compare identities before queuing work on the speech thread.
            if last_focus_check.elapsed() >= Duration::from_millis(180) {
                last_focus_check = Instant::now();
                // Open and Save dialogs, and other out-of-process views, belong
                // to another process: the app reports no focus of its own,
                // the system-wide element finds it.
                let focus = current_pid
                    .and_then(|pid| application(pid).get_element("AXFocusedUIElement"))
                    .or_else(|| system_wide().get_element("AXFocusedUIElement"));
                if let Some(pid) = current_pid {
                    ensure_observed(&mut observed, &mut tries, pid);
                }
                if let Some(f) = focus {
                    had_window = true;
                    // Same element as last tick: nothing new to learn (no pid IPC).
                    let key = speechyaap_core::model::Accessible::key(&f);
                    if last_focus != Some(key) {
                        let owner = f.pid();
                        GUEST_PID.with(|g| g.set((Some(owner) != current_pid).then_some(owner)));
                        last_owner = Some(owner);
                        last_focus = Some(key);
                        let _ = sink.send(AppEvent::Focus(Arc::new(f)));
                    }
                    // Retry observing a guest process whose first attempt failed.
                    if let Some(owner) = last_owner.filter(|o| Some(*o) != current_pid && *o > 0) {
                        ensure_observed(&mut observed, &mut tries, owner);
                    }
                } else {
                    last_focus = None;
                    // Focus vanished: if the app closed its last window (command W),
                    // it is still active with nothing to show. Say so once.
                    if let Some(pid) = current_pid.filter(|_| had_window) {
                        let app = application(pid);
                        if app.get_element("AXFocusedWindow").is_none() {
                            let _ = sink.send(AppEvent::Foreground { window: None, app: app.get_string("AXTitle") });
                            had_window = false;
                        }
                    }
                }
            }

            if follow_mouse.load(Ordering::Relaxed) && last_mouse_check.elapsed() > Duration::from_millis(100) {
                last_mouse_check = Instant::now();
                if let Some((x, y)) = mouse_location() {
                    let k = (x as i64, y as i64);
                    if last_mouse != Some(k) {
                        last_mouse = Some(k);
                        if let Some(n) = element_at(x, y) {
                            use speechyaap_core::model::Accessible;
                            let key = n.key();
                            if key != last_mouse_key {
                                last_mouse_key = key;
                                let _ = sink.send(AppEvent::MouseOver(Arc::new(n)));
                            }
                        }
                    }
                }
            }
        }
    })?;
    Ok(())
}

extern "C" {
    fn kill(pid: i32, sig: i32) -> i32;
}

unsafe fn libc_kill0(pid: i32) -> bool {
    kill(pid, 0) == 0
}

pub fn mouse_location() -> Option<(f64, f64)> {
    unsafe {
        let e = CGEventCreate(std::ptr::null());
        if e.is_null() {
            return None;
        }
        let p = CGEventGetLocation(e);
        CFRelease(e as CFTypeRef);
        Some((p.x, p.y))
    }
}

pub fn element_at(x: f64, y: f64) -> Option<MacNode> {
    let sw = system_wide();
    let mut out: AXUIElementRef = std::ptr::null();
    unsafe {
        if AXUIElementCopyElementAtPosition(sw.el.0, x as f32, y as f32, &mut out) == kAXErrorSuccess {
            CF::owned(out).map(|el| MacNode { el })
        } else {
            None
        }
    }
}

#[cfg(test)]
mod banner_tests {
    use super::*;

    #[test]
    fn walk_due_on_change_or_age() {
        let s = [1u64, 2, 3];
        let fresh = Duration::from_secs(1);
        assert!(banner_walk_due(None, &s, fresh));
        assert!(!banner_walk_due(Some(&s), &s, fresh));
        assert!(banner_walk_due(Some(&[1, 2]), &s, fresh));
        assert!(banner_walk_due(Some(&s), &s, Duration::from_secs(10)));
    }
}
