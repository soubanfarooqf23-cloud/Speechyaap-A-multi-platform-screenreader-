//! The Speechyaap main loop: consumes [`AppEvent`]s, decides what to say, and runs
//! commands. Single-threaded by design: all state lives here, and slow work
//! (browse buffers, OCR, AI) runs on worker threads that post events back.

mod extra;
mod files;
pub use files::native_file_key;
mod menu;
mod picker;

use speechyaap_core::LockExt;

/// How much the pitch rises (0..100 scale) for a spoken capital letter.
const CAP_PITCH_BOOST: u8 = 25;
use speechyaap_agent::{providers::VisionModel, AgentIo, Band, Scene, SubtitleReader};
use speechyaap_core::braille::{object_region, BrailleHandler, BrailleViewer};
use speechyaap_core::browse::{is_quick_nav, quick_nav_label, BrowseBuffer};
use speechyaap_core::commands::Command;
use speechyaap_core::config::Config;
use speechyaap_core::events::{AppEvent, EventSink, Politeness};
use speechyaap_core::keys::{Gesture, Key, Mods};
use speechyaap_core::model::{Node, NodeInfo, Role, States, TextSnapshot};
use speechyaap_core::platform::{Earcon, MouseButton, Platform, SyntheticInput};
use speechyaap_core::router::InputRouter;
use speechyaap_core::speech::gen::{speak_object, state_change, state_change_for, Reason, SpeechOptions};
use speechyaap_core::speech::symbols::{char_name, phonetic, process, spell, spell_phonetic};
use speechyaap_core::speech::{Priority, SpeechManager, SpeechMode};
use speechyaap_core::text::{ReviewCursor, TextView, Unit};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RingSetting {
    Voice,
    Rate,
    Pitch,
    Volume,
}

const RING: [RingSetting; 4] = [RingSetting::Voice, RingSetting::Rate, RingSetting::Pitch, RingSetting::Volume];

pub struct App {
    pub cfg: Config,
    pub cfg_path: PathBuf,
    pub speech: Arc<SpeechManager>,
    pub platform: Arc<dyn Platform>,
    pub router: Arc<InputRouter>,
    tx: EventSink,

    focus: Option<Node>,
    focus_info: NodeInfo,
    focus_text: Option<TextSnapshot>,
    focus_ancestors: Vec<u64>,
    navigator: Option<Node>,
    review: ReviewCursor,
    app_name: String,
    last_foreground: Option<Instant>,
    /// What focus last announced, so browsers re-focusing the same page stay quiet.
    last_focus_said: Option<(u64, String, Instant)>,
    /// The last "N headings, N links" summary: Safari can build a new page twice.
    last_page_summary: Option<(String, Instant)>,
    last_key: Option<(Gesture, Instant)>,
    typed_word: String,

    browse: Option<BrowseBuffer>,
    browse_root: Option<Node>,
    browse_building: Option<u64>,
    document_changed_during_build: bool,
    browse_generation: u64,
    focus_mode_forced: bool,
    document_readable: bool,
    focus_needs_keys: bool,

    ring_idx: usize,
    paused: bool,
    curtain: bool,
    braille: Option<BrailleHandler>,
    speech_viewer: Option<std::fs::File>,

    model: Option<Arc<dyn VisionModel>>,
    scene: Arc<Mutex<Option<Scene>>>,
    scene_idx: Option<usize>,
    agent_cancel: Arc<AtomicBool>,
    agent_pending: Arc<Mutex<Option<mpsc::Sender<bool>>>>,
    subtitles: Option<SubtitleReader>,
    subtitle_band: Band,
    pub exit_code: Option<i32>,

    /// Speechyaap's menu, elements list or a help document, while open.
    ui: Option<menu::Ui>,
    /// Settings changed in the menu; saved when it closes.
    cfg_dirty: bool,
    pending_mode: Option<SpeechMode>,
    /// The page in the browse buffer was just loaded (for automatic say-all).
    fresh_page: bool,
    /// macOS Finder: files were "cut" (copied), so paste moves them.
    cut_pending: bool,
    /// Window title before Open / Parent, to detect entering a folder.
    folder_before: Option<(String, Option<PathBuf>, Instant)>,
    window_key: Option<u64>,
    selection_owner: Option<Node>,
    selection_check: Option<Instant>,
    /// When to re-read the focused text field after a key: catches
    /// deletions in apps that send no value or caret event for them.
    edit_check: Option<Instant>,
    /// Terminal output arrives in bursts of redraws: the text before the
    /// burst and when it began. Read once when it settles.
    term_pending: Option<(Option<TextSnapshot>, Instant)>,
    term_check: Option<Instant>,
    /// The front terminal window shows Speechyaap itself.
    own_console: bool,
    /// Auto focus mode: Up/Down in a text field entered from browse mode;
    /// when the caret could not move, the key leaves the field (JAWS).
    edge_check: Option<(Instant, bool, usize)>,
    /// The text field was entered automatically from browse mode.
    auto_field: bool,
    /// Speechyaap itself just focused this object: its focus event is not
    /// read a second time.
    quiet_focus: Option<(u64, Instant)>,
    /// Explore mode started on its own: its first reading stays quiet.
    explore_quiet: bool,
    /// Explore mode was started automatically (a web document inside the
    /// window takes over with its own browse mode).
    explore_auto: bool,
    /// When Speechyaap last moved the app's focus or pressed something:
    /// the app's resulting focus changes do not switch modes.
    own_action_at: Option<Instant>,
    /// The window where the user turned explore mode off: not restarted
    /// automatically there.
    explore_declined: Option<u64>,
    /// The foreground window is a dialog or alert (browsers' own included).
    dialog_window: bool,
    /// Apps whose own "turn on screen reader mode" key was pressed already.
    sr_mode_sent: std::collections::HashSet<String>,
    /// Focus is inside a role="application" region: the app owns every key.
    focus_in_app: bool,
    /// Re-reads of a page that came back (nearly) empty.
    empty_retries: u8,
    /// Native menus open now (submenus last), and the item last read.
    open_menus: Vec<Node>,
    menu_item: Option<u64>,
    menu_check: Option<Instant>,
    /// An arrow key given to the app: (when to look, down?, focus key,
    /// focus value, selected keys) to see whether it did anything.
    dead_check: Option<(Instant, bool, u64, String, Vec<u64>)>,
    /// The activated object before an activation, to see if it did anything.
    activation_before: std::collections::HashMap<u64, NodeInfo>,
    /// Keys whose object changed since its activation (see `note_change`).
    activation_seen: std::collections::HashSet<u64>,
    /// When a name or value change of an object was last spoken (1 per second).
    change_spoken: std::collections::HashMap<u64, Instant>,
    /// The object the user is working with (browse cursor, navigator, last
    /// activation) and what it looked like, so its changes are spoken even
    /// when the app focus is elsewhere.
    watched: Option<(Node, NodeInfo)>,
    /// The last live region or notification text spoken, and when.
    last_announcement: Option<(String, Instant)>,
    /// When a toggle outside the cursor was last announced (see `sync_browse_item`).
    background_toggle_at: Option<Instant>,
    /// Progress bars announced: key -> (10% bucket, when).
    progress: std::collections::HashMap<u64, (i32, Instant)>,
    last_selection: Option<(u64, Vec<u64>)>,
    /// When Speechyaap last sent an app a translated shortcut.
    injected_at: Option<Instant>,
    /// Last key press, for the latency log (SPEECHYAAP_LATENCY=1).
    key_at: Option<Instant>,
    /// Explore mode: browse mode over a whole app window (any app).
    explore: bool,
    /// The user explicitly enabled navigation for this document.
    browse_requested: bool,
    /// When the browse buffer was last built (stale buffers are refreshed).
    built_at: Option<Instant>,
    /// A quick-nav command to run again once the page has been re-read.
    retry_cmd: Option<Command>,
    /// Applications in sleep mode (this session only, as in NVDA).
    sleep_apps: std::collections::HashSet<String>,
    /// The last Find text, for find next / previous.
    find_text: String,
    /// Tables, magnifier, audio, braille keys, add-ons, app helpers.
    x: extra::State,
}

impl App {
    pub fn new(cfg: Config, cfg_path: PathBuf, speech: Arc<SpeechManager>, platform: Arc<dyn Platform>, router: Arc<InputRouter>, tx: EventSink) -> Self {
        let model = speechyaap_agent::providers::from_config(&cfg.agent).map(Arc::from);
        let braille = match cfg.braille.display.as_str() {
            "viewer" => Some(BrailleHandler::new(Box::new(BrailleViewer { cells: cfg.braille.cells, last: String::new() }))),
            "brlapi" => match speechyaap_platform::brlapi::BrlApi::connect(&std::env::var("BRLAPI_HOST").unwrap_or_else(|_| "127.0.0.1".into())) {
                Ok(b) => {
                    let keys_tx = tx.clone();
                    if let Err(e) = b.spawn_key_reader(move |k| {
                        let _ = keys_tx.send(AppEvent::BrailleKey(k));
                    }) {
                        log::warn!("braille keys unavailable: {e}");
                    }
                    Some(BrailleHandler::new(Box::new(b)))
                }
                Err(e) => {
                    log::warn!("{e}");
                    None
                }
            },
            _ => None,
        };
        let mut app = App {
            cfg,
            cfg_path,
            speech,
            platform,
            router,
            tx,
            focus: None,
            focus_info: NodeInfo::default(),
            focus_text: None,
            focus_ancestors: vec![],
            navigator: None,
            review: ReviewCursor::default(),
            app_name: String::new(),
            last_foreground: None,
            last_focus_said: None,
            last_page_summary: None,
            last_key: None,
            typed_word: String::new(),
            browse: None,
            browse_root: None,
            browse_building: None,
            document_changed_during_build: false,
            browse_generation: 0,
            focus_mode_forced: false,
            document_readable: false,
            focus_needs_keys: false,
            ring_idx: 1,
            paused: false,
            curtain: false,
            braille,
            speech_viewer: None,
            model,
            scene: Arc::new(Mutex::new(None)),
            scene_idx: None,
            agent_cancel: Arc::new(AtomicBool::new(false)),
            agent_pending: Arc::new(Mutex::new(None)),
            subtitles: None,
            subtitle_band: Band::BottomThird,
            exit_code: None,
            ui: None,
            cfg_dirty: false,
            pending_mode: None,
            fresh_page: false,
            cut_pending: false,
            folder_before: None,
            window_key: None,
            selection_owner: None,
            selection_check: None,
            edit_check: None,
            term_pending: None,
            term_check: None,
            own_console: false,
            edge_check: None,
            auto_field: false,
            quiet_focus: None,
            explore_quiet: false,
            explore_auto: false,
            own_action_at: None,
            explore_declined: None,
            dialog_window: false,
            sr_mode_sent: Default::default(),
            focus_in_app: false,
            empty_retries: 0,
            open_menus: vec![],
            menu_item: None,
            menu_check: None,
            dead_check: None,
            activation_before: Default::default(),
            activation_seen: Default::default(),
            change_spoken: Default::default(),
            watched: None,
            last_announcement: None,
            background_toggle_at: None,
            progress: Default::default(),
            last_selection: None,
            injected_at: None,
            key_at: None,
            explore: false,
            sleep_apps: Default::default(),
            find_text: String::new(),
            browse_requested: false,
            built_at: None,
            retry_cmd: None,
            x: Default::default(),
        };
        app.extra_init();
        app
    }

    pub fn browse_title(&self) -> String {
        self.browse.as_ref().map(|b| b.title.clone()).unwrap_or_default()
    }

    fn opts(&self) -> SpeechOptions {
        SpeechOptions {
            symbol_level: self.cfg.speech.symbol_level,
            report_position: self.cfg.speech.report_position,
            report_description: self.cfg.speech.report_description,
            report_shortcut: self.cfg.speech.report_shortcut,
        }
    }

    // --- speech helpers -------------------------------------------------

    fn say(&mut self, text: impl Into<String>) {
        let t = self.cfg.apply_dictionary(&text.into());
        self.viewer(&t);
        self.latency_note();
        self.speech.speak(t, Priority::Normal);
    }
    fn latency_note(&mut self) {
        if let Some(t) = self.key_at.take() {
            if latency_logging() {
                log::info!("latency: key to speech {:.1} ms", t.elapsed().as_secs_f64() * 1000.0);
            }
        }
    }
    fn say_now(&mut self, text: impl Into<String>) {
        self.latency_note();
        let t = self.cfg.apply_dictionary(&text.into());
        self.viewer(&t);
        self.speech.speak_interrupt(t);
    }
    /// Explicit query from the user: spoken even in on-demand mode.
    fn answer(&mut self, text: impl Into<String>) {
        let t = self.cfg.apply_dictionary(&text.into());
        self.viewer(&t);
        self.speech.speak_on_demand(t);
    }
    pub fn sound(&self, e: Earcon) {
        if self.cfg.general.sounds {
            self.platform.play(e);
        }
    }
    fn toggle_sound(&self, on: bool) {
        self.sound(if on { Earcon::ToggleOn } else { Earcon::ToggleOff });
    }
    fn viewer(&mut self, t: &str) {
        if let Some(f) = self.speech_viewer.as_mut() {
            use std::io::Write;
            let _ = writeln!(f, "{t}");
        }
        // Braille "display speech output" mode.
        if self.cfg.braille.show_speech {
            if let Some(b) = self.braille.as_mut() {
                b.show(t, None);
            }
        }
    }
    fn braille_show(&mut self, text: &str, cursor: Option<usize>) {
        if self.cfg.braille.show_speech {
            return;
        }
        if let Some(b) = self.braille.as_mut() {
            b.show(text, cursor);
        }
    }
    fn say_char(&mut self, c: char) {
        let name = char_name(c);
        match self.cap_pitch(c) {
            Some(p) => {
                let t = self.cfg.apply_dictionary(&name);
                self.viewer(&t);
                self.speech.cancel();
                self.speech.speak_pitched(t, Priority::Now, 0, true, Some(p));
            }
            None => self.answer(name),
        }
    }
    /// Raised pitch for a spoken capital letter, when enabled.
    fn cap_pitch(&self, c: char) -> Option<u8> {
        (self.cfg.speech.cap_pitch_change && c.is_uppercase()).then(|| self.cfg.speech.pitch.saturating_add(CAP_PITCH_BOOST).min(100))
    }

    // --- main loop ------------------------------------------------------

    pub fn run(&mut self, rx: Receiver<AppEvent>) -> i32 {
        loop {
            let next = [self.selection_check, self.edit_check, self.term_check, self.edge_check.map(|(t, ..)| t), self.menu_check, self.dead_check.as_ref().map(|(t, ..)| *t)].into_iter().flatten().min();
            let ev = if let Some(check) = next {
                if check <= Instant::now() {
                    self.router.begin_busy();
                    self.run_timers();
                    self.router.end_busy();
                    continue;
                }
                match rx.recv_timeout(check.saturating_duration_since(Instant::now())) {
                    Ok(ev) => ev,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return 0,
                }
            } else {
                match rx.recv() {
                    Ok(ev) => ev,
                    Err(_) => return 0,
                }
            };
            let kind = latency_logging().then(|| event_kind(&ev));
            let t0 = Instant::now();
            self.router.begin_busy();
            self.handle(ev);
            self.router.end_busy();
            let dt = t0.elapsed();
            if let Some(kind) = kind {
                log::info!("latency: {kind} handled in {:.1} ms", dt.as_secs_f64() * 1000.0);
            } else if dt > Duration::from_millis(150) {
                log::debug!("slow event handling: {dt:?}");
            }
            if let Some(code) = self.exit_code {
                self.extra_shutdown();
                return code;
            }
        }
    }

    /// Run every pending timer now (self-test).
    pub(crate) fn fire_timers(&mut self) {
        let now = Instant::now();
        for t in [&mut self.selection_check, &mut self.edit_check, &mut self.term_check] {
            if t.is_some() {
                *t = Some(now);
            }
        }
        if let Some((t, ..)) = self.edge_check.as_mut() {
            *t = now;
        }
        self.run_timers();
    }

    fn run_timers(&mut self) {
        let now = Instant::now();
        if self.selection_check.is_some_and(|t| t <= now) {
            self.check_keyboard_selection();
        }
        if self.dead_check.as_ref().is_some_and(|(t, ..)| *t <= now) {
            if let Some((_, down, key, value, sel)) = self.dead_check.take() {
                self.check_dead_arrow(down, key, value, sel);
            }
        }
        if self.menu_check.is_some_and(|t| t <= now) {
            self.menu_check = None;
            self.check_menu();
        }
        if self.edit_check.is_some_and(|t| t <= now) {
            self.edit_check = None;
            self.check_edit();
        }
        if self.term_check.is_some_and(|t| t <= now) {
            self.term_check = None;
            self.flush_terminal();
        }
        if let Some((t, down, caret)) = self.edge_check.filter(|(t, ..)| *t <= now) {
            let _ = t;
            self.edge_check = None;
            self.check_field_edge(down, caret);
        }
    }

    /// Left / Right on a slider or stepper in browse mode change it, without
    /// entering it first (Clock's timer, volume, brightness).
    fn adjust_slider(&mut self, up: bool) -> bool {
        let Some(it) = self.browse.as_ref().and_then(|b| b.current().cloned()) else { return false };
        if !matches!(it.info.role, Role::Slider | Role::SpinButton) {
            return false;
        }
        let Some(node) = it.node else { return false };
        let before = node.info().value;
        let id = if up { "AXIncrement" } else { "AXDecrement" };
        let changed = |n: &Node| {
            // SwiftUI updates the value a moment later.
            for _ in 0..8 {
                std::thread::sleep(Duration::from_millis(40));
                let v = n.info().value;
                if v != before {
                    return Some(v);
                }
            }
            None
        };
        let mut v = if node.actions().iter().any(|(a, _)| a == id) && node.do_action(id) { changed(&node) } else { None };
        if v.is_none() {
            // Not changed by the action: the arrow key itself, with focus there.
            node.set_focus();
            let _ = self.platform.inject(&SyntheticInput::Key(if up { "upArrow".into() } else { "downArrow".into() }));
            v = changed(&node);
        }
        let v = v.unwrap_or(before);
        if let Some(b) = self.browse.as_mut() {
            if let Some(cur) = b.items.get_mut(b.pos) {
                cur.info.value = v.clone();
            }
        }
        self.say_now(if v.is_empty() { "changed".to_string() } else { v });
        true
    }

    /// An arrow the app ignored (lists that do not move, panes with nothing
    /// to select): Speechyaap reads on instead of leaving the user in silence.
    fn check_dead_arrow(&mut self, down: bool, key: u64, value: String, sel: Vec<u64>) {
        if self.router.browse_mode.load(Ordering::Relaxed) || self.ui.is_some() {
            return;
        }
        let focus = self.platform.focused();
        let now_key = focus.as_ref().map(|f| f.key()).unwrap_or(0);
        let now_value = focus.as_ref().map(|f| f.info().value).unwrap_or_default();
        let now_sel: Vec<u64> = self.selection_owner.as_ref().and_then(|o| o.selected_items()).unwrap_or_default().iter().map(|n| n.key()).collect();
        if now_key != key || now_value != value || now_sel != sel {
            return;
        }
        let cmd = if down { Command::BrowseNextLine } else { Command::BrowsePrevLine };
        self.focus_needs_keys = false;
        if self.explore && self.browse.is_some() {
            self.router.browse_mode.store(true, Ordering::Relaxed);
            if let Some(i) = focus.as_ref().and_then(|f| self.browse.as_ref().and_then(|b| b.find_node(f.key()))) {
                if let Some(b) = self.browse.as_mut() {
                    b.pos = i;
                }
            }
            self.run_command(cmd, 0);
        } else if let Some(w) = self.platform.foreground_window() {
            self.start_explore(w, true);
            self.retry_cmd = Some(cmd);
        }
    }

    /// The highlighted item of the innermost open menu, read when it changed.
    fn check_menu(&mut self) {
        for menu in self.open_menus.clone().iter().rev() {
            let items = menu.children();
            let Some((i, item)) = items.iter().enumerate().find(|(_, k)| k.info().states.contains(States::SELECTED)) else { continue };
            if self.menu_item == Some(item.key()) {
                return;
            }
            self.menu_item = Some(item.key());
            let mut info = item.info();
            if info.position.is_none() {
                info.position = Some((i as u32 + 1, items.len() as u32));
            }
            let t = speak_object(&info, Reason::Focus, &self.opts());
            self.say_now(t);
            self.navigator = Some(item.clone());
            return;
        }
    }

    /// Re-read the focused field: speaks a deletion the app did not report.
    fn check_edit(&mut self) {
        let Some(node) = self.focus.clone() else { return };
        if !(self.focus_info.role.is_editable_text() || self.focus_info.states.contains(States::EDITABLE)) {
            return;
        }
        if self.focus_info.role == Role::Terminal {
            // The terminal's own settle timer reads the change (once).
            if self.term_pending.is_none() {
                self.term_pending = Some((self.focus_text.clone(), Instant::now()));
                self.term_check = Some(Instant::now());
            }
            return;
        }
        let Some(new) = node.text() else { return };
        if let Some(old) = self.focus_text.clone() {
            self.echo_deletion(&old, &new);
        }
        self.focus_text = Some(new);
    }

    /// Backspace / Delete (with or without word modifiers): speak what was
    /// removed, as JAWS and NVDA do. Works from whichever event or check
    /// sees the change first; afterwards the snapshot matches and nothing
    /// is repeated.
    fn echo_deletion(&mut self, old: &TextSnapshot, new: &TextSnapshot) {
        let Some((g, at)) = self.last_key else { return };
        if !matches!(g.key, Key::Backspace | Key::Delete) || at.elapsed() > Duration::from_millis(1000) || old.text == new.text {
            return;
        }
        if self.focus_info.role == Role::PasswordEdit {
            return;
        }
        let (removed, inserted) = text_diff(&old.text, &new.text);
        if removed.is_empty() || !inserted.is_empty() {
            return;
        }
        let mut chars = removed.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) => self.say_char(c),
            _ if removed.trim().is_empty() => self.answer("blank"),
            _ => {
                let p = process(&removed, self.cfg.speech.symbol_level);
                self.answer(p);
            }
        }
    }

    pub fn handle(&mut self, ev: AppEvent) {
        if self.router.sleeping.load(Ordering::Relaxed)
            && !matches!(ev, AppEvent::Foreground { .. } | AppEvent::Command { .. } | AppEvent::Quit | AppEvent::BrowseReady(..))
        {
            // Sleep mode: the app speaks for itself.
            if let AppEvent::Focus(n) = ev {
                self.focus = Some(n);
            }
            return;
        }
        match ev {
            AppEvent::Focus(node) if self.ui.is_some() => {
                // Speechyaap's own menu has the keyboard; remember, announce on close.
                self.focus = Some(node);
            }
            AppEvent::Focus(node) => self.on_focus(node),
            AppEvent::CapturedKey(g) => self.ui_key(g),
            AppEvent::Foreground { window, app } => self.on_foreground(window, app),
            AppEvent::ValueChanged(node) => {
                self.sync_browse_item(&node);
                self.on_value_changed(node)
            }
            AppEvent::NameChanged(node) => {
                self.sync_browse_item(&node);
                if self.is_focus(&node) {
                    if self.focus_toggle_change(&node) {
                        return;
                    }
                    let info = node.info();
                    if info.name != self.focus_info.name && !info.name.is_empty() {
                        self.say(process(&info.name, self.cfg.speech.symbol_level));
                    }
                    self.focus_info = info;
                } else {
                    self.on_watched_change(&node);
                }
            }
            AppEvent::StateChanged(node) => {
                self.sync_browse_item(&node);
                if self.is_focus(&node) {
                    let info = node.info();
                    if info.role != self.focus_info.role
                        || control_needs_keys(&info, true) != control_needs_keys(&self.focus_info, true)
                    {
                        self.on_focus(node);
                        return;
                    }
                    if is_toggle_role(info.role) {
                        if let Some(t) = self.change_text(&self.focus_info, &info) {
                            self.say_now(t);
                        }
                    } else if let Some(t) = state_change(self.focus_info.states, info.states) {
                        self.say_now(t);
                    }
                    self.focus_info = info;
                } else {
                    self.on_watched_change(&node);
                }
            }
            AppEvent::CaretMoved(node) => self.on_caret(node),
            AppEvent::SelectionChanged(node) => self.on_selection_changed(node),
            AppEvent::TextChanged(node) => {
                // A background tab can finish loading while the user is typing
                // in the address bar or another page. Only refresh our active root.
                if self.browse_root.as_ref().is_some_and(|root| root.key() == node.key()) {
                    if self.browse_building.is_some() {
                        self.document_changed_during_build = true;
                    } else {
                        self.start_browse_build(node, true);
                    }
                }
            }
            AppEvent::MenuOpened(menu) => {
                if self.ui.is_none() {
                    self.router.native_menu.store(true, Ordering::Relaxed);
                    self.router.nav_pending.store(false, Ordering::Relaxed);
                    self.selection_check = None;
                    let info = menu.info();
                    self.say_now(if info.name.is_empty() { "menu".into() } else { format!("{} menu", info.name) });
                    self.open_menus.push(menu);
                    self.menu_item = None;
                }
            }
            AppEvent::MenuClosed => {
                self.open_menus.pop();
                if self.router.native_menu.swap(false, Ordering::Relaxed) && self.ui.is_none() {
                    if let Some(focus) = self.platform.focused() {
                        self.on_focus(focus);
                    }
                }
            }
            AppEvent::Announcement(_, _) if self.own_console => {}
            AppEvent::Announcement(text, pol) => {
                // Chrome reports a live region twice when it is created and filled.
                if pol == Politeness::Polite {
                    if self.last_announcement.as_ref().is_some_and(|(t, at)| *t == text && at.elapsed() < Duration::from_millis(1000)) {
                        return;
                    }
                    self.last_announcement = Some((text.clone(), Instant::now()));
                }
                self.remember_message(&text);
                match pol {
                    Politeness::Assertive => {
                        self.sound(Earcon::Notification);
                        self.say_now(text)
                    }
                    Politeness::Polite => self.say(text),
                }
            }
            AppEvent::MouseOver(node) => {
                let t = speak_object(&node.info(), Reason::Navigator, &self.opts());
                self.say_now(t);
            }
            AppEvent::Command { cmd, repeat } => self.run_command(cmd, repeat),
            AppEvent::InputHelp { gesture, cmd } => {
                let t = match cmd {
                    Some(c) => format!("{}: {}", gesture.spoken(), c.description()),
                    None => gesture.spoken(),
                };
                self.answer(t);
            }
            AppEvent::TypeInField(c) => self.type_in_field(c),
            AppEvent::TypedChar(c) => {
                self.note_typed();
                self.on_typed(c)
            }
            AppEvent::KeyPassed(g) => {
                if App::is_typing_key(g.key) {
                    self.note_typed();
                }
                self.last_key = Some((g, Instant::now()));
                if matches!(g.key, Key::Up | Key::Down) && g.mods == Mods::NONE && !self.router.browse_mode.load(Ordering::Relaxed)
                    && !self.router.native_menu.load(Ordering::Relaxed) && self.can_auto_explore()
                    && !is_text_field(&self.focus_info) && !self.focus_info.states.contains(States::EDITABLE) && !self.focus_in_app
                    // A slider or stepper at its limit rightly does nothing.
                    && !matches!(self.focus_info.role, Role::Slider | Role::SpinButton | Role::ComboBox | Role::ScrollBar)
                {
                    // Did the app do anything with this arrow? Look shortly.
                    let key = self.focus.as_ref().map(|f| f.key()).unwrap_or(0);
                    let sel = self.selection_owner.as_ref().and_then(|o| o.selected_items()).unwrap_or_default().iter().map(|n| n.key()).collect();
                    self.dead_check = Some((Instant::now() + Duration::from_millis(160), g.key == Key::Down, key, self.focus_info.value.clone(), sel));
                }
                if self.router.native_menu.load(Ordering::Relaxed) && !self.open_menus.is_empty() {
                    // Some menus never report the highlighted item: look.
                    self.menu_check = Some(Instant::now() + Duration::from_millis(80));
                }
                if self.focus_text.is_some() && (App::is_typing_key(g.key) || matches!(g.key, Key::Delete)) {
                    // Deletions are checked soon; typing just keeps the
                    // snapshot current for the next deletion.
                    let ms = if matches!(g.key, Key::Backspace | Key::Delete) { 60 } else { 150 };
                    self.edit_check = Some(Instant::now() + Duration::from_millis(ms));
                }
                if matches!(g.key, Key::Up | Key::Down) && g.mods == Mods::NONE && !self.router.browse_mode.load(Ordering::Relaxed) {
                    let eligible = self.cfg.general.auto_explore
                        && !self.focus_in_app
                        // A shell's Up/Down recall history: never leave.
                        && self.focus_info.role != Role::Terminal
                        && (self.auto_field || self.explore || self.can_auto_explore()
                            // A browser's empty address bar: Down goes into the page.
                            || (is_browser(&self.app_name) && !self.router.in_document.load(Ordering::Relaxed)
                                && self.focus_text.as_ref().is_some_and(|t| t.text.trim().is_empty()))
                            || (self.router.in_document.load(Ordering::Relaxed) && self.cfg.general.browse_mode_auto));
                    if let (true, Some(f), Some(t)) = (eligible, self.focus.clone(), self.focus_text.as_ref().map(|t| t.caret)) {
                        let info = self.focus_info.clone();
                        let hidden = info.bounds.is_some_and(|b| b.w < 8.0 || b.h < 8.0);
                        if (self.auto_field && !hidden) || self.field_can_leave(&f, &info) {
                            self.edge_check = Some((Instant::now() + Duration::from_millis(110), g.key == Key::Down, t));
                        }
                    }
                }
                if self.selection_owner.is_some() && !self.router.browse_mode.load(Ordering::Relaxed)
                    && g.mods.without(Mods::SHIFT) == Mods::NONE
                    && matches!(g.key, Key::Up | Key::Down | Key::Left | Key::Right | Key::PageUp | Key::PageDown | Key::Home | Key::End | Key::Char(_))
                {
                    self.selection_check = Some(Instant::now() + Duration::from_millis(100));
                }
                self.clipboard_echo(g);
                let is_char = matches!(g.key, Key::Char(_) | Key::Space) && !g.mods.has(Mods::CTRL) && !g.mods.has(Mods::META);
                if self.cfg.keyboard.speak_command_keys && !is_char {
                    self.say_now(g.spoken());
                }
            }
            AppEvent::KeyActivity => {
                self.key_at = Some(Instant::now());
                if self.cfg.keyboard.interrupt_on_keypress {
                    self.speech.cancel();
                }
            }
            AppEvent::BrowseReady(buf, generation) => self.on_browse_ready(buf, generation),
            AppEvent::BrowseJump(i) => self.browse_jump(i, false),
            AppEvent::ReviewText(text) => {
                self.review.load(0, text.clone(), 0);
                self.say_now(if text.is_empty() { "no text recognized".to_string() } else { text });
            }
            AppEvent::Speak(t) | AppEvent::AgentResult(t) => self.say(t),
            AppEvent::Addon(i) => self.run_addon(i),
            AppEvent::ActivateCheck(n, t, f, s) => self.on_activate_check(n, t, f, s),
            AppEvent::BrailleKey(k) => self.braille_key(k),
            AppEvent::FindText(t) => {
                self.find_text = t;
                self.find(true);
            }
            AppEvent::Pronunciation(t) => self.add_pronunciation(&t),
            AppEvent::ListRead(list, entries) => self.on_list_read(list, entries),
            AppEvent::ListChosen(item) => self.on_list_chosen(item),
            AppEvent::Quit => self.exit_code = Some(0),
        }
        self.router.exploring.store(self.explore, Ordering::Relaxed);
    }

    fn is_focus(&self, node: &Node) -> bool {
        self.focus.as_ref().is_some_and(|f| f.key() == node.key())
    }

    // --- focus ----------------------------------------------------------

    fn on_foreground(&mut self, window: Option<Node>, app: String) {
        let profile_changed = app != self.app_name;
        let left_explore_window = self.explore
            && window.as_ref().map(|w| w.key()) != self.browse_root.as_ref().map(|r| r.key());
        let window_key = window.as_ref().map(|w| w.key());
        let changed = profile_changed || self.window_key != window_key;
        self.window_key = window_key;
        if changed || left_explore_window {
            self.router.file_manager.store(false, Ordering::Relaxed);
            self.router.native_menu.store(false, Ordering::Relaxed);
            self.router.nav_pending.store(false, Ordering::Relaxed);
            self.router.in_table.store(false, Ordering::Relaxed);
            self.router.in_text.store(false, Ordering::Relaxed);
            self.navigator = window.clone();
            self.selection_owner = None;
            self.last_selection = None;
            self.selection_check = None;
            if profile_changed {
                self.folder_before = None;
            }
            self.explore = false;
            self.explore_auto = false;
            self.clear_document();
            self.focus = None;
        }
        self.app_name = app.clone();
        if profile_changed {
            self.apply_profile();
        }
        let asleep = self.sleep_apps.contains(&app);
        if self.router.sleeping.swap(asleep, Ordering::Relaxed) != asleep && asleep {
            return;
        }
        if asleep {
            return;
        }
        self.dialog_window = window.as_ref().is_some_and(|w| matches!(w.info().role, Role::Dialog | Role::Alert));
        // A terminal showing Speechyaap's own console (its log, or the
        // capture voice): reading that output would read it again forever.
        self.own_console = extra::is_terminal(&self.app_name)
            && window.as_ref().is_some_and(|w| w.info().name.to_lowercase().contains("speechyaap"));
        if let Some(w) = window {
            let wi = w.info();
            let title = wi.name.clone();
            let spoken_app = friendly_app_name(&app);
            let mut t = if spoken_app.is_empty() || title.to_lowercase().contains(&spoken_app.to_lowercase()) || title.to_lowercase().contains(&app.to_lowercase()) {
                if title.is_empty() { spoken_app.to_string() } else { title.clone() }
            } else if title.is_empty() {
                spoken_app.to_string()
            } else {
                format!("{title}, {spoken_app}")
            };
            // Dialogs: say "dialog" and read their prompt text, as NVDA's
            // Dialog.getDialogText does ("Run dialog, Type the name of a
            // program, folder, document or Internet resource...").
            if matches!(wi.role, Role::Dialog | Role::Alert) {
                t = if title.is_empty() { wi.role.label().to_string() } else { format!("{title} {}", wi.role.label()) };
                let body = dialog_text(&w);
                if !body.is_empty() {
                    t = format!("{t}, {}", process(&body, self.cfg.speech.symbol_level));
                }
            }
            if !t.is_empty() {
                self.say_now(t);
            }
            let focused = self.platform.focused();
            let inert = match &focused {
                None => true,
                Some(f) => f.key() == w.key() || {
                    let fi = f.info();
                    !control_needs_keys(&fi, true) && !is_text_field(&fi) && !fi.states.contains(States::EDITABLE)
                        && !matches!(fi.role, Role::MenuItem | Role::Menu | Role::MenuBar)
                },
            };
            if inert && !self.explore && self.can_auto_explore() {
                self.start_explore(w.clone(), true);
            } else {
                self.explore_hint(&w);
            }
            self.focus_ancestors.clear();
            self.focus_ancestors.push(w.key());
            self.last_foreground = Some(Instant::now());
        } else if changed && !app.is_empty() {
            // The app is active without a window (its last one was closed
            // with command W, or it was switched to with none open): say so,
            // never what the app behind it shows.
            let name = friendly_app_name(&app);
            let name = if name.is_empty() { app.clone() } else { name.to_string() };
            self.say_now(if profile_changed { name } else { format!("{name}, no windows") });
            self.focus_ancestors.clear();
            self.last_foreground = Some(Instant::now());
        }
        // UIA and AT-SPI may deliver the focus event before the foreground
        // event. Restore the current control if it belongs to the new app.
        if changed && self.ui.is_none() {
            if let Some(focus) = self.platform.focused().filter(|n| n.app_name() == self.app_name) {
                self.on_focus(focus);
            }
        }
    }

    fn apply_profile(&mut self) {
        let base = &self.cfg.speech;
        let (mut rate, mut voice) = (base.rate, base.voice.clone());
        if let Some(p) = self.cfg.profile_for(&self.app_name).cloned() {
            if let Some(r) = p.rate {
                rate = r;
            }
            if let Some(v) = p.voice {
                voice = v;
            }
            log::info!("profile for {} active", self.app_name);
        }
        self.speech.set_rate(rate);
        if !voice.is_empty() {
            self.speech.set_voice(voice);
        }
    }

    fn on_focus(&mut self, node: Node) {
        let info = node.info();
        // Right after Speechyaap sent a file manager its own shortcut, the app
        // flashes the menu and refocuses the same list: don't read that.
        if self.injected_at.is_some_and(|t| t.elapsed() < Duration::from_millis(180))
            && matches!(info.role, Role::MenuItem | Role::Menu | Role::MenuBar)
        {
            return;
        }
        // A command shortcut (command W, command S) flashes its menu in the
        // menu bar; no menu was opened, so there is nothing to read.
        if matches!(info.role, Role::MenuItem | Role::Menu | Role::MenuBar)
            && self.open_menus.is_empty()
            && !self.router.native_menu.load(Ordering::Relaxed)
            && self.last_key.is_some_and(|(g, t)| t.elapsed() < Duration::from_millis(400) && g.mods.has(Mods::META) && !matches!(g.key, Key::F(_)))
        {
            return;
        }
        if self.is_focus(&node) && info == self.focus_info {
            return;
        }
        // The app moved its own focus: Enter belongs to the app again.
        self.router.nav_pending.store(false, Ordering::Relaxed);
        self.router.on_field.store(false, Ordering::Relaxed);
        // Ancestry: announce newly entered containers (dialogs, groups, lists),
        // and detect documents for browse mode, in one walk.
        let mut ancestors: Vec<(u64, NodeInfo, Node)> = vec![];
        let mut cur = node.parent();
        let mut doc: Option<Node> = is_reading_root(&info).then(|| node.clone());
        let mut needs_keys = control_needs_keys(&info, true);
        while let Some(p) = cur {
            let key = p.key();
            if ancestors.len() >= speechyaap_core::browse::MAX_DEPTH as usize || ancestors.iter().any(|(seen, ..)| *seen == key) {
                break;
            }
            let pi = p.info();
            if doc.is_none() {
                needs_keys |= widget_owns_focus(&pi);
                if is_reading_root(&pi) {
                    doc = Some(p.clone());
                }
            }
            if matches!(pi.role, Role::Window | Role::Application) {
                break;
            }
            cur = p.parent();
            ancestors.push((key, pi, p));
        }
        self.focus_in_app = info.role == Role::Embedded || ancestors.iter().any(|(_, pi, _)| pi.role == Role::Embedded);
        // A page that is an application (role="application" around its
        // content: VS Code, web IDEs, some chat apps) takes every key, even
        // while focus sits on the page itself; NVDA and JAWS do the same.
        if let Some(d) = doc.as_ref().filter(|d| d.key() == node.key()) {
            if find_role(d, Role::Embedded, 4).is_some() {
                needs_keys = true;
            }
        }
        // Browsers focus the container around a newly loaded page (Safari's
        // tab group, Chrome's root view): the page is just inside it.
        if doc.is_none() && is_browser(&self.app_name) && matches!(info.role, Role::Group | Role::Pane | Role::Unknown | Role::Window) && !self.explore {
            if let Some(d) = find_role(&node, Role::WebArea, 10) {
                // Safari bounces focus between the page and its window: the
                // page we are already reading stays as it is.
                if self.browse_root.as_ref().is_some_and(|r| r.key() == d.key()) {
                    return;
                }
                return self.enter_document(d);
            }
        }
        // Browse mode: documents get a virtual buffer; controls that need the
        // keyboard switch to focus mode automatically (NVDA's
        // "automatic focus mode for focus changes").
        let files = is_file_manager(&self.app_name);
        let in_editor = info.states.contains(States::EDITABLE) || info.role.is_editable_text() && !info.states.contains(States::READ_ONLY);
        self.selection_owner = None;
        if doc.is_none() && !in_editor && !matches!(info.role, Role::Button | Role::MenuItem | Role::Menu | Role::ComboBox | Role::MenuButton) {
            for (candidate, ci) in std::iter::once((&node, &info)).chain(ancestors.iter().map(|(_, i, n)| (n, i))) {
                if files::is_collection(ci.role) || (files && files::may_own_icons(ci.role) && candidate.selected_items().is_some()) {
                    self.selection_owner = Some(candidate.clone());
                    break;
                }
            }
        }
        let fm = files && self.selection_owner.is_some() && !self.explore
            && !std::iter::once(&info).chain(ancestors.iter().map(|(_, i, _)| i)).any(files::outside_file_view);
        self.router.file_manager.store(fm, Ordering::Relaxed);
        self.selection_check = None;
        if self.selection_owner.as_ref().map(|n| n.key()) != self.last_selection.as_ref().map(|(key, _)| *key) {
            self.last_selection = None;
        }
        match doc {
            Some(d) if !self.explore || self.explore_auto => {
                if self.explore {
                    // An embedded page (Electron, WebView2 apps): its own
                    // browse mode replaces reading the whole window.
                    self.explore = false;
                    self.explore_auto = false;
                    self.browse_root = None;
                }
                if self.browse_root.as_ref().map(|r| r.key()) != Some(d.key()) {
                    self.clear_document();
                    self.router.in_document.store(true, Ordering::Relaxed);
                    self.start_browse_build(d, false);
                } else if let Some(i) = self.browse.as_ref().and_then(|b| b.find_node(node.key())) {
                    if let Some(b) = self.browse.as_mut() {
                        b.pos = i;
                        b.col = 0;
                    }
                }
                self.focus_needs_keys = needs_keys;
                self.update_document_mode();
                self.refresh_if_stale();
            }
            _ if self.explore => {
                // The app moved focus. A text field takes the keyboard
                // (typing goes where the user expects; Up or Down at its edge
                // gives the arrows back). Anything else that has no use for
                // the keys returns to reading. The cursor follows focus.
                let editable = (is_text_field(&info) || info.states.contains(States::EDITABLE)) && !info.states.contains(States::READ_ONLY);
                let browse = self.router.browse_mode.load(Ordering::Relaxed);
                let ours = self.quiet_focus.is_some_and(|(k, _)| k == node.key());
                if editable && browse && !ours && self.cfg.general.auto_explore {
                    self.focus_needs_keys = true;
                    self.auto_field = true;
                    self.router.browse_mode.store(false, Ordering::Relaxed);
                    self.mode_sound(false);
                } else if !editable && browse && needs_keys && !ours
                    && !self.own_action_at.is_some_and(|t| t.elapsed() < Duration::from_millis(1200)) {
                    // The app moved focus to a list, tree, menu or slider on
                    // its own (a shortcut, a new pane): its keys go to it.
                    self.focus_needs_keys = true;
                    self.router.browse_mode.store(false, Ordering::Relaxed);
                    self.mode_sound(false);
                } else if !editable && !browse && !needs_keys {
                    self.focus_needs_keys = false;
                    self.auto_field = false;
                    self.router.browse_mode.store(true, Ordering::Relaxed);
                    self.mode_sound(true);
                }
                if let Some(i) = self.browse.as_ref().and_then(|b| b.find_node(node.key())) {
                    if let Some(b) = self.browse.as_mut() {
                        b.pos = i;
                        b.col = 0;
                    }
                }
            }
            _ => {
                self.clear_document();
                // A control with no use for the arrow keys (a button, a
                // label, the window itself): arrows read the whole window.
                if !needs_keys && !in_editor && self.can_auto_explore() && !matches!(info.role, Role::MenuItem | Role::Menu | Role::MenuBar) {
                    if let Some(w) = self.platform.foreground_window() {
                        self.start_explore(w, true);
                    }
                }
            }
        }
        let mut parts = vec![];
        for (k, pi, _) in ancestors.iter().rev() {
            let announce = matches!(pi.role, Role::Dialog | Role::Alert | Role::Group | Role::TabPanel | Role::List | Role::Table | Role::Tree | Role::Landmark | Role::Toolbar | Role::Menu | Role::Grid)
                && !pi.name.is_empty();
            if announce && !self.focus_ancestors.contains(k) {
                parts.push(speak_object(pi, Reason::Focus, &self.opts()));
            }
        }
        self.focus_ancestors = ancestors.iter().map(|(k, ..)| *k).collect();
        let mut spoken_info = info.clone();
        if fm && (spoken_info.name.is_empty() || matches!(info.role, Role::Row | Role::TreeItem)) && matches!(info.role, Role::Row | Role::TreeItem | Role::Cell | Role::ListItem) {
            spoken_info.name = item_name(&node);
        }
        // A terminal or a multi-line document: say the line at the caret,
        // never the whole buffer (Terminal's is thousands of characters).
        let focus_text = if info.role.is_editable_text() { node.text() } else { None };
        if spoken_info.value.contains('\n') && (info.role == Role::Terminal || info.states.contains(States::MULTILINE) || info.role == Role::Document) {
            spoken_info.value = focus_text.as_ref().map(|t| caret_line(t, info.role == Role::Terminal)).unwrap_or_default();
        }
        parts.push(speak_object(&spoken_info, Reason::Focus, &self.opts()));
        if files::is_collection(info.role) && is_empty_collection(&node) {
            parts.push("empty".into());
        }
        let text = parts.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ");
        let repeat = self.last_focus_said.as_ref()
            .is_some_and(|(k, t, at)| (*k == node.key() || is_reading_root(&info)) && *t == text && at.elapsed() < Duration::from_millis(1500));
        self.last_focus_said = Some((node.key(), text.clone(), Instant::now()));
        let after_foreground = self.last_foreground.is_some_and(|t| t.elapsed() < Duration::from_millis(400));
        let ours = self.quiet_focus.take().is_some_and(|(k, at)| k == node.key() && at.elapsed() < Duration::from_millis(1500));
        if repeat || ours {
        } else if after_foreground {
            self.say(text);
        } else {
            self.say_now(text);
        }
        self.braille_show(&object_region(&info), None);

        self.focus_text = focus_text;
        self.term_pending = None;
        self.typed_word.clear();
        self.navigator = Some(node.clone());
        self.load_review_from(&node, &info);
        self.focus = Some(node.clone());

        if self.cfg.general.text_field_sound && is_text_field(&info) {
            self.sound(Earcon::TextField);
        }

        self.extra_focus(&node, &info);
        self.ask_screen_reader_mode(&info);
        self.focus_info = info;
        if fm {
            if let Some(owner) = self.selection_owner.clone().filter(|owner| self.is_focus(owner)) {
                self.on_selection_changed(owner);
            }
        }
    }

    fn clear_document(&mut self) {
        self.browse = None;
        self.browse_root = None;
        self.browse_building = None;
        self.document_changed_during_build = false;
        self.retry_cmd = None;
        self.browse_requested = false;
        self.focus_mode_forced = false;
        self.document_readable = false;
        self.focus_needs_keys = false;
        self.router.in_document.store(false, Ordering::Relaxed);
        self.router.escape_to_browse.store(false, Ordering::Relaxed);
        self.router.browse_mode.store(false, Ordering::Relaxed);
        self.router.on_field.store(false, Ordering::Relaxed);
    }

    fn update_document_mode(&self) {
        let enabled = self.browse_requested || (self.cfg.general.browse_mode_auto && self.document_readable);
        self.router.escape_to_browse.store(enabled && !self.focus_mode_forced, Ordering::Relaxed);
        let browse = enabled && !self.focus_mode_forced && !self.focus_needs_keys;
        if self.router.browse_mode.swap(browse, Ordering::Relaxed) != browse {
            self.mode_sound(browse);
        }
    }

    /// Automatic reading/typing switches are silent unless the user asked
    /// for a sound (a manual toggle always says which mode it chose).
    fn mode_sound(&self, browse: bool) {
        if self.cfg.general.mode_sounds {
            self.sound(if browse { Earcon::BrowseMode } else { Earcon::FocusMode });
        }
    }

    fn can_auto_explore(&self) -> bool {
        self.cfg.general.auto_explore
            && (!is_browser(&self.app_name) || self.dialog_window)
            && !extra::is_terminal(&self.app_name)
            && !is_file_manager(&self.app_name)
            && self.ui.is_none()
            && !self.router.sleeping.load(Ordering::Relaxed)
            && (self.explore_declined.is_none() || self.explore_declined != self.window_key)
    }

    /// Browse mode over a whole application window ("explore mode").
    /// `quiet`: started automatically, so nothing is announced; the window
    /// and focus were just read.
    fn start_explore(&mut self, w: Node, quiet: bool) {
        self.explore = true;
        self.explore_quiet = quiet;
        self.explore_auto = quiet;
        self.auto_field = false;
        self.router.escape_to_browse.store(true, Ordering::Relaxed);
        self.router.in_document.store(true, Ordering::Relaxed);
        self.router.browse_mode.store(true, Ordering::Relaxed);
        self.router.exploring.store(true, Ordering::Relaxed);
        self.browse = None;
        self.browse_root = None;
        if !quiet {
            self.sound(Earcon::BrowseMode);
            let title = w.info().name;
            self.answer(format!("explore mode, {}", if title.is_empty() { self.app_name.clone() } else { title }));
        }
        self.start_browse_build(w, false);
    }

    /// Hand the keyboard to a text field reached in browse mode (JAWS's
    /// auto forms mode). Returns false when the field refused focus.
    pub(super) fn enter_field(&mut self, node: &Node, info: &NodeInfo) -> bool {
        self.own_action_at = Some(Instant::now());
        if !node.set_focus() && !self.platform.focused().is_some_and(|f| f.key() == node.key()) {
            return false;
        }
        self.quiet_focus = Some((node.key(), Instant::now()));
        self.focus_needs_keys = true;
        self.focus_mode_forced = false;
        self.auto_field = true;
        self.router.browse_mode.store(false, Ordering::Relaxed);
        self.router.on_field.store(false, Ordering::Relaxed);
        self.mode_sound(false);
        if is_text_field(info) && self.cfg.general.text_field_sound {
            self.sound(Earcon::TextField);
        }
        true
    }

    /// Some apps keep their editor inaccessible until a screen reader asks
    /// for it, and say so in the field itself ("To enable screen reader
    /// optimized mode, use Shift+Option+F1": VS Code, Cursor, VSCodium and
    /// every other Monaco-based editor). Press the key the app names, once
    /// per app, as a user would after hearing it.
    fn ask_screen_reader_mode(&mut self, info: &NodeInfo) {
        if !(info.role.is_editable_text() || info.states.contains(States::EDITABLE)) || self.sr_mode_sent.contains(&self.app_name) {
            return;
        }
        let Some(chord) = [&info.name, &info.description, &info.value].into_iter().find_map(|t| screen_reader_mode_key(t)) else { return };
        self.sr_mode_sent.insert(self.app_name.clone());
        log::info!("{} asks for screen reader mode: pressing {chord}", self.app_name);
        let _ = self.platform.inject(&SyntheticInput::Key(chord));
    }

    /// W (type), Z / shift+Z (newest / oldest item): straight to the parts
    /// of a window people use most, in any app, from any mode.
    fn fast_nav(&mut self, cmd: Command) {
        if self.browse.is_none() {
            // Read the window first (quietly), then run the key.
            if self.browse_building.is_none() {
                let Some(w) = self.platform.foreground_window() else { return self.answer("no window") };
                if !self.router.in_document.load(Ordering::Relaxed) {
                    self.start_explore(w, true);
                } else if let Some(r) = self.browse_root.clone() {
                    self.start_browse_build(r, true);
                }
            }
            self.retry_cmd = Some(cmd);
            return;
        }
        let opts = self.opts();
        let Some(b) = self.browse.as_mut() else { return };
        let from = b.pos;
        if cmd == Command::GoToTypingField {
            let Some(i) = b.main_field() else {
                self.sound(Earcon::Error);
                return self.answer("no text field in this window");
            };
            b.pos = i;
            b.col = 0;
            let text = b.speak_move(Some(from), i, &opts);
            let it = b.items[i].clone();
            self.router.browse_mode.store(true, Ordering::Relaxed);
            self.after_browse_move();
            self.say_now(text);
            if let Some(n) = it.node {
                self.enter_field(&n, &it.info);
            }
            return;
        }
        match b.list_edge(cmd == Command::LastListItem) {
            Some(_) => {
                let text = b.speak_move(Some(from), b.pos, &opts);
                let line = b.plain_text(b.pos);
                self.router.browse_mode.store(true, Ordering::Relaxed);
                self.focus_needs_keys = false;
                self.auto_field = false;
                self.after_browse_move();
                self.say_now(text);
                self.braille_show(&line, None);
            }
            None => {
                self.sound(Earcon::Error);
                self.answer("no list in this window");
            }
        }
    }

    /// The user typed while the browse cursor was on a text field: focus
    /// it and type the character there.
    fn type_in_field(&mut self, c: char) {
        self.router.on_field.store(false, Ordering::Relaxed);
        let item = self.browse.as_ref().and_then(|b| b.current().cloned());
        let Some((node, info)) = item.and_then(|it| it.node.clone().map(|n| (n, it.info))) else { return };
        if !self.enter_field(&node, &info) {
            self.sound(Earcon::Error);
            return self.answer("The field did not accept focus");
        }
        // Give the app a moment to move its caret into the field.
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_millis(150) && !self.platform.focused().is_some_and(|f| f.key() == node.key()) {
            std::thread::sleep(Duration::from_millis(10));
        }
        self.focus_text = node.text();
        let _ = self.platform.inject(&SyntheticInput::Type(c.to_string()));
        self.note_typed();
        self.on_typed(c);
    }

    /// Up/Down in a text field could not move the caret: leave the field
    /// and continue reading above or below it.
    fn check_field_edge(&mut self, down: bool, before: usize) {
        if self.router.browse_mode.load(Ordering::Relaxed) {
            return;
        }
        let Some(node) = self.focus.clone() else { return };
        let Some(now) = node.text() else { return };
        if now.caret != before || now.selection.0 != now.selection.1 {
            return;
        }
        self.leave_field(if down { Command::BrowseNextLine } else { Command::BrowsePrevLine });
    }

    fn leave_field(&mut self, then: Command) {
        self.auto_field = false;
        self.focus_needs_keys = false;
        self.focus_mode_forced = false;
        if self.router.in_document.load(Ordering::Relaxed) {
            self.router.escape_to_browse.store(true, Ordering::Relaxed);
            self.router.browse_mode.store(true, Ordering::Relaxed);
            self.mode_sound(true);
            let at = self.focus.as_ref().and_then(|f| self.browse.as_ref().and_then(|b| b.find_node(f.key())));
            match (self.browse.as_mut(), at) {
                (Some(b), Some(i)) => {
                    b.pos = i;
                    b.col = 0;
                    self.run_command(then, 0);
                }
                (Some(_), None) => self.run_command(then, 0),
                (None, _) => self.retry_cmd = Some(then),
            }
        } else if let Some(d) = is_browser(&self.app_name).then(|| self.platform.foreground_window().and_then(|w| find_role(&w, Role::WebArea, 12))).flatten() {
            // Out of a browser's address bar: into the page.
            self.enter_document(d);
        } else if let Some(w) = self.platform.foreground_window().filter(|_| self.can_auto_explore()) {
            self.start_explore(w, true);
            self.mode_sound(true);
            self.retry_cmd = Some(then);
        }
    }

    /// Is this a small field (a message box, a search box) where Up and Down
    /// at its edge can leave it? Large editors keep every key.
    fn field_can_leave(&self, node: &Node, info: &NodeInfo) -> bool {
        if !is_text_field(info) && !info.states.contains(States::EDITABLE) {
            return false;
        }
        // A tiny or hidden text box standing in for a custom editor (VS
        // Code, other code editors, terminals in web views): the real
        // editor is large, so every key stays in it.
        if info.bounds.is_some_and(|b| b.w < 8.0 || b.h < 8.0) {
            return false;
        }
        if !info.states.contains(States::MULTILINE) && info.role != Role::Document {
            return true;
        }
        let lines = self.focus_text.as_ref().map(|t| t.text.lines().count()).unwrap_or(0);
        let small = match (info.bounds, self.platform.foreground_window().and_then(|w| w.info().bounds)) {
            (Some(b), Some(w)) if w.h > 0.0 => b.h <= w.h / 4.0,
            _ => lines <= 4,
        };
        let _ = node;
        small && lines <= 6
    }

    /// Put focus on a web document and start browse mode in it.
    fn enter_document(&mut self, doc: Node) {
        doc.set_focus();
        self.focus_mode_forced = false;
        self.fresh_page = true;
        self.focus_info = NodeInfo::default();
        self.on_focus(doc);
    }

    fn load_review_from(&mut self, node: &Node, info: &NodeInfo) {
        if is_secret(info) {
            self.review.load(node.key(), String::new(), 0);
            return;
        }
        let (text, caret) = match node.text() {
            Some(t) => (t.text, t.caret),
            None => (info.display_text().to_string(), 0),
        };
        self.review.load(node.key(), text, caret);
    }

    fn start_browse_build(&mut self, doc: Node, reload: bool) {
        let key = doc.key();
        let same_root = self.browse_root.as_ref().is_some_and(|r| r.key() == key);
        if same_root && self.browse_building.is_some() {
            return;
        }
        if !same_root {
            self.empty_retries = 0;
            self.router.letter_navigation.store(true, Ordering::Relaxed);
            self.browse = None;
            self.retry_cmd = None;
        }
        self.browse_generation += 1;
        let generation = self.browse_generation;
        self.browse_building = Some(generation);
        self.browse_root = Some(doc.clone());
        self.fresh_page = !reload;
        self.built_at = None;
        let tx = self.tx.clone();
        let worker = std::thread::Builder::new().name("browse-build".into()).spawn(move || {
            let t0 = Instant::now();
            let buf = BrowseBuffer::build(&doc);
            log::info!("browse buffer: {} items in {:?}{}", buf.items.len(), t0.elapsed(), if reload { " (reload)" } else { "" });
            let _ = tx.send(AppEvent::BrowseReady(Arc::new(buf), generation));
        });
        if let Err(e) = worker {
            self.browse_building = None;
            self.answer(format!("Could not read the window: {e}"));
        }
    }

    fn on_browse_ready(&mut self, buf: Arc<BrowseBuffer>, generation: u64) {
        if self.browse_building != Some(generation) {
            return;
        }
        self.browse_building = None;
        let Some(root) = self.browse_root.clone() else { return };
        if std::mem::take(&mut self.document_changed_during_build) {
            self.start_browse_build(root, !self.fresh_page);
            return;
        }
        self.built_at = Some(Instant::now());
        // Chromium and Electron apps build their accessibility tree only
        // after a screen reader asks (Spotify, Slack...): a page read too
        // early is empty. Read it again a few times until it fills in.
        if buf.items.len() < 2 && self.empty_retries == 6 && self.explore {
            // Still nothing after every retry: a custom-drawn window (games,
            // some Java and cross-platform apps). Offer text recognition.
            self.empty_retries += 1;
            let key = self.router.keymap.lock_ok().gestures_for(Command::OcrNavigator).into_iter().next();
            if let Some(k) = key {
                self.say(format!("This window shows nothing to screen readers. Press {} to read it with text recognition.", k.spoken()));
            }
        }
        // An app that just opened can show only its title-bar buttons for a
        // moment (Podcasts, Books): a few buttons and nothing to read, right
        // after the window came up, is not the whole window yet.
        let early = self.explore && buf.items.len() < 15 && !buf.has_reading_content()
            && self.last_foreground.is_some_and(|t| t.elapsed() < Duration::from_secs(6));
        if (buf.items.len() < 5 || early) && self.empty_retries < 6 {
            self.empty_retries += 1;
            let tx = self.tx.clone();
            let _ = std::thread::Builder::new().name("browse-retry".into()).spawn(move || {
                std::thread::sleep(Duration::from_millis(700));
                let _ = tx.send(AppEvent::Command { cmd: Command::BrowseRefresh, repeat: 1000 });
            });
        }
        let mut buf = Arc::try_unwrap(buf).unwrap_or_else(|a| BrowseBuffer { items: a.items.clone(), pos: a.pos, col: 0, title: a.title.clone(), truncated: a.truncated, app: false, index: a.index.clone() });
        buf.app = self.explore;
        let old_title = self.browse.as_ref().map(|b| b.title.clone());
        if !self.explore && old_title.as_ref().is_some_and(|t| *t != buf.title && !buf.title.is_empty()) {
            // Same document object, new page (Chrome reuses it): start at the top.
            self.fresh_page = true;
        }

        // Keep the cursor where it was on a reload. A new page starts at the
        // top unless the page itself put focus on a control (autofocus).
        if self.fresh_page || !self.browse.as_ref().is_some_and(|old| buf.restore_cursor(old)) {
            if let Some(i) = self.focus.as_ref().and_then(|f| buf.find_node(f.key())) {
                buf.pos = i;
            }
        }
        let n = buf.items.len();
        let headings = buf.items.iter().filter(|i| i.info.role == Role::Heading || i.heading.is_some()).count();
        let links = buf.items.iter().filter(|i| i.info.role == Role::Link || i.link.is_some()).count();
        if let Some(menu::Ui::Doc { saved, .. }) = &mut self.ui {
            *saved = Some(buf);
            return;
        }
        if !self.explore {
            self.document_readable = buf.has_reading_content();
            self.update_document_mode();
        }
        self.browse = Some(buf);
        let fresh = std::mem::take(&mut self.fresh_page);
        if self.explore && fresh {
            if !std::mem::take(&mut self.explore_quiet) {
                let opts = self.opts();
                let first = self.browse.as_ref().map(|b| b.speak_move(None, b.pos, &opts)).unwrap_or_default();
                self.say(format!("{n} items. {first}"));
            }
            if let Some(c) = self.retry_cmd.take() {
                self.run_command(c, 0);
            }
            return;
        }
        if self.router.browse_mode.load(Ordering::Relaxed) && fresh {
            let title = self.browse.as_ref().map(|b| b.title.clone()).unwrap_or_default();
            // Focus on the page usually said its title a moment ago.
            let said = self.last_focus_said.as_ref().is_some_and(|(_, t, at)| t.contains(&title) && at.elapsed() < Duration::from_secs(3));
            if !title.is_empty() && !said {
                self.say(title.clone());
            }
            let summary = format!("{title}: {headings} headings, {links} links");
            if !self.last_page_summary.as_ref().is_some_and(|(t, at)| *t == summary && at.elapsed() < Duration::from_secs(3)) {
                self.say(format!("{headings} headings, {links} links"));
            }
            self.last_page_summary = Some((summary, Instant::now()));
            if self.cfg.general.auto_say_all {
                let opts = self.opts();
                if let Some(b) = self.browse.as_mut() {
                    let start = b.pos;
                    for (_, l) in b.lines_from(start, &opts).into_iter().take(5000) {
                        self.speech.speak(l, Priority::Normal);
                    }
                }
            }
        }
        log::debug!("browse ready: {n} items");
        if let Some(c) = self.retry_cmd.take() {
            self.run_command(c, 0);
        }
    }

    // --- changes --------------------------------------------------------

    fn on_value_changed(&mut self, node: Node) {
        if !self.is_focus(&node) {
            if !self.on_watched_change(&node) {
                self.on_background_progress(&node);
            }
            return;
        }
        let info = node.info();
        if is_secret(&info) {
            self.focus_text = node.text();
            self.focus_info = info;
            return;
        }
        if info.role == Role::Terminal || (info.role.is_editable_text() && extra::is_terminal(&self.app_name)) {
            // Coalesce: one read ~60 ms after the redraws stop (at most
            // every 400 ms while output keeps coming), not one per redraw.
            let now = Instant::now();
            let start = self.term_pending.get_or_insert_with(|| (self.focus_text.clone(), now)).1;
            self.term_check = Some((now + TERM_SETTLE).min(start + TERM_MAX_WAIT));
            self.focus_info = info;
            return;
        }
        if info.role.is_editable_text() {
            let new = node.text();
            if let (Some(old), Some(new)) = (self.focus_text.clone(), &new) {
                self.echo_deletion(&old, new);
            }
            if let (Some(old), Some(n)) = (self.focus_text.clone(), new.clone()) {
                self.extra_text_changed(&info, &old, &n);
            }
            self.focus_text = new;
        } else if is_toggle_role(info.role) {
            // One utterance for a label and a state that change together.
            if let Some(t) = self.change_text(&self.focus_info, &info) {
                self.say_now(t);
            }
        } else if matches!(info.role, Role::Slider | Role::ProgressBar | Role::SpinButton | Role::ComboBox | Role::CheckBox | Role::RadioButton | Role::Switch | Role::ToggleButton)
            && (info.value != self.focus_info.value || info.states != self.focus_info.states)
        {
            let t = speak_object(&info, Reason::Change, &self.opts());
            self.say_now(t);
        }
        self.focus_info = info;
    }

    /// A control in the browse buffer changed (a toggle relabelled itself):
    /// the cursor reads the new label and state, not the old ones. Text
    /// changes rebuild the buffer elsewhere; this skips them.
    fn sync_browse_item(&mut self, node: &Node) {
        let key = node.key();
        let Some(i) = self.browse.as_ref().and_then(|b| b.find_node(key)) else { return };
        let role = node.role();
        if role.is_editable_text() || matches!(role, Role::StaticText | Role::Terminal) {
            return;
        }
        let info = node.info();
        if info.role.is_editable_text() {
            return;
        }
        let old = self.browse.as_mut().filter(|b| i < b.items.len()).map(|b| std::mem::replace(&mut b.items[i].info, info.clone()));
        if let Some(old) = old {
            self.note_change(key, &old, &info);
            // A toggle elsewhere on the page or window changed state (Meet's
            // microphone, switched by its shortcut while the cursor is on
            // something else): say so. Only state changes, never labels, and
            // at most one every 400 ms, so "select all" cannot flood.
            let followed = self.is_focus(node) || self.watched.as_ref().is_some_and(|(w, _)| w.key() == key);
            let toggle = matches!(info.role, Role::CheckBox | Role::Switch | Role::ToggleButton);
            if !followed && toggle && !is_secret(&info) && state_change_for(info.role, old.states, info.states).is_some()
                && !self.background_toggle_at.is_some_and(|t| t.elapsed() < Duration::from_millis(400))
            {
                self.background_toggle_at = Some(Instant::now());
                let name = process(&info.name, self.cfg.speech.symbol_level);
                let state = state_change_for(info.role, old.states, info.states).unwrap_or_default();
                self.say_now(if name.is_empty() { state } else { format!("{name}, {state}") });
            }
        }
    }

    /// Starts watching `node` for changes (see `watched`).
    fn watch(&mut self, node: &Node) {
        let info = node.info();
        self.watch_info(node, info);
    }

    /// `watch` with the info already at hand. Only controls whose state or
    /// label the user cares about; never text or containers.
    fn watch_info(&mut self, node: &Node, info: NodeInfo) {
        if is_watchable(info.role) {
            self.watched = Some((node.clone(), info));
        }
    }

    /// Remember that `key` changed (ignoring focus), for `on_activate_check`.
    fn note_change(&mut self, key: u64, old: &NodeInfo, new: &NodeInfo) {
        let strip = |i: &NodeInfo| { let mut i = i.clone(); i.states.remove(States::FOCUSED); i };
        if strip(old) != strip(new) {
            if self.activation_seen.len() >= 64 {
                self.activation_seen.clear();
            }
            self.activation_seen.insert(key);
        }
    }

    /// Speaks what changed on `key`: state changes at once, name or value
    /// changes at most once a second (a ticking label must not flood).
    fn speak_change(&mut self, key: u64, old: &NodeInfo, new: &NodeInfo) {
        let Some(t) = self.change_text(old, new) else { return };
        let state = state_change_for(new.role, old.states, new.states).is_some();
        if !state && self.change_spoken.get(&key).is_some_and(|at| at.elapsed() < Duration::from_secs(1)) {
            return;
        }
        if self.change_spoken.len() >= 64 {
            self.change_spoken.clear();
        }
        self.change_spoken.insert(key, Instant::now());
        self.say_now(t);
    }

    /// One utterance for what differs between two looks at an object: a new
    /// name, a changed state, a new value.
    fn change_text(&self, old: &NodeInfo, new: &NodeInfo) -> Option<String> {
        if is_secret(new) || new.role.is_editable_text() || new.states.contains(States::EDITABLE) {
            return None;
        }
        let mut parts = vec![];
        if old.name != new.name && !new.name.is_empty() {
            let n = process(&new.name, self.cfg.speech.symbol_level);
            if !n.is_empty() {
                parts.push(n);
            }
        }
        if let Some(t) = state_change_for(new.role, old.states, new.states) {
            parts.push(t);
        }
        let valued = matches!(new.role, Role::Slider | Role::ProgressBar | Role::SpinButton | Role::ComboBox) || !new.value.is_empty();
        if valued && old.value != new.value && !new.value.is_empty() {
            parts.push(new.value.clone());
        }
        (!parts.is_empty()).then(|| parts.join(", "))
    }

    /// The focused toggle or button changed: speak it once. False when the
    /// focus is some other kind of control (the caller handles it).
    fn focus_toggle_change(&mut self, node: &Node) -> bool {
        let info = node.info();
        if !is_toggle_role(info.role) {
            return false;
        }
        let (key, old) = (node.key(), self.focus_info.clone());
        self.note_change(key, &old, &info);
        self.speak_change(key, &old, &info);
        if self.watched.as_ref().is_some_and(|(w, _)| w.key() == key) {
            self.watched = Some((node.clone(), info.clone()));
        }
        self.focus_info = info;
        true
    }

    /// A change on the watched object that is not the focus: speak it and
    /// refresh the browse buffer. False when `node` is not watched.
    fn on_watched_change(&mut self, node: &Node) -> bool {
        let key = node.key();
        let Some(old) = self.watched.as_ref().filter(|(w, _)| w.key() == key).map(|(_, i)| i.clone()) else { return false };
        if old.role == Role::ProgressBar {
            return false;
        }
        let new = node.info();
        self.note_change(key, &old, &new);
        self.watched = Some((node.clone(), new.clone()));
        if let Some(b) = self.browse.as_mut() {
            if let Some(i) = b.find_node(key) {
                b.items[i].info = new.clone();
            }
        }
        self.speak_change(key, &old, &new);
        true
    }

    /// Progress bars of the foreground app, every 10% (at most every 2 s).
    fn on_background_progress(&mut self, node: &Node) {
        if !self.cfg.general.announce_progress_bars {
            return;
        }
        if node.role() != Role::ProgressBar {
            return;
        }
        let info = node.info();
        if info.role != Role::ProgressBar || node.app_name() != self.app_name {
            return;
        }
        let Some(pct) = progress_percent(&info.value) else { return };
        let key = node.key();
        let bucket = (pct / 10.0) as i32;
        let prev = self.progress.get(&key).copied();
        let done = pct >= 100.0;
        if prev.is_some_and(|(b, _)| b == bucket) || (!done && prev.is_some_and(|(_, t)| t.elapsed() < Duration::from_secs(2))) {
            return;
        }
        if self.progress.len() >= 32 && prev.is_none() {
            self.progress.clear();
        }
        self.progress.insert(key, (bucket, Instant::now()));
        let text = match (done, info.name.is_empty()) {
            (true, true) => "complete".to_string(),
            (true, false) => format!("{} complete", process(&info.name, self.cfg.speech.symbol_level)),
            (false, true) => format!("{} percent", pct as i32),
            (false, false) => format!("{} {} percent", process(&info.name, self.cfg.speech.symbol_level), pct as i32),
        };
        self.say(text);
    }

    /// Reads what changed in the terminal once its redraws settled.
    fn flush_terminal(&mut self) {
        let Some((old, _)) = self.term_pending.take() else { return };
        let Some(f) = self.focus.clone() else { return };
        let Some(new) = f.text() else { return };
        let info = f.info();
        if let Some(old) = old.filter(|o| !self.own_console && (o.text != new.text || o.caret != new.caret)) {
            let recall = self.last_key.is_some_and(|(g, t)| t.elapsed() < Duration::from_millis(900) && is_line_recall(&g));
            if recall {
                // History (Up/Down, control+P/N/R) or completion (Tab): the
                // new command line, or just what completion added.
                let (was, now) = (caret_line(&old, false), caret_line(&new, false));
                if was != now {
                    let tab = self.last_key.is_some_and(|(g, _)| g.key == Key::Tab);
                    let said = match now.strip_prefix(was.as_str()) {
                        Some(added) if tab && !added.trim().is_empty() => added.to_string(),
                        _ => now,
                    };
                    let t = process(said.trim(), self.cfg.speech.symbol_level);
                    self.say_now(if t.is_empty() { "blank".into() } else { t });
                }
            } else {
                self.echo_deletion(&old, &new);
                self.extra_text_changed(&info, &old, &new);
            }
        }
        self.focus_text = Some(new);
        self.focus_info = info;
    }

    fn on_caret(&mut self, node: Node) {
        if !self.is_focus(&node) {
            return;
        }
        if self.focus_info.role == Role::Terminal {
            // Terminals move the cursor as they print, recall history or
            // complete: let the settled text decide what to say.
            let now = Instant::now();
            let changed = self.term_pending.is_some() || self.last_key.is_some_and(|(g, t)| t.elapsed() < Duration::from_millis(700) && is_line_recall(&g));
            if changed || node.text().zip(self.focus_text.as_ref()).is_some_and(|(n, o)| n.text != o.text) {
                let start = self.term_pending.get_or_insert_with(|| (self.focus_text.clone(), now)).1;
                self.term_check = Some((now + TERM_SETTLE).min(start + TERM_MAX_WAIT));
                return;
            }
        }
        let Some(new) = node.text() else { return };
        let old = self.focus_text.replace(new.clone());
        if let Some(o) = &old {
            // Some apps report a deletion only as a caret move.
            self.echo_deletion(o, &new);
        }
        // Protected field: stay silent, keep the review cursor and braille off its text.
        if is_secret(&node.info()) {
            return;
        }
        let Some((g, t)) = self.last_key else { return };
        if t.elapsed() > Duration::from_millis(800) {
            return;
        }
        let v = TextView::new(&new.text);
        // Selection changes (shift+arrows) are announced as selected/unselected text.
        if let Some(old) = &old {
            // Typing a capital letter also holds shift: only a real (non-empty)
            // selection before or after counts.
            let real = |s: (usize, usize)| s.0 != s.1;
            if old.selection != new.selection && g.mods.has(Mods::SHIFT) && (real(old.selection) || real(new.selection)) {
                let (oa, ob) = old.selection;
                let (na, nb) = new.selection;
                let grew = (nb - na) > (ob - oa);
                let (a, b) = if grew {
                    if na < oa { (na, oa) } else { (ob, nb) }
                } else if na > oa {
                    (oa, na)
                } else {
                    (nb, ob)
                };
                let delta = v.slice(a, b);
                if !delta.is_empty() {
                    let d = if delta.chars().count() == 1 { char_name(delta.chars().next().unwrap()) } else { delta };
                    self.say_now(format!("{d} {}", if grew { "selected" } else { "unselected" }));
                }
                return;
            }
        }
        let unit = match g.key {
            Key::Up | Key::Down | Key::PageUp | Key::PageDown => Unit::Line,
            Key::Home | Key::End if g.mods.has(Mods::CTRL) || g.mods.has(Mods::META) => Unit::Line,
            Key::Left | Key::Right if g.mods.has(Mods::ALT) || g.mods.has(Mods::CTRL) => Unit::Word,
            Key::Left | Key::Right | Key::Home | Key::End => Unit::Char,
            _ => return,
        };
        // macOS command+left/right moves to line boundaries.
        let unit = if matches!(g.key, Key::Left | Key::Right) && g.mods.has(Mods::META) { Unit::Line } else { unit };
        match unit {
            Unit::Char => match v.char_at(new.caret) {
                Some('\n') | None => self.say_now("blank"),
                Some(c) => self.say_char(c),
            },
            _ => {
                // macOS and GTK move forward to the end of the word, where the
                // word "at" the caret is the following space: read the word passed.
                let at_word_end = unit == Unit::Word
                    && old.as_ref().is_some_and(|o| o.text == new.text && new.caret > o.caret)
                    && v.char_at(new.caret).is_none_or(|c| !c.is_alphanumeric())
                    && v.char_at(new.caret - 1).is_some_and(char::is_alphanumeric);
                let t = v.unit_text(if at_word_end { new.caret - 1 } else { new.caret }, unit);
                if t.trim().is_empty() {
                    self.say_now("blank");
                } else if is_symbols_only(&t) {
                    self.say_now(spell(t.trim()));
                } else {
                    let p = process(&t, self.cfg.speech.symbol_level);
                    self.say_now(p);
                }
            }
        }
        let line = v.unit_text(new.caret, Unit::Line);
        let (ls, _) = v.unit_range(new.caret, Unit::Line);
        self.braille_show(&line, Some(new.caret - ls));
        self.review.load(node.key(), new.text, new.caret);
    }

    pub(super) fn check_keyboard_selection(&mut self) {
        self.selection_check = None;
        if self.ui.is_none() && !self.router.sleeping.load(Ordering::Relaxed) && !self.router.browse_mode.load(Ordering::Relaxed) {
            if let Some(owner) = self.selection_owner.clone() {
                if is_empty_collection(&owner) {
                    // Arrows in an empty list (an empty folder in an Open
                    // dialog): say so rather than nothing.
                    return self.say_now("empty");
                }
                let mut selected = owner.selected_items().unwrap_or_default();
                if selected.is_empty() && owner.child_count() <= 2000 {
                    // Some views (icon views in Open and Save dialogs) leave
                    // their selection list empty and mark only the item.
                    selected = owner.children().into_iter().filter(|k| k.info().states.contains(States::SELECTED)).collect();
                }
                if !selected.is_empty() {
                    self.speak_selection(&owner, selected);
                }
            }
        }
    }

    fn on_selection_changed(&mut self, node: Node) {
        if self.ui.is_some() {
            return;
        }
        let owner = match &self.selection_owner {
            Some(owner) if owner.key() == node.key() || self.is_focus(&node)
                || node.parent().is_some_and(|p| p.key() == owner.key()) => owner.clone(),
            _ if self.is_focus(&node) || self.focus_ancestors.contains(&node.key()) => node,
            _ => return,
        };
        let selected = match owner.selected_items() {
            Some(v) => v,
            None => {
                let kids = owner.children();
                if kids.len() > 2000 { return; }
                kids.into_iter().filter(|k| k.info().states.contains(States::SELECTED)).collect()
            }
        };
        self.speak_selection(&owner, selected);
    }

    fn speak_selection(&mut self, node: &Node, selected: Vec<Node>) {
        let keys: Vec<_> = selected.iter().map(|n| n.key()).collect();
        let owner_key = node.key();
        let last = self.last_selection.as_ref().filter(|(k, _)| *k == owner_key).map(|(_, keys)| keys);
        if last == Some(&keys) {
            return;
        }
        let sel = last.and_then(|previous| {
            let previous: std::collections::HashSet<_> = previous.iter().copied().collect();
            selected.iter().rev().find(|n| !previous.contains(&n.key()))
        }).or_else(|| selected.last()).cloned();
        self.last_selection = Some((owner_key, keys));
        let Some(sel) = sel else { return };
        self.router.nav_pending.store(false, Ordering::Relaxed);
        if selected.len() > 1 {
            self.say_now(format!("{}, {} items selected", item_name(&sel), selected.len()));
            self.navigator = Some(sel);
            return;
        }
        let mut info = sel.info();
        if info.name.is_empty() || matches!(info.role, Role::Row | Role::TreeItem) {
            info.name = item_label(&sel);
        }
        if matches!(info.role, Role::Group | Role::Unknown | Role::Image | Role::Cell) {
            // Icon views: the item is the file, not "grouping" or "graphic".
            info.role = Role::ListItem;
        }
        if self.router.file_manager.load(Ordering::Relaxed) {
            // File lists: "apple.txt, 2 bytes, Plain Text, 2 of 5". The row
            // role and "level 1" are noise; only folders that are open say
            // "expanded".
            if info.role == Role::TreeItem {
                info.role = Role::ListItem;
            }
            info.states.remove(States::COLLAPSED);
            info.level = None;
        }
        if info.position.is_none() && node.child_count() <= 2000 {
            let kids = node.children();
            if let Some(i) = kids.iter().position(|k| k.key() == sel.key()) {
                info.position = Some((i as u32 + 1, kids.len() as u32));
            }
        }
        let t = speak_object(&info, Reason::Focus, &self.opts());
        self.say_now(t);
        self.navigator = Some(sel);
    }

    fn on_typed(&mut self, c: char) {
        if self.router.file_manager.load(Ordering::Relaxed) {
            // Finder's type-ahead changes the selection. Speak the matched file.
            return;
        }
        if self.cfg.keyboard.speak_typed_chars && !self.focus_info.role.eq(&Role::PasswordEdit) {
            let t = char_name(c);
            match self.cap_pitch(c) {
                Some(p) => {
                    self.viewer(&t);
                    self.speech.speak_pitched(t, Priority::Normal, 0, false, Some(p));
                }
                None => self.say(t),
            }
        }
        if c.is_alphanumeric() || c == '\'' {
            self.typed_word.push(c);
        } else {
            if self.cfg.keyboard.speak_typed_words && !self.typed_word.is_empty() && self.focus_info.role != Role::PasswordEdit {
                let w = std::mem::take(&mut self.typed_word);
                self.say(w);
            }
            self.typed_word.clear();
        }
        if c == '\n' {
            self.typed_word.clear();
        }
    }

    // --- commands -------------------------------------------------------

    pub fn run_command(&mut self, cmd: Command, repeat: u32) {
        use Command::*;
        if self.extra_command(cmd, repeat) {
            return;
        }
        // A browse-mode key with no page read yet (still loading, or the
        // browser replaced the page): read it now and run the key when it is
        // ready, instead of doing nothing.
        if cmd.category() == "browseMode"
            && !matches!(cmd, ToggleBrowseMode | ToggleLetterNavigation | BrowseRefresh | ExitFocusMode)
            && self.browse.is_none()
            && self.router.browse_mode.load(Ordering::Relaxed)
        {
            let root = self.browse_root.clone().or_else(|| self.platform.foreground_window().and_then(|w| find_role(&w, Role::WebArea, 12)));
            match root {
                Some(r) => {
                    self.start_browse_build(r, false);
                    self.retry_cmd = Some(cmd);
                }
                None => self.answer("no page here"),
            }
            return;
        }
        if cmd.category() == "browseMode" && cmd != BrowseRefresh {
            self.refresh_if_stale();
        }
        log::debug!("command {cmd:?} x{}", repeat + 1);
        match cmd {
            Quit => {
                self.sound(Earcon::Exit);
                self.answer("Speechyaap exiting");
                self.speech.wait_idle(Duration::from_millis(1500));
                self.exit_code = Some(0);
            }
            Restart => {
                self.answer("Restarting Speechyaap");
                self.speech.wait_idle(Duration::from_millis(1500));
                self.exit_code = Some(3);
            }
            ShowMenu => self.open_menu(),
            SaveConfig => match self.cfg.save(&self.cfg_path) {
                Ok(()) => self.answer("Configuration saved"),
                Err(e) => self.answer(format!("Could not save configuration: {e}")),
            },
            RevertConfig => {
                if repeat >= 1 {
                    self.cfg = Config::default();
                    self.answer("Configuration reset to factory defaults");
                } else {
                    let (c, err) = Config::load(&self.cfg_path);
                    self.cfg = c;
                    self.answer(err.unwrap_or_else(|| "Configuration restored from disk".into()));
                }
                self.apply_speech_settings();
            }
            InputHelp => {
                let on = !self.router.input_help.load(Ordering::Relaxed);
                self.router.input_help.store(on, Ordering::Relaxed);
                self.toggle_sound(on);
                self.answer(if on { "input help on" } else { "input help off" });
            }
            PassNextKey => {
                self.router.set_pass_next();
                self.answer("pass next key through");
            }
            SpeakCommandKeys => {
                self.cfg.keyboard.speak_command_keys ^= true;
                let on = self.cfg.keyboard.speak_command_keys;
                self.answer(format!("speak command keys {}", if on { "on" } else { "off" }));
            }
            SpeakTypedChars => {
                self.cfg.keyboard.speak_typed_chars ^= true;
                let on = self.cfg.keyboard.speak_typed_chars;
                self.answer(format!("speak typed characters {}", if on { "on" } else { "off" }));
            }
            SpeakTypedWords => {
                self.cfg.keyboard.speak_typed_words ^= true;
                let on = self.cfg.keyboard.speak_typed_words;
                self.answer(format!("speak typed words {}", if on { "on" } else { "off" }));
            }
            ToggleKeyboardLayout => self.answer("Speechyaap uses one universal layout on every system, no switching is needed"),
            DateTime => {
                let now = chrono::Local::now();
                let t = if repeat == 0 { now.format("%-I:%M %p").to_string() } else { now.format("%A, %B %-d, %Y").to_string() };
                self.answer(t);
            }
            Battery => {
                let t = match self.platform.battery() {
                    None => "no system battery".to_string(),
                    Some(b) => {
                        let mut parts = vec![];
                        if let Some(p) = b.percent {
                            parts.push(format!("{p} percent"));
                        }
                        parts.push(if b.charging { "charging".into() } else if b.on_ac { "plugged in".into() } else { "on battery".to_string() });
                        if let Some(m) = b.minutes_left.filter(|m| *m > 0 && !b.on_ac) {
                            parts.push(format!("{} hours {} minutes remaining", m / 60, m % 60));
                        }
                        parts.join(", ")
                    }
                };
                self.answer(t);
            }
            Title => {
                let title = self.platform.foreground_window().map(|w| w.info().name).filter(|t| !t.is_empty()).unwrap_or_else(|| self.platform.foreground_app());
                match repeat {
                    0 => self.answer(if title.is_empty() { "no title".to_string() } else { title }),
                    1 => self.answer(spell(&title)),
                    _ => {
                        self.platform.set_clipboard_text(&title);
                        self.answer("title copied to clipboard");
                    }
                }
            }
            ReadForeground => {
                let Some(w) = self.platform.foreground_window() else { return self.answer("no foreground window") };
                let buf = BrowseBuffer::build(&w);
                self.speech.cancel();
                let title = w.info().name;
                self.say(title.clone());
                let opts = self.opts();
                for (_, line) in buf.lines_from(0, &opts).into_iter().take(300) {
                    self.say(line);
                }
            }
            CurrentFocus => match self.platform.focused().or_else(|| self.focus.clone()) {
                Some(f) => {
                    let info = f.info();
                    let t = if repeat == 0 { speak_object(&info, Reason::Query, &self.opts()) } else { spell(&info.name) };
                    self.answer(t);
                }
                None => self.answer("no focus"),
            },
            CurrentLine => {
                if self.focus.as_ref().is_some_and(|f| is_secret(&f.info())) {
                    return self.answer("protected");
                }
                let Some(t) = self.focus.as_ref().and_then(|f| f.text()) else {
                    return self.answer("not in a text field");
                };
                let line = TextView::new(&t.text).unit_text(t.caret, Unit::Line);
                let out = match repeat {
                    0 if line.trim().is_empty() => "blank".to_string(),
                    0 => process(&line, self.cfg.speech.symbol_level),
                    1 => spell(&line),
                    _ => spell_phonetic(&line),
                };
                self.answer(out);
            }
            CurrentSelection if self.router.file_manager.load(Ordering::Relaxed) => {
                let items = self.selection_owner.as_ref().and_then(|f| f.selected_items()).unwrap_or_default();
                let names: Vec<String> = items.iter().take(20).map(item_name).collect();
                let t = match items.len() {
                    0 => "nothing selected".to_string(),
                    1 => format!("{} selected", names[0]),
                    _ => format!("{} items selected: {}", items.len(), names.join(", ")),
                };
                self.answer(t);
            }
            CurrentSelection => {
                if self.focus.as_ref().is_some_and(|f| is_secret(&f.info())) {
                    return self.answer("protected");
                }
                let sel = self.focus.as_ref().and_then(|f| f.text()).map(|t| TextView::new(&t.text).slice(t.selection.0, t.selection.1)).unwrap_or_default();
                if sel.is_empty() {
                    self.answer("no selection");
                } else {
                    let n = sel.chars().count();
                    let t = if n > 500 { format!("{} ... {n} characters selected", sel.chars().take(200).collect::<String>()) } else { format!("{sel} selected") };
                    self.answer(t);
                }
            }
            SayAll => self.say_all(),
            StatusBar => {
                let found = self.platform.foreground_window().and_then(|w| find_role(&w, Role::StatusBar, 5));
                match found {
                    Some(sb) => {
                        let text = collect_text(&sb);
                        match repeat {
                            0 => self.answer(text),
                            1 => self.answer(spell(&text)),
                            _ => {
                                self.platform.set_clipboard_text(&text);
                                self.answer("status bar copied");
                            }
                        }
                    }
                    None => self.answer("no status bar found"),
                }
            }
            Clipboard => match self.platform.clipboard_text() {
                Some(t) if t.is_empty() => self.answer("clipboard is empty"),
                Some(t) if t.chars().count() > 1024 => {
                    let n = t.chars().count();
                    self.answer(format!("clipboard contains a large amount of text, {n} characters. {}", t.chars().take(300).collect::<String>()))
                }
                Some(t) => self.answer(t),
                None => self.answer("clipboard does not contain text"),
            },
            Formatting => self.answer("formatting information is not yet available for this control"),
            LinkDestination => {
                let url = self
                    .browse
                    .as_ref()
                    .and_then(|b| b.current())
                    .map(|i| i.info.url.clone())
                    .filter(|u| !u.is_empty())
                    .or_else(|| self.navigator.as_ref().map(|n| n.info().url).filter(|u| !u.is_empty()));
                self.answer(url.unwrap_or_else(|| "not a link".into()));
            }
            CaretLocation => {
                let Some(t) = self.focus.as_ref().and_then(|f| f.text()) else { return self.answer("no caret") };
                let (l, c) = TextView::new(&t.text).line_col(t.caret);
                self.answer(format!("line {l}, column {c}"));
            }
            AppModuleInfo => {
                let app = self.platform.foreground_app();
                self.answer(format!("{app}, on {}", self.platform.name()));
            }
            DevInfo => {
                let info = self
                    .navigator
                    .as_ref()
                    .map(|n| {
                        let i = n.info();
                        if is_secret(&i) {
                            format!("protected field (contents redacted)\nrole: {:?}\nname: {}\nlength: {}", i.role, i.name, i.value.chars().count())
                        } else {
                            n.dev_info()
                        }
                    })
                    .unwrap_or_else(|| "no navigator object".into());
                log::info!("developer info:\n{info}");
                self.platform.set_clipboard_text(&info);
                self.answer("developer info for navigator object copied to clipboard and logged");
            }
            StopSpeech => self.speech.cancel(),
            PauseSpeech => {
                self.paused = !self.paused;
                self.speech.pause(self.paused);
            }
            CycleSpeechMode => {
                let next = self.speech.mode().next();
                if next == SpeechMode::Off {
                    self.answer("speech mode off");
                    self.speech.wait_idle(Duration::from_secs(2));
                    self.speech.set_mode(next);
                } else {
                    self.speech.set_mode(next);
                    self.answer(format!("speech mode {}", next.label()));
                }
            }
            CycleSymbolLevel => {
                self.cfg.speech.symbol_level = self.cfg.speech.symbol_level.next();
                let l = self.cfg.speech.symbol_level.label();
                self.answer(format!("symbol level {l}"));
            }
            SynthSettingNext | SynthSettingPrev => {
                let n = RING.len();
                self.ring_idx = if cmd == SynthSettingNext { (self.ring_idx + 1) % n } else { (self.ring_idx + n - 1) % n };
                let t = self.ring_text();
                self.answer(t);
            }
            SynthSettingInc | SynthSettingDec => self.ring_change(cmd == SynthSettingInc),
            SynthSettingIncLarge | SynthSettingDecLarge => self.ring_change_by(cmd == SynthSettingIncLarge, 20),
            HistoryPrev | HistoryNext => match self.speech.history_step(cmd == HistoryPrev) {
                Some(t) => self.speech.speak_history_entry(&t),
                None => self.speech.speak_history_entry("no speech history"),
            },
            HistoryCopy => {
                let last = self.speech.history_step(true).unwrap_or_default();
                self.platform.set_clipboard_text(&last);
                self.speech.speak_history_entry("copied last spoken message");
            }
            SpeechViewer => {
                if self.speech_viewer.take().is_some() {
                    self.answer("speech viewer off");
                } else {
                    let p = crate::logger::log_dir().join("speech-viewer.txt");
                    self.speech_viewer = std::fs::OpenOptions::new().create(true).append(true).open(&p).ok();
                    self.answer(format!("speech viewer on, writing to {}", p.display()));
                }
            }
            NavCurrent => match self.navigator.clone() {
                Some(n) => {
                    let info = n.info();
                    let t = if repeat == 0 { speak_object(&info, Reason::Navigator, &self.opts()) } else { spell(&info.name) };
                    self.answer(t);
                }
                None => self.answer("no navigator object"),
            },
            NavParent | NavFirstChild | NavNext | NavPrev => {
                let boundary = match cmd {
                    NavParent => "no parent",
                    NavFirstChild => "no children",
                    NavNext => "no next",
                    _ => "no previous",
                };
                let next = self.navigator.as_ref().and_then(|n| object_step(n, cmd, self.cfg.general.simple_review));
                self.set_navigator(next, boundary);
            }
            NavNextInFlow | NavPrevInFlow => {
                let fwd = cmd == NavNextInFlow;
                let root = self.platform.foreground_window();
                let start = self.navigator.clone().or_else(|| self.platform.focused()).or_else(|| root.clone());
                let found = start.and_then(|s| flow_step(&s, fwd, root.as_ref()));
                if found.is_none() {
                    self.sound(Earcon::Error);
                }
                self.set_navigator(found, if fwd { "bottom" } else { "top" });
            }
            NavToMouse => {
                let n = self.platform.mouse_position().and_then(|(x, y)| self.platform.element_at(x, y));
                self.set_navigator(n, "no object under the mouse");
            }
            SleepMode => {
                let app = self.platform.foreground_app();
                let app = if app.is_empty() { self.app_name.clone() } else { app };
                let on = !self.sleep_apps.contains(&app);
                if on {
                    self.sleep_apps.insert(app.clone());
                } else {
                    self.sleep_apps.remove(&app);
                }
                self.router.sleeping.store(on, Ordering::Relaxed);
                self.toggle_sound(!on);
                self.speech.speak_on_demand(if on { "sleep mode on" } else { "sleep mode off" });
            }
            RepeatLast => {
                let last = self.speech.last_spoken().unwrap_or_default();
                if repeat >= 1 {
                    self.platform.set_clipboard_text(&last);
                    self.speech.speak_history_entry("copied to clipboard");
                } else if last.is_empty() {
                    self.answer("nothing spoken yet");
                } else {
                    // Not re-recorded, so pressing it again repeats the same thing.
                    self.speech.speak_history_entry(&last);
                }
            }
            Shortcut => {
                let f = self.platform.focused().or_else(|| self.focus.clone());
                let sc = f.map(|n| n.info().shortcut).unwrap_or_default();
                self.answer(if sc.is_empty() { "no shortcut key".to_string() } else { sc });
            }
            Find => {
                let (platform, tx, last) = (self.platform.clone(), self.tx.clone(), self.find_text.clone());
                let _ = std::thread::Builder::new().name("find".into()).spawn(move || {
                    let msg = if last.is_empty() { "Type the text you want to find".to_string() } else { format!("Type the text you want to find (last: {last})") };
                    if let Some(t) = platform.prompt_text("Speechyaap Find", &msg).filter(|t| !t.trim().is_empty()) {
                        let _ = tx.send(AppEvent::FindText(t));
                    }
                });
            }
            AddPronunciation => {
                let (platform, tx) = (self.platform.clone(), self.tx.clone());
                let _ = std::thread::Builder::new().name("pronunciation".into()).spawn(move || {
                    let msg = "Type a word, an equals sign, and how to say it. For example: GIF = jif. Leave the part after the equals sign empty to remove a word.";
                    if let Some(t) = platform.prompt_text("Speechyaap Pronunciation", msg).filter(|t| !t.trim().is_empty()) {
                        let _ = tx.send(AppEvent::Pronunciation(t));
                    }
                });
            }
            FindNext | FindPrev => {
                if self.find_text.is_empty() {
                    return self.run_command(Find, 0);
                }
                self.find(cmd == FindNext);
            }
            ScreenCurtainState => self.answer(if self.curtain { "screen curtain on" } else { "screen curtain off" }),
            NavToFocus => {
                let f = self.platform.focused().or_else(|| self.focus.clone());
                self.set_navigator(f, "no focus");
            }
            FocusToNav => {
                let ok = self.navigator.as_ref().is_some_and(|n| n.set_focus());
                if !ok {
                    self.answer("cannot focus this object");
                }
            }
            Activate if self.navigator.is_some() && !self.router.in_document.load(Ordering::Relaxed) => {
                let n = self.navigator.clone().unwrap();
                let role = n.info().role;
                self.activate_checked(&n, role);
            }
            Activate => {
                let Some(n) = self.navigator.clone() else { return self.answer("no action") };
                let info = n.info();
                if info.bounds.is_none() {
                    if !n.activate() {
                        self.answer("no action");
                    }
                    return;
                }
                // Press, then make sure something happened (else click).
                self.activate_checked(&n, info.role);
            }
            ToggleSimpleReview => {
                self.cfg.general.simple_review ^= true;
                let on = self.cfg.general.simple_review;
                self.answer(format!("simple review mode {}", if on { "on" } else { "off" }));
            }
            ReviewTop | ReviewBottom | ReviewPrevLine | ReviewNextLine | ReviewCurrentLine | ReviewPrevWord | ReviewNextWord | ReviewCurrentWord
            | ReviewPrevChar | ReviewNextChar | ReviewCurrentChar | ReviewStartOfLine | ReviewEndOfLine => self.review_cmd(cmd, repeat),
            ReviewSayAll => {
                let v = self.review.view();
                let start = self.review.offset;
                self.speech.cancel();
                let mut off = start;
                let mut lines = vec![];
                loop {
                    lines.push(v.unit_text(off, Unit::Line));
                    match v.step(off, Unit::Line, true) {
                        Some(n) if lines.len() < 2000 => off = n,
                        _ => break,
                    }
                }
                for l in lines.into_iter().filter(|l| !l.trim().is_empty()) {
                    let p = process(&l, self.cfg.speech.symbol_level);
                    self.say(p);
                }
            }
            ReviewMarkStart => {
                self.review.mark = Some(self.review.offset);
                self.answer("start marked");
            }
            ReviewCopy => match self.review.mark {
                Some(m) => {
                    let (a, b) = if m <= self.review.offset { (m, self.review.offset + 1) } else { (self.review.offset, m + 1) };
                    let t = self.review.view().slice(a, b);
                    self.platform.set_clipboard_text(&t);
                    self.answer("copied to clipboard");
                }
                None => self.answer("no start marker set"),
            },
            ToggleBrowseMode => {
                if self.explore && self.router.browse_mode.load(Ordering::Relaxed) {
                    // Leave explore mode: the app's own keys again.
                    self.explore = false;
                    self.explore_auto = false;
                    self.explore_declined = self.window_key;
                    self.clear_document();
                    self.sound(Earcon::FocusMode);
                    return self.answer("explore mode off");
                }
                log::debug!(
                    "toggle: in_document={} browse={} building={} mode={} forced={}",
                    self.router.in_document.load(Ordering::Relaxed),
                    self.browse.is_some(),
                    self.browse_building.is_some(),
                    self.router.browse_mode.load(Ordering::Relaxed),
                    self.focus_mode_forced
                );
                if !self.router.in_document.load(Ordering::Relaxed) || (self.browse.is_none() && self.browse_building.is_none()) {
                    let win = self.platform.foreground_window();
                    // In a browser, jump into the page.
                    if is_browser(&self.app_name) {
                        if let Some(d) = win.as_ref().and_then(|w| find_role(w, Role::WebArea, 12)) {
                            self.enter_document(d);
                            self.browse_requested = true;
                            self.focus_needs_keys = false;
                            self.router.escape_to_browse.store(true, Ordering::Relaxed);
                            // Browse mode is what the user asked for.
                            if !self.router.browse_mode.swap(true, Ordering::Relaxed) {
                                self.sound(Earcon::BrowseMode);
                            }
                            return self.answer("browse mode");
                        }
                    }
                    // Any other app: explore the whole window like a page.
                    let Some(w) = win else { return self.answer("no window to explore") };
                    return self.start_explore(w, false);
                }
                self.browse_requested = true;
                let on = !self.router.browse_mode.load(Ordering::Relaxed);
                self.router.escape_to_browse.store(on, Ordering::Relaxed);
                self.router.browse_mode.store(on, Ordering::Relaxed);
                self.focus_mode_forced = !on;
                self.focus_needs_keys = false;
                self.sound(if on { Earcon::BrowseMode } else { Earcon::FocusMode });
                self.answer(if on { "browse mode" } else { "focus mode" });
            }
            ToggleLetterNavigation => {
                let was_on = self.router.letter_navigation.fetch_xor(true, Ordering::Relaxed);
                self.answer(if was_on { "Letter navigation off. Character shortcuts go to the application." } else { "Letter navigation on" });
            }
            ElementsList => self.elements_list(),
            GoToTypingField | LastListItem | FirstListItem => self.fast_nav(cmd),
            ActionsMenu => self.actions_menu(),
            DockMenu => self.shell_menu("dock", repeat),
            MenuBar => self.shell_menu("menubar", repeat),
            ListItems => self.list_items(),
            VoiceMessage => self.voice_message(),
            BrowseNextLine | BrowsePrevLine | BrowseTop | BrowseBottom | BrowsePageDown | BrowsePageUp => {
                let opts = self.opts();
                let Some(b) = self.browse.as_mut() else { return };
                let from = b.pos;
                let moved = match cmd {
                    BrowseNextLine => b.move_line(true),
                    BrowsePrevLine => b.move_line(false),
                    BrowsePageDown => b.move_lines(true, 20),
                    BrowsePageUp => b.move_lines(false, 20),
                    BrowseTop => {
                        b.pos = 0;
                        b.move_line(false);
                        if b.items.first().is_some_and(|i| i.marker) {
                            b.move_line(true);
                        }
                        true
                    }
                    _ => {
                        b.pos = b.items.len().saturating_sub(1);
                        if b.items.last().is_some_and(|i| i.marker) {
                            b.move_line(false);
                        }
                        true
                    }
                };
                if !moved {
                    let edge = if matches!(cmd, BrowseNextLine | BrowsePageDown) { "bottom" } else { "top" };
                    let line = b.line_text(b.pos, &opts);
                    self.sound(Earcon::Error);
                    return self.say_now(format!("{edge}, {line}"));
                }
                let text = b.speak_move(Some(from), b.pos, &opts);
                let line = b.plain_text(b.pos);
                self.after_browse_move();
                self.say_now(text);
                self.braille_show(&line, None);
            }
            BrowseNextChar | BrowsePrevChar if self.adjust_slider(cmd == BrowseNextChar) => {}
            BrowseNextChar | BrowsePrevChar | BrowseNextWord | BrowsePrevWord | BrowseLineStart | BrowseLineEnd => self.browse_in_line(cmd),
            BrowseCopy => {
                let Some(b) = &self.browse else { return };
                let t = b.plain_text(b.pos);
                self.platform.set_clipboard_text(&t);
                self.answer("copied to clipboard");
            }
            ContainerEnd | ContainerStart => {
                let opts = self.opts();
                let Some(b) = self.browse.as_mut() else { return };
                let from = b.pos;
                match b.container_jump(cmd == ContainerEnd) {
                    Some(_) => {
                        let t = b.speak_move(Some(from), b.pos, &opts);
                        self.after_browse_move();
                        self.say_now(t);
                    }
                    None => self.say_now("not in a container"),
                }
            }
            TableNextCol | TablePrevCol | TableNextRow | TablePrevRow => {
                let opts = self.opts();
                let Some(b) = self.browse.as_mut() else { return };
                let from = b.pos;
                let (dr, dc) = match cmd {
                    TableNextCol => (0, 1),
                    TablePrevCol => (0, -1),
                    TableNextRow => (1, 0),
                    _ => (-1, 0),
                };
                match b.table_move(dr, dc) {
                    Ok(()) => {
                        let t = b.speak_move(Some(from), b.pos, &opts);
                        self.after_browse_move();
                        self.say_now(t);
                    }
                    Err(e) => {
                        self.sound(Earcon::Error);
                        self.say_now(e);
                    }
                }
            }
            BrowseRefresh => match self.browse_root.clone() {
                Some(r) => {
                    self.built_at = None;
                    self.start_browse_build(r, true);
                    if repeat != 1000 {
                        self.answer("refreshed");
                    }
                }
                None if repeat == 1000 => {}
                None => self.answer("not in a document"),
            },
            ExitFocusMode => {
                // Escape belongs to the app unless browse mode is in use here:
                // apps built from web views (VS Code, Slack) use Escape all
                // the time, and switching to browse mode there would swallow
                // every letter typed afterwards.
                if !self.router.escape_to_browse.load(Ordering::Relaxed) {
                    return;
                }
                self.focus_mode_forced = false;
                self.focus_needs_keys = false;
                self.auto_field = false;
                self.router.browse_mode.store(true, Ordering::Relaxed);
                self.mode_sound(true);
                if !self.cfg.general.mode_sounds {
                    // No mode name: a short cue that arrows read again.
                    self.answer("reading");
                }
            }
            BrowseActivate => {
                self.own_action_at = Some(Instant::now());
                let item = self.browse.as_ref().and_then(|b| b.current().cloned());
                let Some(item) = item else { return };
                let Some(node) = item.node else { return };
                if control_needs_keys(&item.info, false) {
                    // NVDA: enter on a field hands the keyboard to it.
                    if !self.enter_field(&node, &item.info) {
                        self.sound(Earcon::Error);
                        return self.answer("The field did not accept focus");
                    }
                    self.quiet_focus = None;
                    if !is_text_field(&item.info) {
                        self.auto_field = false;
                    }
                } else {
                    // Pressing things changes the page or app; re-read it shortly.
                    let tx = self.tx.clone();
                    std::thread::spawn(move || {
                        for ms in [700, 1300] {
                            std::thread::sleep(Duration::from_millis(ms));
                            let _ = tx.send(AppEvent::Command { cmd: Command::BrowseRefresh, repeat: 1000 });
                        }
                    });
                    // A heading holding a link: Enter follows the link.
                    let (node, role) = match item.link.clone() {
                        Some(l) => (l, Role::Link),
                        None => (node, item.info.role),
                    };
                    let item_role = role;
                    // Text inside a link: activate the link itself.
                    let (node, role) = if item.in_link && item_role != Role::Link {
                        let mut cur = node.parent();
                        let mut link = None;
                        for _ in 0..5 {
                            let Some(c) = cur else { break };
                            if c.info().role == Role::Link {
                                link = Some(c);
                                break;
                            }
                            cur = c.parent();
                        }
                        match link {
                            Some(l) => (l, Role::Link),
                            None => (node, item_role),
                        }
                    } else {
                        (node, item_role)
                    };
                    // Links: give the browser real focus on the link and press
                    // a real Enter, exactly as a keyboard user would. Pages
                    // handle that reliably (single-page apps, router links,
                    // script handlers), where an accessibility "press" is
                    // sometimes ignored.
                    if role == Role::Link && self.press_enter_on(&node) {
                        return;
                    }
                    // Focus first so the page sees a real activation target.
                    if matches!(role, Role::Link | Role::Button | Role::ToggleButton | Role::MenuButton | Role::CheckBox | Role::RadioButton | Role::Switch | Role::Tab) {
                        // The cursor already read it: the focus that follows is ours.
                        self.quiet_focus = Some((node.key(), Instant::now()));
                        node.set_focus();
                    }
                    // The change itself is announced by the watch on the node.
                    if self.explore || matches!(role, Role::Button | Role::ToggleButton | Role::CheckBox | Role::RadioButton | Role::Switch) {
                        self.activate_checked(&node, role);
                    } else if !node.activate() {
                        self.watch(&node);
                        if let Some(b) = item.info.bounds.or_else(|| node.info().bounds) {
                            let (x, y) = b.center();
                            let _ = self.platform.inject(&SyntheticInput::Click { x, y, button: MouseButton::Left });
                        }
                    } else {
                        self.watch(&node);
                    }
                }
            }
            c if is_quick_nav(c) => {
                let opts = self.opts();
                let Some(b) = self.browse.as_mut() else { return };
                let from = b.pos;
                match b.quick_nav(c) {
                    Some(found) => {
                        let text = b.speak_found(found, Some(from), &opts);
                        let line = b.plain_text(b.pos);
                        self.after_browse_move();
                        // E, E, E moves through fields: letters stay quick
                        // navigation here (Enter or an arrow makes it typeable).
                        self.router.on_field.store(false, Ordering::Relaxed);
                        self.say_now(text);
                        self.braille_show(&line, None);
                    }
                    None if self.retry_cmd.is_none() && (self.browse_building.is_some() || self.built_at.is_some_and(|t| t.elapsed() > Duration::from_millis(500))) && self.browse_root.is_some() => {
                        // The page may have changed since it was read (late
                        // loading, new messages): re-read it, then try again.
                        self.retry_cmd = Some(c);
                        let r = self.browse_root.clone().unwrap();
                        self.start_browse_build(r, true);
                    }
                    None => {
                        let label = quick_nav_label(c);
                        let dir = if c.id().starts_with("next") { "next" } else { "previous" };
                        self.sound(Earcon::Error);
                        self.say_now(format!("no {dir} {label}"));
                    }
                }
            }
            FocusFileList => self.focus_file_list(),
            FileWhere if repeat == 1000 => self.auto_folder_announcement(),
            FileOpen | FileParent | FileTrash | FileCopy | FileCut | FilePaste | FileSelectAll | FileRename | FileNewFolder | FileNewFile
            | FileCopyPath | FileProperties | FileGoTo | FileWhere => self.file_command(cmd),
            MouseLeftClick | MouseRightClick => {
                let Some((x, y)) = self.platform.mouse_position() else { return };
                let button = if cmd == MouseLeftClick { MouseButton::Left } else { MouseButton::Right };
                let _ = self.platform.inject(&SyntheticInput::Click { x, y, button });
                self.answer(if cmd == MouseLeftClick { "left click" } else { "right click" });
            }
            MoveMouseToNav => match self.navigator.as_ref().and_then(|n| n.info().bounds) {
                Some(b) => {
                    let (x, y) = b.center();
                    let _ = self.platform.inject(&SyntheticInput::MoveMouse { x, y });
                }
                None => self.answer("navigator object has no location"),
            },
            ToggleMouseTracking => {
                self.cfg.general.follow_mouse ^= true;
                let on = self.cfg.general.follow_mouse;
                self.platform.set_follow_mouse(on);
                self.toggle_sound(on);
                self.answer(format!("mouse tracking {}", if on { "on" } else { "off" }));
            }
            ScreenCurtain => {
                let on = !self.curtain;
                match self.platform.set_screen_curtain(on) {
                    Ok(()) => {
                        self.curtain = on;
                        self.toggle_sound(on);
                        self.answer(if on { "screen curtain on" } else { "screen curtain off" });
                    }
                    Err(e) => {
                        self.sound(Earcon::Error);
                        self.answer(e)
                    }
                }
            }
            OcrNavigator => self.ocr_command(),
            BrailleScrollBack | BrailleScrollForward => {
                if let Some(b) = self.braille.as_mut() {
                    b.scroll(cmd == BrailleScrollForward);
                } else {
                    self.answer("no braille display");
                }
            }
            BrailleToggleTether => {
                self.cfg.braille.tether_to_focus ^= true;
                let t = if self.cfg.braille.tether_to_focus { "braille tethered to focus" } else { "braille tethered to review" };
                self.answer(t);
            }
            AgentDescribe => self.agent_describe(),
            AgentNextElement | AgentPrevElement => self.agent_step(cmd == AgentNextElement),
            AgentActivateElement => self.agent_activate(),
            AgentGoal => self.agent_goal(),
            AgentStop => {
                self.agent_cancel.store(true, Ordering::SeqCst);
                if let Some(p) = self.agent_pending.lock_ok().take() {
                    let _ = p.send(false);
                }
                self.answer("agent stopped");
            }
            SubtitlesToggle => self.subtitles_toggle(),
            SubtitlesRegion => {
                self.subtitle_band = self.subtitle_band.next();
                if let Some(s) = &self.subtitles {
                    *s.band.lock_ok() = self.subtitle_band;
                }
                let l = self.subtitle_band.label();
                self.answer(format!("watching {l}"));
            }
            _ => self.answer(format!("{} is not available", cmd.description())),
        }
    }

    fn set_navigator(&mut self, n: Option<Node>, none_msg: &str) {
        match n {
            Some(n) => {
                // Enter now activates this object, unless it already has
                // the app's focus (then the app handles Enter itself).
                let has_focus = self.focus.as_ref().is_some_and(|f| f.key() == n.key());
                self.router.nav_pending.store(!has_focus, Ordering::Relaxed);
                let info = n.info();
                let t = speak_object(&info, Reason::Navigator, &self.opts());
                self.answer(if t.is_empty() { "blank".to_string() } else { t });
                self.braille_show(&object_region(&info), None);
                self.load_review_from(&n, &info);
                self.watch_info(&n, info);
                self.navigator = Some(n);
            }
            None => self.answer(none_msg.to_string()),
        }
    }

    fn review_cmd(&mut self, cmd: Command, repeat: u32) {
        use Command::*;
        if self.review.text.is_empty() {
            if let Some(n) = self.navigator.clone() {
                let info = n.info();
                self.load_review_from(&n, &info);
            }
        }
        let v = self.review.view();
        if v.is_empty() {
            return self.answer("blank");
        }
        let off = self.review.offset;
        let (unit, motion): (Unit, Option<bool>) = match cmd {
            ReviewPrevLine => (Unit::Line, Some(false)),
            ReviewNextLine => (Unit::Line, Some(true)),
            ReviewCurrentLine => (Unit::Line, None),
            ReviewPrevWord => (Unit::Word, Some(false)),
            ReviewNextWord => (Unit::Word, Some(true)),
            ReviewCurrentWord => (Unit::Word, None),
            ReviewPrevChar => (Unit::Char, Some(false)),
            ReviewNextChar => (Unit::Char, Some(true)),
            ReviewCurrentChar => (Unit::Char, None),
            ReviewTop => {
                self.review.offset = 0;
                (Unit::Line, None)
            }
            ReviewBottom => {
                self.review.offset = v.unit_range(v.len().saturating_sub(1), Unit::Line).0;
                (Unit::Line, None)
            }
            ReviewStartOfLine => {
                self.review.offset = v.unit_range(off, Unit::Line).0;
                (Unit::Char, None)
            }
            ReviewEndOfLine => {
                let (_, e) = v.unit_range(off, Unit::Line);
                self.review.offset = e.saturating_sub(1).max(v.unit_range(off, Unit::Line).0);
                (Unit::Char, None)
            }
            _ => return,
        };
        let mut edge = false;
        if let Some(fwd) = motion {
            match v.step(self.review.offset, unit, fwd) {
                Some(n) => self.review.offset = n,
                None => edge = true,
            }
        }
        let off = self.review.offset;
        let text = v.unit_text(off, unit);
        let spoken = match (unit, repeat) {
            (Unit::Char, 0) => v.char_at(off).map(|c| if c == '\n' { "blank".into() } else { char_name(c) }).unwrap_or_else(|| "blank".into()),
            (Unit::Char, 1) => v.char_at(off).map(phonetic).unwrap_or_default(),
            (Unit::Char, _) => v.char_at(off).map(|c| format!("{}, U+{:04X}", c as u32, c as u32)).unwrap_or_default(),
            (_, 0) if text.trim().is_empty() => "blank".into(),
            // A "word" made only of symbols would be silent at most levels.
            (_, 0) if is_symbols_only(&text) => spell(text.trim()),
            (_, 0) => process(&text, self.cfg.speech.symbol_level),
            (_, 1) => spell(&text),
            (_, _) => spell_phonetic(&text),
        };
        let spoken = if edge { format!("{}, {spoken}", if motion == Some(true) { "bottom" } else { "top" }) } else { spoken };
        self.answer(spoken);
        let (ls, _) = v.unit_range(off, Unit::Line);
        let line = v.unit_text(off, Unit::Line);
        if !self.cfg.braille.tether_to_focus {
            self.braille_show(&line, Some(off - ls));
        }
    }

    fn say_all(&mut self) {
        self.speech.cancel();
        let opts = self.opts();
        if self.router.browse_mode.load(Ordering::Relaxed) {
            if let Some(b) = &self.browse {
                let lines = b.lines_from(b.pos, &opts);
                for (_, l) in lines.into_iter().take(5000) {
                    self.say(l);
                }
                return;
            }
        }
        if self.focus.as_ref().is_some_and(|f| is_secret(&f.info())) {
            return self.answer("protected");
        }
        let Some(t) = self.focus.as_ref().and_then(|f| f.text()) else {
            // Not a text field: read the window.
            return self.run_command(Command::ReadForeground, 0);
        };
        let v = TextView::new(&t.text);
        let mut off = v.unit_range(t.caret, Unit::Line).0;
        let mut n = 0;
        loop {
            let line = v.unit_text(off, Unit::Line);
            if !line.trim().is_empty() {
                let p = process(&line, opts.symbol_level);
                self.say(p);
            }
            n += 1;
            match v.step(off, Unit::Line, true) {
                Some(next) if n < 10_000 => off = next,
                _ => break,
            }
        }
    }

    /// Find text: in browse mode through the document; anywhere else
    /// through every object of the foreground window (NVDA's find works only
    /// in browse mode; on macOS most apps have no browse mode, so Speechyaap
    /// searches the window's objects and moves the navigator there).
    fn find(&mut self, forward: bool) {
        let needle = self.find_text.to_lowercase();
        if let Some(b) = self.browse.as_ref().filter(|_| self.router.in_document.load(Ordering::Relaxed)) {
            let n = b.items.len();
            let hit = |i: &usize| !b.items[*i].marker && b.plain_text(*i).to_lowercase().contains(&needle);
            let found = if forward { (b.pos + 1..n).find(hit) } else { (0..b.pos).rev().find(hit) };
            return match found {
                Some(i) => {
                    // Put the column on the match so arrows continue from it.
                    let col = b.plain_text(i).to_lowercase().find(&needle).map(|byte| b.plain_text(i)[..byte].chars().count()).unwrap_or(0);
                    self.browse_jump(i, false);
                    if let Some(b) = self.browse.as_mut() {
                        b.col = col;
                    }
                }
                None => {
                    self.sound(Earcon::Error);
                    let t = format!("text \"{}\" not found", self.find_text);
                    self.answer(t);
                }
            };
        }
        let Some(root) = self.platform.foreground_window() else { return self.answer("no window") };
        let mut cur = self.navigator.clone().or_else(|| self.platform.focused()).unwrap_or_else(|| root.clone());
        for _ in 0..4000 {
            let Some(next) = flow_step(&cur, forward, Some(&root)) else { break };
            let i = next.info();
            if [&i.name, &i.value, &i.description].iter().any(|t| t.to_lowercase().contains(&needle)) {
                return self.set_navigator(Some(next), "");
            }
            cur = next;
        }
        self.sound(Earcon::Error);
        let t = format!("text \"{}\" not found", self.find_text);
        self.answer(t);
    }

    /// Activate an object in an application and make sure something
    /// happened: many apps (System Settings, Mail, Catalyst apps) accept a
    /// "press" on a row's inner text or button and do nothing, where
    /// selecting the row is what opens the page, mail or chat.
    fn activate_checked(&mut self, node: &Node, role: Role) {
        let before_title = self.platform.foreground_window().map(|w| w.info().name).unwrap_or_default();
        let before_focus = self.platform.focused().map(|f| f.key()).unwrap_or(0);
        let key = node.key();
        let before_info = node.info();
        if self.activation_before.len() >= 16 && !self.activation_before.contains_key(&key) {
            self.activation_before.clear();
        }
        self.activation_seen.remove(&key);
        self.watch_info(node, before_info.clone());
        self.activation_before.insert(key, before_info);
        if !node.activate() {
            if let Some(b) = node.info().bounds {
                let (x, y) = b.center();
                let _ = self.platform.inject(&SyntheticInput::Click { x, y, button: MouseButton::Left });
            }
            return;
        }
        // A popup would be dismissed by a second press.
        if matches!(role, Role::MenuItem | Role::ComboBox | Role::MenuButton) {
            return;
        }
        let (tx, n) = (self.tx.clone(), node.clone());
        let _ = std::thread::Builder::new().name("activate-check".into()).spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            let _ = tx.send(AppEvent::ActivateCheck(n, before_title, before_focus, 0));
        });
    }

    fn on_activate_check(&mut self, node: Node, before_title: String, before_focus: u64, stage: u8) {
        let title = self.platform.foreground_window().map(|w| w.info().name).unwrap_or_default();
        let focus = self.platform.focused().map(|f| f.key()).unwrap_or(0);
        // Apps that send no change event: announce the difference now.
        if self.is_focus(&node) {
            self.focus_toggle_change(&node);
        } else {
            self.on_watched_change(&node);
        }
        let now = node.info();
        let key = node.key();
        let before = if stage == 0 { self.activation_before.get(&key).cloned() } else { self.activation_before.remove(&key) };
        let seen = self.activation_seen.contains(&key);
        let selected = now.states.contains(States::SELECTED);
        // Focus moving onto the object (Speechyaap put it there) is not an effect.
        let strip = |i: &NodeInfo| { let mut i = i.clone(); i.states.remove(States::FOCUSED); i };
        let changed = before.as_ref().is_some_and(|b| strip(b) != strip(&now));
        if selected && before.as_ref().is_some_and(|b| !b.states.contains(States::SELECTED)) {
            // A list row that Enter selected (Find My's devices): confirm it.
            self.say_now("selected");
        }
        // A menu or popup that opened is an effect too.
        let menu_open = self.router.native_menu.load(Ordering::Relaxed) || !self.open_menus.is_empty();
        let moved = focus != before_focus && focus != node.key();
        if title != before_title || moved || selected || changed || seen || menu_open {
            self.activation_before.remove(&key);
            self.activation_seen.remove(&key);
            return;
        }
        // Web apps (Meet) ignore the accessibility press and listen for real
        // keys: do what the keyboard user does, once a slow app has had time
        // to show the change (a second press would toggle it back).
        let toggle = matches!(now.role, Role::CheckBox | Role::RadioButton | Role::Switch | Role::ToggleButton);
        if toggle && stage == 0 {
            let (tx, n) = (self.tx.clone(), node.clone());
            let _ = std::thread::Builder::new().name("activate-check".into()).spawn(move || {
                std::thread::sleep(Duration::from_millis(400));
                let _ = tx.send(AppEvent::ActivateCheck(n, before_title, before_focus, 1));
            });
            return;
        }
        self.activation_before.remove(&key);
        self.activation_seen.remove(&key);
        if toggle {
            if self.press_key_on(&node, "space") {
                return;
            }
        } else if now.role == Role::Button && !self.explore {
            // The press was accepted; many buttons (Send, Add to cart) change
            // nothing visible and must never run twice.
            return;
        }
        // Nothing changed: select the row / item around it (a whole row
        // before a single cell: selecting a cell alone opens nothing).
        let mut cur = node.parent();
        let mut cell = None;
        for _ in 0..5 {
            let Some(c) = cur else { break };
            let r = c.info().role;
            if matches!(r, Role::Row | Role::TreeItem | Role::ListItem | Role::Tab) {
                log::debug!("activation had no effect; activating the surrounding {r:?}");
                c.activate();
                return;
            }
            if r == Role::Cell && cell.is_none() {
                cell = Some(c.clone());
            }
            if matches!(r, Role::Window | Role::Dialog | Role::List | Role::Table | Role::Tree) {
                break;
            }
            cur = c.parent();
        }
        if let Some(c) = cell {
            log::debug!("activation had no effect; activating the surrounding cell");
            c.activate();
            return;
        }
        // The app accepted the accessibility "press" and ignored it (custom
        // buttons, such as WhatsApp's voice message button): click it, as a
        // sighted user would.
        if let Some(b) = now.bounds.filter(|b| b.w > 0.0 && b.h > 0.0) {
            log::debug!("activation had no effect; clicking {:?}", now.role);
            let (x, y) = b.center();
            let _ = self.platform.inject(&SyntheticInput::Click { x, y, button: MouseButton::Left });
        }
    }

    /// Focus `node` in the app and, once the app confirms the focus, send it
    /// a real Enter key. Returns false (nothing sent) when the object cannot
    /// take focus.
    fn press_enter_on(&mut self, node: &Node) -> bool {
        self.press_key_on(node, "enter")
    }

    /// Like `press_enter_on` for any key ("space" for check boxes, toggles).
    fn press_key_on(&mut self, node: &Node, key: &str) -> bool {
        node.scroll_into_view();
        if !node.set_focus() {
            return false;
        }
        let want = node.key();
        if want == 0 {
            return false;
        }
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_millis(200) {
            if let Some(f) = self.platform.focused().filter(|f| f.key() == want) {
                // Several links can have the same accessible name.
                self.focus_info = f.info();
                self.focus = Some(f);
                return self.platform.inject(&SyntheticInput::Key(key.into())).is_ok();
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        false
    }

    fn elements_list(&mut self) {
        self.open_elements_list();
    }

    /// Move the browse cursor to item `i` (elements list), optionally
    /// activating it.
    fn browse_jump(&mut self, i: usize, activate: bool) {
        let opts = self.opts();
        let Some(b) = self.browse.as_mut() else { return };
        if i >= b.items.len() {
            return;
        }
        let from = b.pos;
        b.pos = if b.items[i].marker { (i + 1..=b.items[i].end).find(|&j| !b.items[j].marker).unwrap_or(i) } else { i };
        b.col = 0;
        let text = if b.items[i].marker { b.speak_found(i, Some(from), &opts) } else { b.speak_move(Some(from), b.pos, &opts) };
        self.router.browse_mode.store(true, Ordering::Relaxed);
        self.after_browse_move();
        self.say_now(text);
        if activate {
            self.run_command(Command::BrowseActivate, 0);
        }
    }

    /// Live pages and apps change all the time (new chat messages, feeds):
    /// rebuild in the background when the buffer is a few seconds old. The
    /// cursor keeps its place.
    fn refresh_if_stale(&mut self) {
        if self.browse_building.is_some() || self.ui.is_some() {
            return;
        }
        if self.built_at.is_some_and(|t| t.elapsed() > Duration::from_secs(3)) {
            if let Some(r) = self.browse_root.clone() {
                self.start_browse_build(r, true);
            }
        }
    }

    /// Shared bookkeeping after the browse cursor moved: navigator object,
    /// review cursor, text-field sound, scrolling the item into view.
    fn after_browse_move(&mut self) {
        let Some(it) = self.browse.as_ref().and_then(|b| b.current().cloned()) else { return };
        // Reading a text field: typing goes straight into it (the router
        // asks for focus first). Arrows keep reading, so no autofill popup
        // or extra key press gets in the way.
        let field = self.cfg.general.auto_explore && it.node.is_some() && is_text_field(&it.info) && !it.info.states.contains(States::READ_ONLY);
        self.router.on_field.store(field, Ordering::Relaxed);
        if let Some(n) = it.node.clone() {
            // Off the main loop: a slow app must never delay speech.
            std::thread::spawn(move || {
                n.scroll_into_view();
            });
        }
        if self.cfg.general.text_field_sound && is_text_field(&it.info) {
            self.sound(Earcon::TextField);
        }
        if let Some(n) = it.node.clone() {
            let t = it.info.display_text().to_string();
            self.review.load(n.key(), t, 0);
            // The buffer already knows the object: no extra round trip per arrow.
            self.watch_info(&n, it.info.clone());
            self.navigator = Some(n);
        }
    }

    /// Left/right (characters), control+left/right (words), home/end in the
    /// current browse-mode line, wrapping to the neighbouring lines.
    fn browse_in_line(&mut self, cmd: Command) {
        use Command::*;
        let opts = self.opts();
        let Some(b) = self.browse.as_mut() else { return };
        let text = b.plain_text(b.pos);
        let v = TextView::new(&text);
        let len = v.len();
        match cmd {
            BrowseLineStart => b.col = 0,
            BrowseLineEnd => b.col = len.saturating_sub(1),
            BrowseNextChar | BrowseNextWord => {
                let next = if cmd == BrowseNextChar { (b.col + 1 < len).then_some(b.col + 1) } else { v.step(b.col, Unit::Word, true) };
                match next {
                    Some(n) => b.col = n,
                    None => {
                        let from = b.pos;
                        if !b.move_line(true) {
                            return self.say_now("bottom");
                        }
                        let t = b.transition(Some(from), b.pos).join(", ");
                        if !t.is_empty() {
                            self.speech.speak_interrupt(t);
                        }
                    }
                }
            }
            _ => {
                let prev = if cmd == BrowsePrevChar { b.col.checked_sub(1) } else { v.step(b.col, Unit::Word, false) };
                match prev {
                    Some(p) => b.col = p,
                    None => {
                        if !b.move_line(false) {
                            return self.say_now("top");
                        }
                        let l = TextView::new(&b.plain_text(b.pos)).len();
                        b.col = if cmd == BrowsePrevChar { l.saturating_sub(1) } else { TextView::new(&b.plain_text(b.pos)).unit_range(l.saturating_sub(1), Unit::Word).0 };
                    }
                }
            }
        }
        let text = b.plain_text(b.pos);
        let v = TextView::new(&text);
        let col = b.col.min(v.len().saturating_sub(1));
        let role_is_text = b.current().is_some_and(|i| matches!(i.info.role, Role::StaticText | Role::Label | Role::Paragraph));
        let spoken = if text.is_empty() {
            b.line_text(b.pos, &opts)
        } else if matches!(cmd, BrowseNextWord | BrowsePrevWord) {
            let w = v.unit_text(col, Unit::Word);
            if is_symbols_only(&w) { spell(w.trim()) } else { process(&w, opts.symbol_level) }
        } else {
            v.char_at(col).map(|c| if c == '\n' { "blank".into() } else { char_name(c) }).unwrap_or_else(|| "blank".into())
        };
        // Entering a link or control mid-line: say what it is, as NVDA does.
        let suffix = if role_is_text || col > 0 || matches!(cmd, BrowseLineEnd) { String::new() } else { b.current().map(|i| i.info.role.label().to_string()).unwrap_or_default() };
        self.after_browse_move();
        if suffix.is_empty() {
            self.answer(spoken);
        } else {
            self.answer(format!("{suffix}, {spoken}"));
        }
    }

    fn add_pronunciation(&mut self, entry: &str) {
        let Some((word, say)) = entry.split_once('=') else {
            return self.answer("Use an equals sign between the word and how to say it");
        };
        let (word, say) = (word.trim().to_string(), say.trim().to_string());
        if word.is_empty() {
            return self.answer("No word given");
        }
        // Keys are stored as typed; matching ignores case for plain words.
        let existing = self.cfg.dictionary.keys().find(|k| k.eq_ignore_ascii_case(&word)).cloned();
        if let Some(k) = existing {
            self.cfg.dictionary.remove(&k);
        }
        if say.is_empty() {
            self.answer(format!("{word} removed"));
        } else {
            self.cfg.dictionary.insert(word.clone(), say);
            // Spoken through the dictionary, so the user hears the new sound.
            self.answer(format!("{word} added"));
        }
        let _ = self.cfg.save(&self.cfg_path);
    }

    fn ring_text(&mut self) -> String {
        match RING[self.ring_idx] {
            RingSetting::Voice => {
                let v = self.speech.with_synth(|s| s.voice()).unwrap_or_default();
                let name = v.rsplit('.').next().unwrap_or(&v).to_string();
                format!("voice {name}")
            }
            RingSetting::Rate => format!("rate {}", self.cfg.speech.rate),
            RingSetting::Pitch => format!("pitch {}", self.cfg.speech.pitch),
            RingSetting::Volume => format!("volume {}", self.cfg.speech.volume),
        }
    }

    fn ring_change(&mut self, up: bool) {
        self.ring_change_by(up, 5);
    }

    fn ring_change_by(&mut self, up: bool, step: i16) {
        let d: i16 = if up { step } else { -step };
        let clamp = |v: u8| (v as i16 + d).clamp(0, 100) as u8;
        match RING[self.ring_idx] {
            RingSetting::Voice => {
                let (voices, cur) = self.speech.with_synth(|s| (s.voices(), s.voice())).unwrap_or_default();
                // Cycle within the current language first, Eloquence voices first.
                let lang = voices.iter().find(|v| v.id == cur).map(|v| v.language.clone()).unwrap_or_default();
                let mut pool: Vec<_> = voices.into_iter().filter(|v| v.language == lang || lang.is_empty()).collect();
                pool.sort_by_key(|v| (!v.id.contains("eloquence"), v.name.clone()));
                if pool.is_empty() {
                    return self.answer("no other voices");
                }
                let i = pool.iter().position(|v| v.id == cur).unwrap_or(0);
                let n = pool.len();
                let next = &pool[if up { (i + 1) % n } else { (i + n - 1) % n }];
                self.speech.set_voice(next.id.clone());
                self.cfg.speech.voice = next.id.clone();
                let name = next.name.clone();
                self.answer(name);
            }
            RingSetting::Rate => {
                self.cfg.speech.rate = clamp(self.cfg.speech.rate);
                self.speech.set_rate(self.cfg.speech.rate);
                let r = self.cfg.speech.rate;
                self.answer(r.to_string());
            }
            RingSetting::Pitch => {
                self.cfg.speech.pitch = clamp(self.cfg.speech.pitch);
                self.speech.set_pitch(self.cfg.speech.pitch);
                let p = self.cfg.speech.pitch;
                self.answer(p.to_string());
            }
            RingSetting::Volume => {
                self.cfg.speech.volume = clamp(self.cfg.speech.volume);
                self.speech.set_volume(self.cfg.speech.volume);
                let v = self.cfg.speech.volume;
                self.answer(v.to_string());
            }
        }
    }

    pub fn apply_speech_settings(&self) {
        speechyaap_core::speech::symbols::set_say_cap(self.cfg.speech.say_cap_before_capitals);
        self.speech.set_rate(self.cfg.speech.rate);
        self.speech.set_pitch(self.cfg.speech.pitch);
        self.speech.set_volume(self.cfg.speech.volume);
        if !self.cfg.speech.voice.is_empty() {
            self.speech.set_voice(self.cfg.speech.voice.clone());
        }
        // After the voice: an Eloquence preset resets them.
        for (name, v) in self.cfg.speech.voice_params() {
            self.speech.set_param(name, v);
        }
    }

    fn ocr_command(&mut self) {
        let region = self.navigator.as_ref().and_then(|n| n.info().bounds).filter(|b| b.w > 20.0 && b.h > 10.0);
        let platform = self.platform.clone();
        let tx = self.tx.clone();
        self.sound(Earcon::Working);
        self.answer("recognizing");
        let sounds = self.cfg.general.sounds;
        let _ = std::thread::spawn(move || {
            let res = platform.screenshot_png(region).and_then(|(png, rect)| platform.ocr(&png, rect));
            if sounds {
                platform.play(if res.is_ok() { Earcon::Done } else { Earcon::Error });
            }
            let ev = match res {
                Ok(lines) => AppEvent::ReviewText(lines.into_iter().map(|(t, _)| t).collect::<Vec<_>>().join("\n")),
                Err(e) => AppEvent::Speak(e),
            };
            let _ = tx.send(ev);
        });
    }

    // --- agent ----------------------------------------------------------

    fn agent_describe(&mut self) {
        if !self.cfg.agent.enabled {
            return self.answer("the AI agent is disabled in configuration");
        }
        let platform = self.platform.clone();
        let model = self.model.clone();
        let scene = self.scene.clone();
        let tx = self.tx.clone();
        let src = model.as_ref().map(|m| m.name()).unwrap_or_else(|| "on-device recognition".into());
        self.sound(Earcon::Working);
        self.answer(format!("Looking, using {src}"));
        let sounds = self.cfg.general.sounds;
        self.scene_idx = None;
        let _ = std::thread::Builder::new().name("agent-describe".into()).spawn(move || {
            let t0 = Instant::now();
            let res = speechyaap_agent::describe(platform.as_ref(), model.as_deref());
            if sounds {
                platform.play(if res.is_ok() { Earcon::Done } else { Earcon::Error });
            }
            let msg = match res {
                Ok(s) => {
                    let n = s.elements.len();
                    let msg = format!("{} {n} elements. Use speechyaap alt down arrow to explore, speechyaap alt enter to click.", s.summary);
                    log::info!("agent describe ({}) in {:?}: {} elements", s.source, t0.elapsed(), n);
                    *scene.lock_ok() = Some(s);
                    msg
                }
                Err(e) => format!("Agent error: {e}"),
            };
            let _ = tx.send(AppEvent::AgentResult(msg));
        });
    }

    fn agent_step(&mut self, fwd: bool) {
        let guard = self.scene.lock_ok();
        let Some(scene) = guard.as_ref() else {
            drop(guard);
            return self.answer("no scene. Press speechyaap g first");
        };
        let n = scene.elements.len();
        if n == 0 {
            drop(guard);
            return self.answer("no elements");
        }
        let i = match self.scene_idx {
            None => if fwd { 0 } else { n - 1 },
            Some(i) if fwd => (i + 1).min(n - 1),
            Some(i) => i.saturating_sub(1),
        };
        let e = scene.elements[i].clone();
        drop(guard);
        self.scene_idx = Some(i);
        self.answer(format!("{}, {}, {} of {n}", e.label, e.kind, i + 1));
    }

    fn agent_activate(&mut self) {
        let pending = self.agent_pending.lock_ok().take();
        if let Some(p) = pending {
            let _ = p.send(true);
            return self.answer("allowed");
        }
        let el = self.scene_idx.and_then(|i| self.scene.lock_ok().as_ref().and_then(|s| s.elements.get(i).cloned()));
        match el {
            Some(e) => {
                let (x, y) = e.rect.center();
                match self.platform.inject(&SyntheticInput::Click { x, y, button: MouseButton::Left }) {
                    Ok(()) => self.answer(format!("clicked {}", e.label)),
                    Err(err) => self.answer(err),
                }
            }
            None => self.answer("no element selected"),
        }
    }

    fn agent_goal(&mut self) {
        let Some(model) = self.model.clone() else {
            return self.answer("No AI provider is configured. Set OPENAI_API_KEY, GEMINI_API_KEY or ANTHROPIC_API_KEY, or configure a local model, then restart Speechyaap.");
        };
        let platform = self.platform.clone();
        let tx = self.tx.clone();
        let cfg = self.cfg.agent.clone();
        let cancel = self.agent_cancel.clone();
        cancel.store(false, Ordering::SeqCst);
        let pending = self.agent_pending.clone();
        let sounds = self.cfg.general.sounds;
        let _ = std::thread::Builder::new().name("agent-goal".into()).spawn(move || {
            let Some(goal) = platform.prompt_text("Speechyaap agent", "What should the agent do in this window?") else { return };
            if sounds {
                platform.play(Earcon::Working);
            }
            let _ = tx.send(AppEvent::Speak(format!("Working on: {goal}")));
            let say_tx = tx.clone();
            let ask_tx = tx.clone();
            let p2 = pending.clone();
            let p3 = platform.clone();
            let io = AgentIo {
                say: Box::new(move |s| {
                    let _ = say_tx.send(AppEvent::Speak(s));
                }),
                approve: Box::new(move |what| {
                    let (atx, arx) = mpsc::channel();
                    *p2.lock_ok() = Some(atx);
                    if sounds {
                        p3.play(Earcon::Notification);
                    }
                    let _ = ask_tx.send(AppEvent::Speak(format!("Agent wants to {what}. Press speechyaap alt enter to allow, or speechyaap shift g to stop.")));
                    let ok = arx.recv_timeout(Duration::from_secs(60)).unwrap_or(false);
                    p2.lock_ok().take();
                    ok
                }),
                cancelled: cancel,
            };
            let res = speechyaap_agent::run_goal(&goal, platform.as_ref(), model.as_ref(), &cfg, &io);
            if sounds {
                platform.play(if res.is_ok() { Earcon::Done } else { Earcon::Error });
            }
            let msg = match res {
                Ok(s) => s,
                Err(e) => format!("Agent error: {e}"),
            };
            let _ = tx.send(AppEvent::AgentResult(msg));
        });
    }

    fn subtitles_toggle(&mut self) {
        if let Some(s) = self.subtitles.take() {
            s.stop();
            self.toggle_sound(false);
            return self.answer("subtitle reader off");
        }
        let tx = self.tx.clone();
        let reader = SubtitleReader::start(
            self.platform.clone(),
            self.cfg.agent.subtitle_interval_ms,
            self.subtitle_band,
            Box::new(move |t| {
                let _ = tx.send(AppEvent::Speak(t));
            }),
        );
        self.subtitles = Some(reader);
        self.toggle_sound(true);
        let l = self.subtitle_band.label();
        self.answer(format!("subtitle reader on, watching {l}"));
    }
}

/// Cell labels in display order. Keep the file name intact when it contains a comma.
fn row_labels(n: &Node) -> Vec<String> {
    let info = n.info();
    let own = info.display_text().to_string();
    let mut parts = vec![];
    if !own.is_empty() {
        // Finder on macOS 26+ names a row by its other columns ("Today at
        // 9:41, --, Folder"): the file name is only in the first cell.
        let first = n.children().into_iter().next().map(|c| cell_text(&c)).unwrap_or_default();
        if first.is_empty() || own.contains(&first) {
            return vec![own];
        }
    }
    for cell in n.children().into_iter().take(6) {
        let text = cell_text(&cell);
        if !text.is_empty() && text != "--" && !parts.contains(&text) {
            parts.push(text);
        }
    }
    parts
}

fn cell_text(cell: &Node) -> String {
    let text = cell.info().display_text().to_string();
    if !text.is_empty() {
        return text;
    }
    cell.children().into_iter().take(4).map(|c| c.info().display_text().to_string())
        .filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ")
}

fn item_label(n: &Node) -> String {
    row_labels(n).join(", ")
}

pub(crate) fn item_name(n: &Node) -> String {
    row_labels(n).into_iter().next().unwrap_or_default()
}

/// Web browsers: their documents start in browse mode automatically.
pub fn is_browser(app: &str) -> bool {
    let a = app.to_ascii_lowercase();
    matches!(
        a.as_str(),
        "safari" | "safari technology preview" | "google chrome" | "chrome" | "chromium" | "google-chrome" | "firefox" | "firefox-esr" | "microsoft edge"
            | "msedge" | "brave browser" | "brave" | "arc" | "opera" | "vivaldi" | "orion" | "duckduckgo" | "epiphany" | "web" | "librewolf" | "zen browser"
    ) || a.contains("firefox")
}

/// File managers Speechyaap gives the universal file commands to.
pub fn is_file_manager(app: &str) -> bool {
    let a = app.to_ascii_lowercase();
    matches!(
        a.as_str(),
        "finder" | "explorer" | "explorer.exe" | "file explorer" | "files" | "nautilus" | "org.gnome.nautilus" | "dolphin" | "thunar" | "nemo" | "caja" | "pcmanfm" | "pcmanfm-qt"
    )
}

/// Controls whose changes are followed while the user works with them.
fn is_watchable(role: Role) -> bool {
    matches!(
        role,
        Role::CheckBox | Role::RadioButton | Role::Switch | Role::ToggleButton | Role::Button | Role::Slider | Role::ComboBox | Role::SpinButton | Role::Tab | Role::MenuButton
    )
}

fn is_toggle_role(role: Role) -> bool {
    matches!(role, Role::CheckBox | Role::RadioButton | Role::Switch | Role::ToggleButton | Role::Button)
}

/// 0 to 100 from a progress bar's value ("45", "45%", or 0.45).
fn progress_percent(value: &str) -> Option<f64> {
    let v = value.trim();
    let pct = v.ends_with('%');
    let n: f64 = v.trim_end_matches('%').trim().parse().ok()?;
    if !n.is_finite() {
        return None;
    }
    let n = if !pct && n <= 1.0 && v.contains('.') { n * 100.0 } else { n };
    Some(n.clamp(0.0, 100.0))
}

fn is_reading_root(info: &NodeInfo) -> bool {
    info.role == Role::WebArea || (info.role == Role::Document && info.states.contains(States::READ_ONLY))
}

fn widget_owns_focus(info: &NodeInfo) -> bool {
    matches!(info.role, Role::Menu | Role::MenuBar | Role::Grid | Role::Tree
        | Role::Embedded | Role::Terminal) || info.states.contains(States::EDITABLE)
}

// NVDA distinguishes real keyboard focus from selecting a control with
// quick navigation. Buttons and links are activated from the reading cursor.
fn control_needs_keys(info: &NodeInfo, on_focus: bool) -> bool {
    use Role::*;
    if info.states.contains(States::READ_ONLY)
        && matches!(info.role, Edit | PasswordEdit | SearchField | ComboBox | Document | Row | Cell | RowHeader | ColumnHeader)
    {
        return false;
    }
    info.states.contains(States::EDITABLE)
        || matches!(info.role, Edit | PasswordEdit | SearchField | ComboBox | Slider | SpinButton
            | Terminal | Tree | TreeItem | Menu | MenuBar | TabList | Grid | Embedded)
        || (matches!(info.role, List | ListItem | Row | Cell | RowHeader | ColumnHeader)
            && (on_focus || info.states.contains(States::FOCUSABLE)))
        || (on_focus && matches!(info.role, RadioButton | Tab | MenuItem | RadioMenuItem | CheckMenuItem))
}

/// `SPEECHYAAP_LATENCY` set: log key-to-speech and per-event handling times.
fn latency_logging() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("SPEECHYAAP_LATENCY").or_else(|| std::env::var_os("LUMEN_LATENCY")).is_some())
}

fn event_kind(ev: &AppEvent) -> &'static str {
    match ev {
        AppEvent::Focus(_) => "focus",
        AppEvent::Command { .. } => "command",
        AppEvent::Foreground { .. } => "foreground",
        AppEvent::KeyActivity => "key",
        _ => "other",
    }
}

/// Password and other protected fields: their contents must never be spoken,
/// brailled, logged or loaded into the review cursor.
pub(crate) fn is_secret(i: &NodeInfo) -> bool {
    i.role == Role::PasswordEdit || i.states.contains(States::PROTECTED)
}

/// How an application is named aloud: Windows reports program file names
/// ("WindowsTerminal", "mspaint"); say what people call them. File Explorer
/// also hosts the desktop and Control Panel, so its name is left out.
fn friendly_app_name(app: &str) -> &str {
    match app.to_ascii_lowercase().as_str() {
        "explorer" | "applicationframehost" | "shellexperiencehost" | "startmenuexperiencehost" | "searchhost" | "searchapp" => "",
        "windowsterminal" | "openconsole" => "Windows Terminal",
        "cmd" => "Command Prompt",
        "powershell" | "pwsh" => "PowerShell",
        "conhost" => "console",
        "mspaint" => "Paint",
        "systemsettings" => "Settings",
        "msedge" => "Microsoft Edge",
        "winword" => "Word",
        "excel" => "Excel",
        "powerpnt" => "PowerPoint",
        "outlook" | "olk" => "Outlook",
        "ms-teams" => "Teams",
        "calculatorapp" => "Calculator",
        "code" => "Visual Studio Code",
        "whatsapp" | "whatsapp.root" => "WhatsApp",
        _ => app,
    }
}

fn is_text_field(i: &NodeInfo) -> bool {
    matches!(i.role, Role::Edit | Role::PasswordEdit | Role::SearchField | Role::Terminal)
        || (i.role == Role::ComboBox && i.states.contains(States::EDITABLE))
        // An editor's text area (Windows 11 Notepad, Word, WordPad): typing
        // goes to it, never to quick navigation.
        || (i.role == Role::Document && !i.states.contains(States::READ_ONLY))
}

/// The key an app names for turning on its screen reader support, in
/// gesture syntax: "...screen reader optimized mode, use Shift+Option+F1"
/// gives "shift+alt+f1".
fn screen_reader_mode_key(text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    if !lower.contains("screen reader") {
        return None;
    }
    let after = ["use ", "press "].iter().filter_map(|w| lower.find(w).map(|i| &lower[i + w.len()..])).next()?;
    let chord: String = after.split_whitespace().next()?.trim_end_matches(['.', ',', ';', ')']).to_string();
    if !chord.contains('+') {
        return None;
    }
    let keys: Vec<String> = chord
        .split('+')
        .map(|k| match k {
            "option" | "opt" | "⌥" => "alt".to_string(),
            "cmd" | "⌘" => "command".to_string(),
            "ctrl" | "⌃" => "control".to_string(),
            "⇧" => "shift".to_string(),
            k => k.to_string(),
        })
        .collect();
    let g = keys.join("+");
    g.parse::<Gesture>().ok().map(|_| g)
}

/// A list with nothing in it. The quick count can include placeholders
/// (sections, columns), so a small count is checked against real children.
fn is_empty_collection(n: &Node) -> bool {
    let count = n.child_count();
    count == 0 || (count < 50 && n.children().iter().all(|k| matches!(k.info().role, Role::Unknown | Role::Group) && k.child_count() == 0))
}

/// What changed between two texts: (removed, inserted), from the common
/// prefix and suffix.
fn text_diff(old: &str, new: &str) -> (String, String) {
    let (o, n): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
    let pre = o.iter().zip(&n).take_while(|(a, b)| a == b).count();
    let max_suf = o.len().min(n.len()) - pre;
    let suf = o.iter().rev().zip(n.iter().rev()).take(max_suf).take_while(|(a, b)| a == b).count();
    (o[pre..o.len() - suf].iter().collect(), n[pre..n.len() - suf].iter().collect())
}

fn is_symbols_only(t: &str) -> bool {
    let t = t.trim();
    !t.is_empty() && t.chars().all(|c| !c.is_alphanumeric() && !c.is_whitespace())
}

fn is_layout_only(i: &NodeInfo) -> bool {
    i.role.is_container_only() && i.name.is_empty() && i.value.is_empty()
}

/// In simple review an unnamed layout group contributes its children at the
/// group's position in the parent's child list.
pub(crate) fn object_step(start: &Node, cmd: Command, simple: bool) -> Option<Node> {
    use Command::*;
    let forward = cmd != NavPrev;
    let sibling = |n: &Node| if forward { n.next_sibling() } else { n.prev_sibling() };
    let hidden = |node: &Node| {
        let info = node.info();
        !matches!(info.role, Role::Window | Role::Application) && is_layout_only(&info)
    };
    let mut seen = std::collections::HashSet::from([start.key()]);
    if cmd == NavParent {
        let mut parent = start.parent()?;
        while simple && hidden(&parent) {
            if !seen.insert(parent.key()) {
                return None;
            }
            parent = parent.parent()?;
        }
        return Some(parent);
    }

    // Cross the edge of a hidden group to reach the next visible sibling.
    let adjacent = |n: &Node| {
        let mut cur = n.clone();
        let mut ancestors = std::collections::HashSet::new();
        loop {
            if let Some(s) = sibling(&cur) {
                return Some(s);
            }
            if !simple {
                return None;
            }
            cur = cur.parent()?;
            if (cmd == NavFirstChild && cur.key() == start.key())
                || !ancestors.insert(cur.key()) || !hidden(&cur) {
                return None;
            }
        }
    };
    let mut candidate = if cmd == NavFirstChild { start.first_child()? } else { adjacent(start)? };
    while simple && hidden(&candidate) {
        if !seen.insert(candidate.key()) {
            return None;
        }
        let child = if forward { candidate.first_child() } else { candidate.children().pop() };
        candidate = child.or_else(|| adjacent(&candidate))?;
    }
    Some(candidate)
}

/// The prompt of a dialog: static text that is not the label of a control,
/// in reading order, from the dialog and its unnamed groupings (NVDA's
/// `Dialog.getDialogText`).
pub(crate) fn dialog_text(dialog: &Node) -> String {
    fn walk(n: &Node, depth: u32, out: &mut Vec<String>, seen: &mut usize) {
        let kids = n.children();
        for (i, c) in kids.iter().enumerate() {
            *seen += 1;
            if *seen > 400 || out.len() >= 12 {
                return;
            }
            let ci = c.info();
            match ci.role {
                Role::StaticText | Role::Label | Role::Paragraph => {
                    let t = ci.display_text().trim().to_string();
                    // A label sits right before the control it names.
                    let labels_next = kids.get(i + 1).is_some_and(|nx| {
                        let ni = nx.info();
                        ni.role.is_form_field() && (ni.name.is_empty() || ni.name.trim_end_matches(':') == t.trim_end_matches(':'))
                    });
                    if !t.is_empty() && !labels_next && !out.contains(&t) && !ci.states.contains(States::FOCUSABLE) {
                        out.push(t);
                    }
                }
                Role::Group | Role::Pane | Role::Unknown if depth > 0 && ci.name.is_empty() => walk(c, depth - 1, out, seen),
                _ => {}
            }
        }
    }
    let mut out = vec![];
    let mut seen = 0;
    walk(dialog, 3, &mut out, &mut seen);
    out.join(" ")
}

/// One raw step in a depth-first walk of the window (NVDA's flattened
/// object view): into the first child, else to the next sibling, else up to
/// the nearest ancestor that has one. Never leaves `root`.
fn flow_raw(n: &Node, forward: bool, root: Option<&Node>) -> Option<Node> {
    let root_key = root.map(|r| r.key());
    if forward {
        if let Some(c) = n.first_child() {
            return Some(c);
        }
        let mut cur = n.clone();
        for _ in 0..64 {
            if Some(cur.key()) == root_key {
                return None;
            }
            if let Some(s) = cur.next_sibling() {
                return Some(s);
            }
            cur = cur.parent()?;
            if cur.info().role == Role::Application {
                return None;
            }
        }
        None
    } else {
        if Some(n.key()) == root_key {
            return None;
        }
        match n.prev_sibling() {
            Some(mut s) => {
                // The deepest last descendant comes just before us.
                for _ in 0..64 {
                    match s.children().last() {
                        Some(l) => s = l.clone(),
                        None => break,
                    }
                }
                Some(s)
            }
            None => n.parent().filter(|p| p.info().role != Role::Application),
        }
    }
}

/// Flattened navigation that stops only on objects worth hearing: unnamed
/// layout containers, empty text and invisible objects are passed over.
pub(crate) fn flow_step(n: &Node, forward: bool, root: Option<&Node>) -> Option<Node> {
    let mut cur = n.clone();
    for _ in 0..2000 {
        cur = flow_raw(&cur, forward, root)?;
        let i = cur.info();
        if i.states.contains(States::INVISIBLE) || is_layout_only(&i) || matches!(i.role, Role::ScrollBar) {
            continue;
        }
        if matches!(i.role, Role::StaticText | Role::Label | Role::Unknown) && i.display_text().trim().is_empty() {
            continue;
        }
        return Some(cur);
    }
    None
}

fn find_role(root: &Node, role: Role, depth: u32) -> Option<Node> {
    for c in root.children() {
        if c.info().role == role {
            return Some(c);
        }
        if depth > 0 {
            if let Some(f) = find_role(&c, role, depth - 1) {
                return Some(f);
            }
        }
    }
    None
}

fn collect_text(n: &Node) -> String {
    let i = n.info();
    let mut parts = vec![];
    if !i.display_text().is_empty() {
        parts.push(i.display_text().to_string());
    }
    for c in n.children().iter().take(40) {
        let t = collect_text(c);
        if !t.is_empty() {
            parts.push(t);
        }
    }
    parts.join(" ")
}

fn open_path(p: &std::path::Path) {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(opener).arg(p).spawn();
}

const TERM_SETTLE: Duration = Duration::from_millis(60);
const TERM_MAX_WAIT: Duration = Duration::from_millis(400);

/// Keys that make a shell redraw its command line: history and completion.
fn is_line_recall(g: &Gesture) -> bool {
    match g.key {
        Key::Up | Key::Down => g.mods == Mods::NONE,
        Key::Tab => g.mods == Mods::NONE,
        Key::Char('p' | 'n' | 'r') => g.mods == Mods::CTRL,
        _ => false,
    }
}

/// The line at the caret. In a terminal an empty prompt line says the last
/// line of output instead, which is what the user is waiting for.
pub(crate) fn caret_line(t: &TextSnapshot, terminal: bool) -> String {
    let v = TextView::new(&t.text);
    let n = t.text.chars().count();
    let line = v.unit_text(t.caret.min(n.saturating_sub(1)), Unit::Line);
    if terminal && line.trim().is_empty() {
        return t.text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim_end().to_string();
    }
    line.trim_end_matches(['\n', '\r']).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_reader_mode_key_from_app_text() {
        let vs = "The editor is not accessible at this time. To enable screen reader optimized mode, use Shift+Option+F1";
        assert_eq!(screen_reader_mode_key(vs).as_deref(), Some("shift+alt+f1"));
        assert_eq!(screen_reader_mode_key("Press Ctrl+Alt+R to turn on screen reader support.").as_deref(), Some("control+alt+r"));
        assert_eq!(screen_reader_mode_key("Use the screen reader to read this"), None);
        assert_eq!(screen_reader_mode_key("Message"), None);
    }

    #[test]
    fn text_diff_finds_removed_text() {
        assert_eq!(text_diff("hello world", "hello "), ("world".into(), String::new()));
        assert_eq!(text_diff("abc", "ac"), ("b".into(), String::new()));
        assert_eq!(text_diff("aaa", "aa"), ("a".into(), String::new()));
    }
}
