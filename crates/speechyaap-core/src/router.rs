//! Synchronous key routing.
//!
//! Platform keyboard hooks call [`InputRouter::handle`] for every key event
//! and must honour the returned [`Decision`] *before* returning from the hook,
//! because only the hook can swallow a key. The router therefore never blocks:
//! it takes one short-lived lock and pushes work onto the event channel.

use crate::sync::LockExt;
use crate::commands::Command;
use crate::events::{AppEvent, EventSink};
use crate::keymap::{is_bare_modifier_gesture, KeyMap};
use crate::keys::{Gesture, Key, KeyEvent, Mods};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Pass,
    Swallow,
    /// Swallow, and the platform should toggle the real CapsLock state
    /// (double-tap of the Speechyaap key, like NVDA's double-tap of Insert).
    SwallowAndToggleCapsLock,
}

#[derive(Debug, Clone)]
pub struct RouterConfig {
    /// Physical keys acting as the Speechyaap modifier.
    pub speechyaap_keys: Vec<Key>,
    /// macOS: treat Control+Option as the Speechyaap modifier (VoiceOver style).
    pub ctrl_alt_is_speechyaap: bool,
    pub multi_press_window: Duration,
}

impl Default for RouterConfig {
    fn default() -> Self {
        RouterConfig {
            speechyaap_keys: vec![Key::CapsLock, Key::Insert, Key::NumpadDelete],
            ctrl_alt_is_speechyaap: cfg!(target_os = "macos"),
            multi_press_window: Duration::from_millis(500),
        }
    }
}

#[derive(Debug)]
struct State {
    speechyaap_keys_down: Vec<Key>,
    speechyaap_used: bool,
    speechyaap_last_tap: Option<(Key, Instant)>,
    last_gesture: Option<(Gesture, Instant)>,
    repeat: u32,
    pass_next: bool,
    /// A bare modifier pressed with nothing else yet.
    lone_modifier: Option<Key>,
    /// Keys we swallowed on key-down; their key-up must be swallowed too.
    swallowed: HashMap<Key, Gesture>,
    passed_through: Option<Key>,
}

pub struct InputRouter {
    pub keymap: Mutex<KeyMap>,
    pub config: RouterConfig,
    pub browse_mode: AtomicBool,
    pub letter_navigation: AtomicBool,
    pub input_help: AtomicBool,
    /// Speechyaap's menu or a Speechyaap list is open: every key goes to it.
    pub capture: AtomicBool,
    /// Focus is inside a document (browse or focus mode).
    pub in_document: AtomicBool,
    /// The browse cursor is on a text field: typing goes into it.
    pub on_field: AtomicBool,
    /// Escape can return from a control to a readable document or an explicit explore session.
    pub escape_to_browse: AtomicBool,
    /// Focus is on a file manager's item list (not renaming).
    pub file_manager: AtomicBool,
    /// A native popup menu owns arrow keys, Enter, Escape and character search.
    pub native_menu: AtomicBool,
    /// Sleep mode for the foreground app: every key but the toggle passes.
    pub sleeping: AtomicBool,
    /// Focus is in a table cell (outside browse mode).
    pub in_table: AtomicBool,
    /// Focus is in multi-line text.
    pub in_text: AtomicBool,
    /// The magnifier is on.
    pub magnifier: AtomicBool,
    /// Explore mode (browse mode over an application window).
    pub exploring: AtomicBool,
    /// The user moved Speechyaap's navigator onto an object the app's focus is
    /// not on: Enter activates that object (VoiceOver-style), until the
    /// app's focus moves or the user types.
    pub nav_pending: AtomicBool,
    /// Add-on gestures → add-on command index.
    pub addon_keys: Mutex<std::collections::HashMap<Gesture, usize>>,
    pub sink: Mutex<EventSink>,
    /// Milliseconds since `epoch` when the main loop began its current unit of
    /// work (+1 so 0 means idle). A stuck loop fails the keyboard open.
    pub busy_since: AtomicU64,
    epoch: Instant,
    /// The event receiver is gone: nobody will act on commands.
    sink_dead: AtomicBool,
    stall_logged: AtomicBool,
    state: Mutex<State>,
}

impl InputRouter {
    pub fn new(keymap: KeyMap, config: RouterConfig, sink: EventSink) -> Self {
        InputRouter {
            keymap: Mutex::new(keymap),
            config,
            browse_mode: AtomicBool::new(false),
            letter_navigation: AtomicBool::new(true),
            input_help: AtomicBool::new(false),
            capture: AtomicBool::new(false),
            in_document: AtomicBool::new(false),
            on_field: AtomicBool::new(false),
            escape_to_browse: AtomicBool::new(false),
            file_manager: AtomicBool::new(false),
            native_menu: AtomicBool::new(false),
            sleeping: AtomicBool::new(false),
            in_table: AtomicBool::new(false),
            in_text: AtomicBool::new(false),
            magnifier: AtomicBool::new(false),
            exploring: AtomicBool::new(false),
            nav_pending: AtomicBool::new(false),
            addon_keys: Mutex::new(Default::default()),
            sink: Mutex::new(sink),
            busy_since: AtomicU64::new(0),
            epoch: Instant::now(),
            sink_dead: AtomicBool::new(false),
            stall_logged: AtomicBool::new(false),
            state: Mutex::new(State {
                speechyaap_keys_down: Vec::new(),
                speechyaap_used: false,
                speechyaap_last_tap: None,
                last_gesture: None,
                repeat: 0,
                pass_next: false,
                lone_modifier: None,
                swallowed: HashMap::new(),
                passed_through: None,
            }),
        }
    }

    /// Press and release a whole gesture as a keyboard would (key scripts,
    /// tests). Returns the decision for the main key's key-down.
    pub fn simulate(&self, g: &Gesture) -> Decision {
        let speechyaap = g.mods.has(Mods::SPEECHYAAP);
        let speechyaap_key = self.config.speechyaap_keys.first().copied().unwrap_or(Key::CapsLock);
        if speechyaap {
            self.handle(KeyEvent { key: speechyaap_key, down: true, mods: Mods::NONE, text: None, repeat: false });
        }
        let mods = g.mods.without(Mods::SPEECHYAAP);
        let text = match g.key {
            Key::Char(c) => Some(if mods.has(Mods::SHIFT) { c.to_ascii_uppercase() } else { c }),
            _ => None,
        };
        let d = self.handle(KeyEvent { key: g.key, down: true, mods, text, repeat: false });
        self.handle(KeyEvent { key: g.key, down: false, mods, text: None, repeat: false });
        if speechyaap {
            self.handle(KeyEvent { key: speechyaap_key, down: false, mods: Mods::NONE, text: None, repeat: false });
        }
        d
    }

    /// A native hook that temporarily stopped receiving events may have
    /// missed key releases. Resume with the keyboard in a neutral state.
    pub fn reset_held_keys(&self) {
        let mut st = self.state.lock_ok();
        st.speechyaap_keys_down.clear();
        st.speechyaap_used = false;
        st.speechyaap_last_tap = None;
        st.last_gesture = None;
        st.pass_next = false;
        st.passed_through = None;
        st.lone_modifier = None;
        st.swallowed.clear();
    }

    pub fn set_pass_next(&self) {
        self.state.lock_ok().pass_next = true;
    }

    fn send(&self, ev: AppEvent) {
        if self.sink.lock_ok().send(ev).is_err() {
            self.sink_dead.store(true, Ordering::Relaxed);
        }
    }

    /// The main loop is starting a unit of work.
    pub fn begin_busy(&self) {
        self.busy_since.store(self.epoch.elapsed().as_millis() as u64 + 1, Ordering::Relaxed);
    }

    pub fn end_busy(&self) {
        self.busy_since.store(0, Ordering::Relaxed);
    }

    /// The main loop has been busy longer than `limit`, or is gone.
    pub fn stalled(&self, limit: Duration) -> bool {
        self.sink_dead.load(Ordering::Relaxed) || self.busy_longer_than(limit)
    }

    /// Like `stalled`, ignoring a dead receiver (which is normal at shutdown).
    pub fn busy_longer_than(&self, limit: Duration) -> bool {
        let since = self.busy_since.load(Ordering::Relaxed);
        since != 0 && (self.epoch.elapsed().as_millis() as u64).saturating_sub(since - 1) > limit.as_millis() as u64
    }

    /// Drop held Speechyaap keys the OS reports as released (missed key-up).
    pub fn reconcile_held(&self, is_down: impl Fn(Key) -> bool) {
        let mut st = self.state.lock_ok();
        if st.speechyaap_keys_down.is_empty() && st.swallowed.is_empty() {
            return;
        }
        st.speechyaap_keys_down.retain(|k| is_down(*k));
        if st.speechyaap_keys_down.is_empty() {
            st.speechyaap_used = false;
        }
        st.swallowed.retain(|k, _| is_down(*k));
    }

    pub fn has_held_keys(&self) -> bool {
        let st = self.state.lock_ok();
        !st.speechyaap_keys_down.is_empty() || !st.swallowed.is_empty()
    }

    pub fn handle(&self, ev: KeyEvent) -> Decision {
        if self.stalled(Duration::from_secs(3)) {
            if !self.stall_logged.swap(true, Ordering::Relaxed) {
                log::warn!("main loop stalled; passing all keys through");
            }
            self.reset_held_keys();
            return Decision::Pass;
        }
        self.stall_logged.store(false, Ordering::Relaxed);
        let mut st = self.state.lock_ok();
        let is_speechyaap_key = self.config.speechyaap_keys.contains(&ev.key);

        // --- The Speechyaap modifier itself.
        if is_speechyaap_key {
            if ev.down {
                if !st.speechyaap_keys_down.contains(&ev.key) {
                    st.speechyaap_used = !st.speechyaap_keys_down.is_empty() || ev.mods != Mods::NONE;
                    st.speechyaap_keys_down.push(ev.key);
                }
                st.lone_modifier = None;
                return Decision::Swallow;
            }
            let Some(i) = st.speechyaap_keys_down.iter().position(|key| *key == ev.key) else {
                return Decision::Swallow;
            };
            st.speechyaap_keys_down.swap_remove(i);
            if st.speechyaap_keys_down.is_empty() && !st.speechyaap_used {
                let now = Instant::now();
                let double = st.speechyaap_last_tap.is_some_and(|(k, t)| k == ev.key && now - t < self.config.multi_press_window);
                st.speechyaap_last_tap = if double { None } else { Some((ev.key, now)) };
                if double {
                    return if ev.key == Key::CapsLock { Decision::SwallowAndToggleCapsLock } else { Decision::Pass };
                }
            }
            return Decision::Swallow;
        }

        let speechyaap_down = !st.speechyaap_keys_down.is_empty();
        // --- Key-up: swallow if the matching key-down was swallowed; detect
        // bare-modifier gestures (control alone = stop speech).
        if !ev.down {
            if st.passed_through == Some(ev.key) {
                st.passed_through = None;
            }
            if st.swallowed.remove(&ev.key).is_some() {
                return Decision::Swallow;
            }
            if ev.key.is_modifier() && st.lone_modifier == Some(ev.key) && !speechyaap_down && !self.sleeping.load(Ordering::Relaxed) {
                st.lone_modifier = None;
                let g = Gesture::new(Mods::NONE, ev.key);
                let cmd = self.keymap.lock_ok().lookup(&g, false);
                if let Some(cmd) = cmd {
                    drop(st);
                    self.send(AppEvent::Command { cmd, repeat: 0 });
                }
            }
            return Decision::Pass;
        }

        // --- Key-down.
        st.speechyaap_last_tap = None;
        if speechyaap_down {
            st.speechyaap_used = true;
        }
        if ev.key.is_modifier() {
            if !ev.repeat {
                // Platforms may or may not include the key's own flag on its key-down.
                let own = match ev.key {
                    Key::Control => Mods::CTRL,
                    Key::Shift => Mods::SHIFT,
                    Key::Alt => Mods::ALT,
                    Key::Meta => Mods::META,
                    _ => Mods::NONE,
                };
                st.lone_modifier = if !speechyaap_down && ev.mods.without(own) == Mods::NONE { Some(ev.key) } else { None };
            }
            return Decision::Pass;
        }
        st.lone_modifier = None;
        self.send(AppEvent::KeyActivity);
        if ev.repeat && st.passed_through == Some(ev.key) {
            return Decision::Pass;
        }
        if !ev.repeat {
            // A fresh press also recovers from a key-up the hook missed.
            st.swallowed.remove(&ev.key);
            if st.passed_through == Some(ev.key) {
                st.passed_through = None;
            }
        }

        let raw = Gesture::new(ev.mods, ev.key);
        let mut mods = ev.mods;
        if speechyaap_down {
            mods = mods.with(Mods::SPEECHYAAP);
        } else if self.config.ctrl_alt_is_speechyaap && mods.has(Mods::CTRL) && mods.has(Mods::ALT) {
            // macOS VoiceOver-style chord. Control+Option+Command maps to speechyaap+control.
            mods = mods.without(Mods::CTRL).without(Mods::ALT).with(Mods::SPEECHYAAP);
            if mods.has(Mods::META) {
                mods = mods.without(Mods::META).with(Mods::CTRL);
            }
        }
        let gesture = Gesture::new(mods, ev.key);

        if ev.repeat && st.swallowed.get(&ev.key).is_some_and(|initial| *initial != gesture) {
            // Releasing a modifier first must not turn a held command key
            // into typing or a different navigation command.
            return Decision::Swallow;
        }

        if self.sleeping.load(Ordering::Relaxed) && !self.capture.load(Ordering::Relaxed) {
            // Sleep mode (NVDA's appModule sleepMode): only the toggle works.
            if self.keymap.lock_ok().lookup(&gesture, false) == Some(Command::SleepMode) {
                st.swallowed.insert(ev.key, gesture);
                drop(st);
                self.send(AppEvent::Command { cmd: Command::SleepMode, repeat: 0 });
                return Decision::Swallow;
            }
            if mods.has(Mods::SPEECHYAAP) {
                st.swallowed.insert(ev.key, gesture);
                return Decision::Swallow;
            }
            return Decision::Pass;
        }

        if self.capture.load(Ordering::Relaxed) {
            st.swallowed.insert(ev.key, gesture);
            drop(st);
            self.send(AppEvent::CapturedKey(gesture));
            return Decision::Swallow;
        }

        if st.pass_next && !ev.repeat {
            st.pass_next = false;
            st.passed_through = Some(ev.key);
            return Decision::Pass;
        }

        let native_menu = self.native_menu.load(Ordering::Relaxed);
        let browse = !native_menu && self.browse_mode.load(Ordering::Relaxed);
        let character = matches!(ev.key, Key::Char(_)) && mods.without(Mods::SHIFT) == Mods::NONE;
        let typing_in_field = browse && self.on_field.load(Ordering::Relaxed) && (character || (ev.key == Key::Space && mods == Mods::NONE)) && !speechyaap_down;
        let browse_binding = browse && !typing_in_field && (!character || self.letter_navigation.load(Ordering::Relaxed));
        // Browse-mode chords win over the macOS Control+Option Speechyaap alias,
        // so control+alt+arrows navigate tables on every system.
        let browse_raw = if browse_binding && !speechyaap_down { self.keymap.lock_ok().lookup_browse(&raw) } else { None };
        let files = if !native_menu && !browse && self.file_manager.load(Ordering::Relaxed) { self.keymap.lock_ok().lookup_files(&gesture) } else { None };
        // Context keys: table cells (raw keys, so macOS control+option+arrows
        // move between cells), multi-line text, and the magnifier.
        let context = {
            let km = self.keymap.lock_ok();
            let context_gesture = if speechyaap_down { &gesture } else { &raw };
            let table = (!native_menu && !browse && self.in_table.load(Ordering::Relaxed)).then(|| km.lookup_table(context_gesture)).flatten();
            let text = (!native_menu && !browse && self.in_text.load(Ordering::Relaxed)).then(|| km.lookup_text(context_gesture)).flatten();
            let mag = self.magnifier.load(Ordering::Relaxed).then(|| km.lookup_magnifier(&gesture)).flatten();
            let explore = (browse && self.exploring.load(Ordering::Relaxed)).then(|| km.lookup_explore(&gesture)).flatten();
            table.or(text).or(mag).or(explore)
        };
        let addon = self.addon_keys.lock_ok().get(&gesture).copied();
        if let Some(i) = addon.filter(|_| !self.input_help.load(Ordering::Relaxed)) {
            st.swallowed.insert(ev.key, gesture);
            drop(st);
            self.send(AppEvent::Addon(i));
            return Decision::Swallow;
        }
        let nav_enter = (!native_menu && !browse && matches!(ev.key, Key::Enter | Key::NumpadEnter) && mods == Mods::NONE && self.nav_pending.swap(false, Ordering::Relaxed))
            .then_some(Command::Activate);
        let mut cmd = nav_enter.or(browse_raw).or(context).or(files).or_else(|| self.keymap.lock_ok().lookup(&gesture, browse_binding));
        if cmd.is_none() && !native_menu && !browse && self.escape_to_browse.load(Ordering::Relaxed) {
            cmd = self.keymap.lock_ok().lookup_doc_focus(&gesture);
        }

        if self.input_help.load(Ordering::Relaxed) {
            // Input help: describe everything, run only the toggle itself.
            st.swallowed.insert(ev.key, gesture);
            drop(st);
            if cmd == Some(Command::InputHelp) {
                self.send(AppEvent::Command { cmd: Command::InputHelp, repeat: 0 });
            } else {
                self.send(AppEvent::InputHelp { gesture, cmd });
            }
            return Decision::Swallow;
        }

        match cmd {
            Some(cmd) => {
                let now = Instant::now();
                let repeat = match st.last_gesture {
                    Some((g, t)) if g == gesture && now - t < self.config.multi_press_window => st.repeat + 1,
                    _ => 0,
                };
                if !ev.repeat {
                    st.repeat = repeat;
                    st.last_gesture = Some((gesture, now));
                }
                st.swallowed.insert(ev.key, gesture);
                drop(st);
                if !is_bare_modifier_gesture(&gesture) {
                    self.send(AppEvent::Command { cmd, repeat: if ev.repeat { 0 } else { repeat } });
                }
                Decision::Swallow
            }
            None if ev.repeat && st.swallowed.contains_key(&ev.key) => Decision::Swallow,
            None if mods.has(Mods::SPEECHYAAP) => {
                // Unbound speechyaap chords never leak into the application.
                st.swallowed.insert(ev.key, gesture);
                Decision::Swallow
            }
            None if typing_in_field => {
                // Typing on a text field read in browse mode: Speechyaap puts
                // the app's focus there and types the character, so there is
                // no mode to switch by hand.
                let c = if ev.key == Key::Space { Some(' ') } else { ev.text };
                st.swallowed.insert(ev.key, gesture);
                drop(st);
                if let Some(c) = c {
                    self.send(AppEvent::TypeInField(c));
                }
                Decision::Swallow
            }
            None if browse_binding && character => {
                // Browse mode: letters are navigation, never typing (NVDA).
                st.swallowed.insert(ev.key, gesture);
                Decision::Swallow
            }
            None => {
                drop(st);
                if !matches!(ev.key, Key::Enter | Key::NumpadEnter) {
                    self.nav_pending.store(false, Ordering::Relaxed);
                }
                let typed = ev.text.filter(|c| !c.is_control() && !mods.has(Mods::CTRL) && !mods.has(Mods::META));
                if let Some(c) = typed {
                    self.send(AppEvent::TypedChar(c));
                } else if ev.key == Key::Space && mods == Mods::NONE {
                    self.send(AppEvent::TypedChar(' '));
                }
                self.send(AppEvent::KeyPassed(gesture));
                Decision::Pass
            }
        }
    }
}

/// True when the input desktop is the normal one (`None` = could not be
/// opened, i.e. a secure desktop such as UAC or the lock screen).
pub fn desktop_is_default(name: Option<&str>) -> bool {
    name.is_some_and(|n| n.eq_ignore_ascii_case("Default"))
}

/// Key releases on the secure desktop never reach the hook, so reset held
/// keys when the input desktop returns to the default one.
pub fn should_reset_after_desktop(prev_default: bool, now_default: bool) -> bool {
    !prev_default && now_default
}

/// A WH_KEYBOARD_LL hook that Windows silently removed (callback timeout)
/// stops seeing input while the system last-input time keeps advancing.
/// Tick arithmetic wraps; a hook tick newer than the input tick is not dead.
pub fn hook_looks_dead(last_input_tick: u32, last_hook_tick: u32) -> bool {
    let lag = last_input_tick.wrapping_sub(last_hook_tick);
    lag > 1000 && lag < u32::MAX / 2
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn ke(key: Key, down: bool, mods: Mods) -> KeyEvent {
        KeyEvent { key, down, mods, text: None, repeat: false }
    }

    fn router() -> (InputRouter, mpsc::Receiver<AppEvent>) {
        let (tx, rx) = mpsc::channel();
        let cfg = RouterConfig { ctrl_alt_is_speechyaap: true, ..Default::default() };
        (InputRouter::new(KeyMap::defaults(), cfg, tx), rx)
    }

    #[test]
    fn physical_speechyaap_commands_survive_context_bindings() {
        let (r, rx) = router();
        r.in_text.store(true, Ordering::Relaxed);
        r.simulate(&"speechyaap+j".parse().unwrap());
        r.simulate(&"speechyaap+shift+j".parse().unwrap());
        assert_eq!(commands(&rx), vec![(Command::NextSentence, 0), (Command::PrevSentence, 0)]);
        r.in_table.store(true, Ordering::Relaxed);
        r.simulate(&"control+alt+rightArrow".parse().unwrap());
        r.simulate(&"speechyaap+control+alt+rightArrow".parse().unwrap());
        assert_eq!(commands(&rx), vec![(Command::CellRight, 0), (Command::SayAllRow, 0)]);
        r.browse_mode.store(true, Ordering::Relaxed);
        r.exploring.store(true, Ordering::Relaxed);
        r.simulate(&"speechyaap+tab".parse().unwrap());
        assert_eq!(commands(&rx), vec![(Command::CurrentFocus, 0)]);
    }

    #[test]
    fn held_navigation_key_keeps_its_owner_until_release() {
        let (r, rx) = router();
        let h = ke(Key::Char('h'), true, Mods::NONE);
        r.browse_mode.store(true, Ordering::Relaxed);
        r.handle(ke(Key::CapsLock, true, Mods::NONE));
        r.handle(h);
        r.handle(ke(Key::CapsLock, false, Mods::NONE));
        let repeat = KeyEvent { repeat: true, ..h };
        assert_eq!(r.handle(repeat), Decision::Swallow);
        assert_eq!(commands(&rx), vec![(Command::HistoryPrev, 0)]);
        assert_eq!(r.handle(KeyEvent { down: false, ..h }), Decision::Swallow);
        r.set_pass_next();
        assert_eq!(r.handle(h), Decision::Pass);
        assert_eq!(r.handle(repeat), Decision::Pass);
        assert_eq!(r.handle(KeyEvent { down: false, ..h }), Decision::Pass);
        assert!(commands(&rx).is_empty());
        assert_eq!(r.handle(h), Decision::Swallow);
        assert_eq!(commands(&rx), vec![(Command::NextHeading, 0)]);
    }

    #[test]
    fn sleep_mode_passes_everything_but_its_toggle() {
        let (r, rx) = router();
        r.sleeping.store(true, Ordering::Relaxed);
        assert_eq!(r.simulate(&"control".parse().unwrap()), Decision::Pass);
        assert_eq!(r.simulate(&"h".parse().unwrap()), Decision::Pass);
        assert_eq!(r.simulate(&"speechyaap+t".parse().unwrap()), Decision::Swallow);
        assert!(commands(&rx).is_empty(), "no command may run while asleep");
        r.simulate(&"speechyaap+shift+z".parse().unwrap());
        assert_eq!(commands(&rx), vec![(Command::SleepMode, 0)]);
    }

    fn commands(rx: &mpsc::Receiver<AppEvent>) -> Vec<(Command, u32)> {
        rx.try_iter()
            .filter_map(|e| match e {
                AppEvent::Command { cmd, repeat } => Some((cmd, repeat)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn capslock_chord_runs_command_and_swallows() {
        let (r, rx) = router();
        assert_eq!(r.handle(ke(Key::CapsLock, true, Mods::NONE)), Decision::Swallow);
        assert_eq!(r.handle(ke(Key::F(12), true, Mods::NONE)), Decision::Swallow);
        assert_eq!(r.handle(ke(Key::F(12), false, Mods::NONE)), Decision::Swallow);
        assert_eq!(r.handle(ke(Key::CapsLock, false, Mods::NONE)), Decision::Swallow);
        assert_eq!(commands(&rx), vec![(Command::DateTime, 0)]);
    }

    #[test]
    fn same_chord_on_every_speechyaap_key() {
        for lk in [Key::CapsLock, Key::Insert] {
            let (r, rx) = router();
            r.handle(ke(lk, true, Mods::NONE));
            r.handle(ke(Key::Char('t'), true, Mods::NONE));
            r.handle(ke(lk, false, Mods::NONE));
            assert_eq!(commands(&rx), vec![(Command::Title, 0)]);
        }
        // macOS Control+Option chord.
        let (r, rx) = router();
        assert_eq!(r.handle(ke(Key::Char('t'), true, Mods::CTRL | Mods::ALT)), Decision::Swallow);
        assert_eq!(commands(&rx), vec![(Command::Title, 0)]);
    }

    #[test]
    fn double_press_counts_repeats() {
        let (r, rx) = router();
        r.handle(ke(Key::CapsLock, true, Mods::NONE));
        r.handle(ke(Key::F(12), true, Mods::NONE));
        r.handle(ke(Key::F(12), false, Mods::NONE));
        r.handle(ke(Key::F(12), true, Mods::NONE));
        r.handle(ke(Key::F(12), false, Mods::NONE));
        assert_eq!(commands(&rx), vec![(Command::DateTime, 0), (Command::DateTime, 1)]);
    }

    #[test]
    fn releasing_one_speechyaap_key_keeps_the_other_active() {
        let (r, rx) = router();
        r.handle(ke(Key::CapsLock, true, Mods::NONE));
        r.handle(ke(Key::Insert, true, Mods::NONE));
        r.handle(ke(Key::CapsLock, false, Mods::NONE));
        assert_eq!(r.handle(ke(Key::Tab, true, Mods::NONE)), Decision::Swallow);
        assert_eq!(commands(&rx), vec![(Command::CurrentFocus, 0)]);
        r.reset_held_keys();
        assert_eq!(r.handle(ke(Key::Tab, true, Mods::NONE)), Decision::Pass);
    }

    #[test]
    fn double_tap_capslock_toggles_real_capslock() {
        let (r, _rx) = router();
        r.handle(ke(Key::CapsLock, true, Mods::NONE));
        assert_eq!(r.handle(ke(Key::CapsLock, false, Mods::NONE)), Decision::Swallow);
        r.handle(ke(Key::CapsLock, true, Mods::NONE));
        assert_eq!(r.handle(ke(Key::CapsLock, false, Mods::NONE)), Decision::SwallowAndToggleCapsLock);
    }

    #[test]
    fn ordinary_keys_pass_and_echo() {
        let (r, rx) = router();
        let mut e = ke(Key::Char('a'), true, Mods::NONE);
        e.text = Some('a');
        assert_eq!(r.handle(e), Decision::Pass);
        let evs: Vec<_> = rx.try_iter().collect();
        assert!(evs.iter().any(|e| matches!(e, AppEvent::TypedChar('a'))));
        // control+c is passed and is not echoed as a typed char.
        let (r, rx) = router();
        let mut e = ke(Key::Char('c'), true, Mods::CTRL);
        e.text = Some('c');
        assert_eq!(r.handle(e), Decision::Pass);
        assert!(!rx.try_iter().any(|e| matches!(e, AppEvent::TypedChar(_))));
    }

    #[test]
    fn browse_mode_quick_nav_only_when_enabled() {
        let (r, rx) = router();
        assert_eq!(r.handle(ke(Key::Char('h'), true, Mods::NONE)), Decision::Pass);
        r.browse_mode.store(true, Ordering::Relaxed);
        assert_eq!(r.handle(ke(Key::Char('h'), true, Mods::NONE)), Decision::Swallow);
        assert_eq!(commands(&rx), vec![(Command::NextHeading, 0)]);
    }

    #[test]
    fn lone_control_stops_speech_but_control_c_does_not() {
        let (r, rx) = router();
        r.handle(ke(Key::Control, true, Mods::NONE));
        r.handle(ke(Key::Control, false, Mods::CTRL));
        assert_eq!(commands(&rx), vec![(Command::StopSpeech, 0)]);
        r.handle(ke(Key::Control, true, Mods::NONE));
        r.handle(ke(Key::Char('c'), true, Mods::CTRL));
        r.handle(ke(Key::Control, false, Mods::CTRL));
        assert_eq!(commands(&rx), vec![]);
    }

    #[test]
    fn input_help_describes_instead_of_running() {
        let (r, rx) = router();
        r.input_help.store(true, Ordering::Relaxed);
        r.handle(ke(Key::CapsLock, true, Mods::NONE));
        r.handle(ke(Key::Char('q'), true, Mods::NONE));
        let evs: Vec<_> = rx.try_iter().collect();
        assert!(evs.iter().any(|e| matches!(e, AppEvent::InputHelp { cmd: Some(Command::Quit), .. })));
        assert!(!evs.iter().any(|e| matches!(e, AppEvent::Command { .. })));
    }

    #[test]
    fn unbound_speechyaap_chord_is_swallowed() {
        let (r, _rx) = router();
        r.handle(ke(Key::CapsLock, true, Mods::NONE));
        assert_eq!(r.handle(ke(Key::Char('z'), true, Mods::NONE)), Decision::Swallow);
    }

    #[test]
    fn stalled_router_passes_everything() {
        let (mut r, _rx) = router();
        r.handle(ke(Key::CapsLock, true, Mods::NONE));
        r.epoch = Instant::now() - Duration::from_secs(10);
        r.busy_since.store(1, Ordering::Relaxed);
        assert!(r.stalled(Duration::from_secs(5)));
        assert_eq!(r.handle(ke(Key::Char('h'), true, Mods::NONE)), Decision::Pass);
        assert_eq!(r.handle(ke(Key::CapsLock, true, Mods::NONE)), Decision::Pass);
        assert!(!r.has_held_keys());
    }

    #[test]
    fn begin_end_busy_and_normal_state() {
        let (r, _rx) = router();
        assert!(!r.stalled(Duration::ZERO));
        r.begin_busy();
        assert!(!r.stalled(Duration::from_secs(3)));
        assert_ne!(r.handle(ke(Key::CapsLock, true, Mods::NONE)), Decision::Pass);
        r.end_busy();
        assert!(!r.stalled(Duration::ZERO));
    }

    #[test]
    fn dropped_receiver_fails_open() {
        let (r, rx) = router();
        drop(rx);
        // First chord notices the dead receiver; afterwards keys pass.
        r.handle(ke(Key::CapsLock, true, Mods::NONE));
        r.handle(ke(Key::Char('t'), true, Mods::NONE));
        assert!(r.stalled(Duration::from_secs(3)));
        assert_eq!(r.handle(ke(Key::Char('t'), true, Mods::NONE)), Decision::Pass);
        assert_eq!(r.handle(ke(Key::CapsLock, true, Mods::NONE)), Decision::Pass);
    }

    #[test]
    fn reconcile_drops_keys_the_os_reports_up() {
        let (r, _rx) = router();
        r.handle(ke(Key::CapsLock, true, Mods::NONE));
        assert!(r.has_held_keys());
        r.reconcile_held(|_| true);
        assert!(r.has_held_keys());
        r.reconcile_held(|_| false);
        assert!(!r.has_held_keys());
        assert_eq!(r.handle(ke(Key::Char('h'), true, Mods::NONE)), Decision::Pass);
    }

    #[test]
    fn desktop_reset_decision() {
        assert!(desktop_is_default(Some("default")));
        assert!(!desktop_is_default(Some("Winlogon")));
        assert!(!desktop_is_default(None));
        assert!(should_reset_after_desktop(false, true));
        assert!(!should_reset_after_desktop(true, true));
        assert!(!should_reset_after_desktop(true, false));
        assert!(!should_reset_after_desktop(false, false));
    }

    #[test]
    fn hook_dead_decision_wraps() {
        assert!(!hook_looks_dead(5000, 5000));
        assert!(!hook_looks_dead(5900, 5000));
        assert!(hook_looks_dead(6100, 5000));
        assert!(!hook_looks_dead(5000, 6000));
        assert!(hook_looks_dead(500, u32::MAX - 1000));
        assert!(!hook_looks_dead(u32::MAX - 10, 500));
    }
}
