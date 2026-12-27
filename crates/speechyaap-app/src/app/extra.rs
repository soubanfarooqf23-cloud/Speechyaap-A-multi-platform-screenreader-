//! NVDA features beyond the basics: tables and sentences under the system
//! caret, mouse button lock and scrolling, the magnifier, sound split and
//! audio ducking, braille tables and braille display keys, math, add-ons,
//! and helpers for common applications (terminals and nano, browsers,
//! editors, Office, chat).

use super::App;
use speechyaap_core::addons::{self, Bound};
use speechyaap_core::braille::{back_translate, object_region, Table};
use speechyaap_core::commands::Command;
use speechyaap_core::events::AppEvent;
use speechyaap_core::keys::{Key, Mods};
use speechyaap_core::model::{Node, NodeInfo, Role, States, TextSnapshot};
use speechyaap_core::platform::{ColorFilter, Earcon, MouseButton, SyntheticInput};
use speechyaap_core::speech::symbols::process;
use speechyaap_core::table::{self, Move};
use speechyaap_core::text::{TextView, Unit};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MESSAGES_CAP: usize = 50;

#[derive(Default)]
pub struct State {
    mouse_locked: [bool; 2],
    /// Per table (key): explicit header row and header column.
    headers: HashMap<u64, (Option<usize>, Option<usize>)>,
    /// Recent messages, newest first (live regions, notifications,
    /// terminal output).
    pub messages: VecDeque<String>,
    mag_on: bool,
    mag_level: f64,
    mag_filter: ColorFilter,
    mag_center: (f64, f64),
    /// false = centered on focus, true = relative (move only when focus
    /// leaves the view).
    mag_relative: bool,
    /// 0 off, 1 while speaking, 2 always.
    ducking: Arc<AtomicU8>,
    /// Other apps' (left, right) levels for sound split.
    split_levels: Arc<Mutex<(f32, f32)>>,
    duck_thread: bool,
    addons: Vec<Bound>,
    addon_count: usize,
    /// When the user last typed or pressed Enter (terminal echo).
    last_typed: Option<Instant>,
    /// Last redrawn terminal line spoken (letters only) and when.
    last_redraw: Option<(String, Instant)>,
    /// Terminal lines spoken recently (letters only), to skip repeats that
    /// differ only in numbers or spinner symbols ("Working… 13s", "15s").
    recent_gists: VecDeque<(String, Instant)>,
    /// Apps already told about explore mode this session.
    hinted: std::collections::HashSet<String>,
}

/// Letters only, lowercased: "Garnishing… 26s" and "Garnishing… 27s" are
/// the same line to a listener.
fn gist(s: &str) -> String {
    s.chars().filter(|c| c.is_alphabetic()).flat_map(char::to_lowercase).collect()
}

pub fn is_terminal(app: &str) -> bool {
    let a = app.to_lowercase();
    let a = a.trim_end_matches(".exe");
    matches!(
        a,
        "terminal" | "iterm2" | "iterm" | "warp" | "alacritty" | "kitty" | "wezterm" | "wezterm-gui" | "hyper" | "ghostty"
            | "gnome-terminal" | "gnome-terminal-server" | "org.gnome.terminal" | "org.gnome.console" | "kgx" | "konsole" | "xterm"
            | "tilix" | "xfce4-terminal" | "terminator" | "lxterminal" | "mate-terminal" | "qterminal" | "foot"
            | "windowsterminal" | "windows terminal" | "cmd" | "conhost" | "powershell" | "pwsh" | "openconsole"
    )
}

fn duck_mode_id(s: &str) -> u8 {
    match s {
        "speaking" => 1,
        "always" => 2,
        _ => 0,
    }
}

fn split_levels(mode: &str) -> (i32, f32, f32) {
    // (Speechyaap pan, other apps left, other apps right)
    match mode {
        "left" => (-1, 0.0, 1.0),
        "right" => (1, 1.0, 0.0),
        _ => (0, 1.0, 1.0),
    }
}

/// "^G Help  ^O Write Out  M-U Undo" → "control G Help, control O Write Out, alt U Undo".
pub fn speak_shortcut_line(line: &str) -> String {
    let mut out = vec![];
    for part in line.split("  ").map(str::trim).filter(|p| !p.is_empty()) {
        let p = if let Some(rest) = part.strip_prefix('^') {
            format!("control {rest}")
        } else if let Some(rest) = part.strip_prefix("M-") {
            format!("alt {rest}")
        } else {
            part.to_string()
        };
        out.push(p);
    }
    out.join(", ")
}

/// nano/pico layout: the last two non-empty lines are shortcut help, the
/// line above them is the status (message) line.
pub fn terminal_lines(text: &str) -> (Option<String>, Vec<String>) {
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    let is_help = |l: &str| l.matches('^').count() + l.matches("M-").count() >= 2;
    let mut end = lines.len();
    while end > 0 && lines[end - 1].trim().is_empty() {
        end -= 1;
    }
    let mut help = vec![];
    let mut i = end;
    while i > 0 && is_help(lines[i - 1]) {
        help.insert(0, lines[i - 1].to_string());
        i -= 1;
    }
    let status = if help.is_empty() {
        lines[..end].iter().rev().find(|l| !l.trim().is_empty()).map(|l| l.trim().to_string())
    } else {
        lines[..i].iter().rev().find(|l| !l.trim().is_empty()).map(|l| l.trim().to_string())
    };
    (status, help)
}

/// Linear speech for a math object (MathML exposed as fractions, roots,
/// scripts), or its alternative text.
pub fn math_text(n: &Node, depth: u32) -> String {
    let i = n.info();
    if depth > 0 && !i.name.is_empty() && i.role != Role::Math {
        return i.name.clone();
    }
    if depth == 0 && !i.name.is_empty() && n.children().is_empty() {
        return i.name.clone();
    }
    let kids: Vec<String> = if depth < 12 { n.children().iter().map(|c| math_text(c, depth + 1)).filter(|t| !t.is_empty()).collect() } else { vec![] };
    let rt = i.role_text.to_lowercase();
    match () {
        _ if rt.contains("fraction") && kids.len() == 2 => format!("start fraction, {} over {}, end fraction", kids[0], kids[1]),
        _ if (rt.contains("square root") || rt.contains("radical") || rt.contains("root")) && kids.len() == 2 => format!("root index {}, of {}", kids[1], kids[0]),
        _ if rt.contains("root") || rt.contains("radical") => format!("square root of {}", kids.join(" ")),
        _ if rt.contains("superscript") && rt.contains("subscript") && kids.len() == 3 => format!("{} sub {} super {}", kids[0], kids[1], kids[2]),
        _ if rt.contains("superscript") && kids.len() == 2 => format!("{} to the power of {}", kids[0], kids[1]),
        _ if rt.contains("subscript") && kids.len() == 2 => format!("{} sub {}", kids[0], kids[1]),
        _ if kids.is_empty() => i.display_text().to_string(),
        _ => kids.join(" "),
    }
}

impl App {
    pub(super) fn extra_init(&mut self) {
        // Two screen readers fight over the keyboard: VoiceOver, for one,
        // takes key presses before Speechyaap sees them in some apps. Say so
        // after the start-up announcement, and again if one starts later.
        let (platform, tx) = (self.platform.clone(), self.tx.clone());
        let _ = std::thread::Builder::new().name("screen-reader-check".into()).spawn(move || {
            let mut warned: Option<String> = None;
            std::thread::sleep(Duration::from_secs(2));
            loop {
                // A second look 6 s later: macOS 27 starts VoiceOver's process for a
                // few seconds when a system voice first speaks, with VoiceOver off.
                let other = platform.other_screen_reader().filter(|(name, _)| {
                    warned.as_deref() == Some(name.as_str()) || {
                        std::thread::sleep(Duration::from_secs(6));
                        platform.other_screen_reader().is_some_and(|(again, _)| again == *name)
                    }
                });
                match (&other, &warned) {
                    (Some((name, how)), w) if w.as_deref() != Some(name.as_str()) => {
                        let _ = tx.send(AppEvent::Speak(format!("{name} is also running and takes some keys before Speechyaap. To turn {name} off, {how}.")));
                        warned = Some(name.clone());
                    }
                    (None, Some(_)) => warned = None,
                    _ => {}
                }
                std::thread::sleep(Duration::from_secs(20));
            }
        });
        self.x.mag_level = self.cfg.general.magnifier_level.max(1.5);
        if let Some(b) = self.braille.as_mut() {
            b.table = Table::from_id(&self.cfg.braille.table);
        }
        self.load_addons(false);
        self.apply_sound_split();
        self.x.ducking.store(duck_mode_id(&self.cfg.audio.ducking), Ordering::Relaxed);
        self.ensure_duck_thread();
    }

    /// Restore other apps' audio and the screen when Speechyaap exits.
    pub(super) fn extra_shutdown(&mut self) {
        self.x.ducking.store(0, Ordering::Relaxed);
        if self.cfg.audio.ducking != "off" || self.cfg.audio.sound_split != "off" {
            let _ = self.platform.other_apps_audio(1.0, 1.0, 1.0);
        }
        if self.x.mag_on {
            let _ = self.platform.magnify(1.0, (0.0, 0.0), ColorFilter::Normal);
        }
        for (i, b) in [MouseButton::Left, MouseButton::Right].into_iter().enumerate() {
            if self.x.mouse_locked[i] {
                let _ = self.platform.inject(&SyntheticInput::MouseButton { button: b, down: false });
            }
        }
    }

    /// Context flags for the keyboard router and magnifier tracking, after
    /// every focus change.
    pub(super) fn extra_focus(&mut self, node: &Node, info: &NodeInfo) {
        let browse = self.router.browse_mode.load(Ordering::Relaxed);
        let in_table = !browse && matches!(info.role, Role::Cell | Role::ColumnHeader | Role::RowHeader | Role::Row | Role::TreeItem | Role::ListItem) && table::locate(node).is_some();
        self.router.in_table.store(in_table, Ordering::Relaxed);
        let multi = info.role.is_editable_text() && (info.states.contains(States::MULTILINE) || info.role == Role::Document);
        self.router.in_text.store(multi && !browse, Ordering::Relaxed);
        if self.x.mag_on {
            if let Some(b) = info.bounds {
                let c = b.center();
                let visible = {
                    let (sw, sh) = self.platform.screen_size().unwrap_or((1920.0, 1080.0));
                    let (vw, vh) = (sw / self.x.mag_level, sh / self.x.mag_level);
                    (c.0 - self.x.mag_center.0).abs() < vw / 2.0 && (c.1 - self.x.mag_center.1).abs() < vh / 2.0
                };
                if !self.x.mag_relative || !visible {
                    self.x.mag_center = c;
                    self.apply_magnifier(false);
                }
            }
        }
    }

    /// Terminals: speak output that was not typed by the user (NVDA's
    /// dynamic content changes), and remember it for recent messages.
    pub(super) fn extra_text_changed(&mut self, info: &NodeInfo, old: &TextSnapshot, new: &TextSnapshot) {
        if !self.cfg.general.report_dynamic_content || self.own_console || !(info.role == Role::Terminal || is_terminal(&self.app_name)) {
            return;
        }
        // Common prefix: what was appended or redrawn at the end.
        let prefix = old.text.chars().zip(new.text.chars()).take_while(|(a, b)| a == b).count();
        let added: String = new.text.chars().skip(prefix).collect();
        // Anything but a pure append is a redraw (nano, less, top, progress
        // bars, spinners): read only the changed line, and only when its
        // words changed, at most once a second.
        let redraw = prefix < old.text.chars().count();
        let typed_recently = self.x.last_typed.is_some_and(|t| t.elapsed() < Duration::from_millis(250));
        let added = added.trim_end().to_string();
        if added.trim().is_empty() || (typed_recently && !added.contains('\n')) {
            return;
        }
        let text = if redraw {
            let line = TextView::new(&new.text).unit_text(prefix.min(new.text.chars().count().saturating_sub(1)), Unit::Line);
            let g = gist(&line);
            let too_soon = self.x.last_redraw.as_ref().is_some_and(|(_, t)| t.elapsed() < Duration::from_millis(1000));
            if g.is_empty() || too_soon || self.x.last_redraw.as_ref().is_some_and(|(last, _)| *last == g) {
                return;
            }
            self.x.last_redraw = Some((g, Instant::now()));
            line
        } else {
            // Drop the echo of the command line itself.
            let mut lines: Vec<&str> = added.lines().collect();
            if typed_recently && lines.len() > 1 {
                lines.remove(0);
            }
            lines.join("\n")
        };
        // Nothing but symbols (a bare "$" or "%" prompt): not news.
        if !text.chars().any(char::is_alphanumeric) {
            return;
        }
        // Status lines of terminal programs (spinners, timers, progress)
        // repeat with only numbers changed: say each wording once.
        let g = gist(&text);
        self.x.recent_gists.retain(|(_, t)| t.elapsed() < Duration::from_secs(15));
        if self.x.recent_gists.iter().any(|(r, _)| *r == g) {
            return;
        }
        self.x.recent_gists.push_back((g, Instant::now()));
        if self.x.recent_gists.len() > 30 {
            self.x.recent_gists.pop_front();
        }
        // Only new output is a message; redrawn lines are status.
        if !redraw {
            self.remember_message(&text);
        }
        let t = process(&text, self.cfg.speech.symbol_level);
        self.say(t);
    }

    pub(super) fn note_typed(&mut self) {
        self.x.last_typed = Some(Instant::now());
    }

    pub(super) fn remember_message(&mut self, text: &str) {
        let t = text.trim();
        if t.is_empty() || self.x.messages.front().is_some_and(|m| m == t) {
            return;
        }
        if self.x.messages.len() == MESSAGES_CAP {
            self.x.messages.pop_back();
        }
        self.x.messages.push_front(t.to_string());
    }

    /// Runs the commands this module owns. Returns false for any other.
    pub(super) fn extra_command(&mut self, cmd: Command, repeat: u32) -> bool {
        use Command::*;
        match cmd {
            MouseLeftLock | MouseRightLock => {
                let (i, b) = if cmd == MouseLeftLock { (0, MouseButton::Left) } else { (1, MouseButton::Right) };
                let down = !self.x.mouse_locked[i];
                match self.platform.inject(&SyntheticInput::MouseButton { button: b, down }) {
                    Ok(()) => {
                        self.x.mouse_locked[i] = down;
                        let side = if i == 0 { "left" } else { "right" };
                        self.answer(format!("{side} mouse button {}", if down { "locked" } else { "unlocked" }));
                    }
                    Err(e) => self.answer(e),
                }
            }
            ScrollUp | ScrollDown | ScrollLeft | ScrollRight => {
                let (dx, dy) = match cmd {
                    ScrollUp => (0, -3),
                    ScrollDown => (0, 3),
                    ScrollLeft => (-3, 0),
                    _ => (3, 0),
                };
                if let Err(e) = self.platform.inject(&SyntheticInput::Scroll { dx, dy }) {
                    self.answer(e);
                }
            }
            NextSentence | PrevSentence => self.sentence(cmd == NextSentence),
            CellLeft | CellRight | CellUp | CellDown | CellFirstCol | CellLastCol | CellFirstRow | CellLastRow => {
                let m = match cmd {
                    CellLeft => Move::Left,
                    CellRight => Move::Right,
                    CellUp => Move::Up,
                    CellDown => Move::Down,
                    CellFirstCol => Move::FirstCol,
                    CellLastCol => Move::LastCol,
                    CellFirstRow => Move::FirstRow,
                    _ => Move::LastRow,
                };
                self.table_move(m);
            }
            SayAllRow | SayAllColumn | ReadRow | ReadColumn => self.table_read(cmd),
            SetColumnHeaders | SetRowHeaders => {
                let Some(at) = self.current_cell() else {
                    self.answer("not in a table cell");
                    return true;
                };
                let e = self.x.headers.entry(at.table.key()).or_default();
                let col = cmd == SetColumnHeaders;
                let msg = match (col, repeat) {
                    (true, 0) => {
                        e.0 = Some(at.row);
                        format!("row {} set as the start of column headers", at.row + 1)
                    }
                    (true, _) => {
                        e.0 = None;
                        "column headers cleared".to_string()
                    }
                    (false, 0) => {
                        e.1 = Some(at.col);
                        format!("column {} set as the start of row headers", at.col + 1)
                    }
                    (false, _) => {
                        e.1 = None;
                        "row headers cleared".to_string()
                    }
                };
                self.answer(msg);
            }
            RecentMessage1 | RecentMessage2 | RecentMessage3 | RecentMessage4 | RecentMessage5 | RecentMessage6 | RecentMessage7 | RecentMessage8
            | RecentMessage9 => {
                let n = [RecentMessage1, RecentMessage2, RecentMessage3, RecentMessage4, RecentMessage5, RecentMessage6, RecentMessage7, RecentMessage8, RecentMessage9]
                    .iter()
                    .position(|c| *c == cmd)
                    .unwrap_or(0);
                match self.x.messages.get(n).cloned() {
                    Some(m) if repeat >= 1 => {
                        self.platform.set_clipboard_text(&m);
                        self.answer("copied to clipboard");
                    }
                    Some(m) => self.answer(m),
                    None => self.answer(if self.x.messages.is_empty() { "no messages yet".to_string() } else { format!("only {} messages", self.x.messages.len()) }),
                }
            }
            AppStatusLine | AppHelpLines => {
                let text = self.platform.focused().or_else(|| self.focus.clone()).and_then(|f| f.text()).map(|t| t.text).unwrap_or_default();
                if text.is_empty() {
                    self.answer("no terminal text here");
                    return true;
                }
                let (status, help) = terminal_lines(&text);
                if cmd == AppStatusLine {
                    self.answer(status.unwrap_or_else(|| "blank".into()));
                } else if help.is_empty() {
                    self.answer("no shortcut help on screen");
                } else {
                    let t = help.iter().map(|l| speak_shortcut_line(l)).collect::<Vec<_>>().join(". ");
                    self.answer(t);
                }
            }
            AppAddress => {
                let url = self.page_address();
                match url {
                    Some(u) if repeat >= 1 => {
                        self.platform.set_clipboard_text(&u);
                        self.answer("address copied");
                    }
                    Some(u) => self.answer(u),
                    None => self.answer("no address found"),
                }
            }
            AppTabs => self.list_tabs(),
            AppDocStats => {
                let f = self.platform.focused().or_else(|| self.focus.clone());
                let Some(t) = f.and_then(|f| f.text()) else {
                    self.answer("no document text here");
                    return true;
                };
                let v = TextView::new(&t.text);
                let (line, col) = v.line_col(t.caret);
                let words = t.text.split_whitespace().count();
                let chars = t.text.chars().count();
                self.answer(format!("line {line} of {}, column {col}, {words} words, {chars} characters", v.line_count()));
            }
            AppNotes => {
                let found = self.find_in_window(&|i| {
                    let n = i.name.to_lowercase();
                    (n.contains("notes") || n.contains("presenter")) && (i.role.is_editable_text() || matches!(i.role, Role::Pane | Role::Group | Role::Document))
                });
                match found {
                    Some(n) => {
                        let t = n.text().map(|t| t.text).filter(|t| !t.trim().is_empty()).unwrap_or_else(|| super::collect_text(&n));
                        self.answer(if t.trim().is_empty() { "no notes".to_string() } else { t });
                    }
                    None => self.answer("no speaker notes in this window"),
                }
            }
            AppComment => {
                let f = self.platform.focused().or_else(|| self.focus.clone());
                let d = f.map(|f| f.info().description).unwrap_or_default();
                self.answer(if d.is_empty() { "no comment".to_string() } else { d });
            }
            AppFormula => {
                let found = self.find_in_window(&|i| {
                    let n = i.name.to_lowercase();
                    (n.contains("formula") || n == "fx") && i.role.is_editable_text()
                });
                match found.map(|n| n.info().value) {
                    Some(v) if !v.is_empty() => self.answer(v),
                    Some(_) => self.answer("no formula"),
                    None => self.answer("no formula bar in this window"),
                }
            }
            ExploreNextControl | ExplorePrevControl => {
                self.own_action_at = Some(Instant::now());
                let opts = self.opts();
                let Some(b) = self.browse.as_mut() else { return true };
                let from = b.pos;
                match b.next_control(cmd == ExploreNextControl) {
                    Some(i) => {
                        let t = b.speak_move(Some(from), i, &opts);
                        let line = b.plain_text(i);
                        let field = b.current().filter(|it| super::is_text_field(&it.info) && !it.info.states.contains(States::READ_ONLY)).and_then(|it| it.node.clone().map(|n| (n, it.info.clone())));
                        self.after_browse_move();
                        self.say_now(t);
                        self.braille_show(&line, None);
                        // Tab to a text field: ready to type, as in any app.
                        if let Some((n, info)) = field.filter(|_| self.cfg.general.auto_explore) {
                            self.enter_field(&n, &info);
                        }
                    }
                    None => self.answer("no controls"),
                }
            }
            AppKeysHelp => {
                let t = self.app_keys_help();
                self.answer(t);
            }
            ToggleTerminalEcho => {
                self.cfg.general.report_dynamic_content ^= true;
                let on = self.cfg.general.report_dynamic_content;
                self.answer(format!("report new output {}", if on { "on" } else { "off" }));
            }
            MagnifierToggle => {
                self.x.mag_on = !self.x.mag_on;
                if self.x.mag_on {
                    self.center_on_focus();
                }
                if self.apply_magnifier(true) {
                    let t = if self.x.mag_on { format!("magnifier on, {} times", fmt_level(self.x.mag_level)) } else { "magnifier off".into() };
                    self.answer(t);
                }
            }
            MagnifierZoomIn | MagnifierZoomOut => {
                let up = cmd == MagnifierZoomIn;
                self.x.mag_level = if up { (self.x.mag_level + 0.5).min(16.0) } else { (self.x.mag_level - 0.5).max(1.5) };
                self.cfg.general.magnifier_level = self.x.mag_level;
                if !self.x.mag_on {
                    self.x.mag_on = true;
                    self.center_on_focus();
                }
                if self.apply_magnifier(true) {
                    let t = format!("{} times", fmt_level(self.x.mag_level));
                    self.answer(t);
                }
            }
            MagnifierFilter => {
                self.x.mag_filter = self.x.mag_filter.next();
                if !self.x.mag_on {
                    // Filters also work without zoom (Windows, Linux).
                    if let Err(e) = self.platform.magnify(1.0, self.x.mag_center, self.x.mag_filter) {
                        return self.answer_ret(e);
                    }
                } else if !self.apply_magnifier(true) {
                    return true;
                }
                let t = self.x.mag_filter.label();
                self.answer(t);
            }
            MagnifierTracking => {
                self.x.mag_relative ^= true;
                self.answer(if self.x.mag_relative { "tracking relative" } else { "tracking centered" });
            }
            MagnifierOverview => {
                if !self.x.mag_on {
                    self.answer("magnifier is off");
                    return true;
                }
                let (p, level, center, filter) = (self.platform.clone(), self.x.mag_level, self.x.mag_center, self.x.mag_filter);
                let _ = std::thread::Builder::new().name("magnifier-overview".into()).spawn(move || {
                    let _ = p.magnify(1.0, center, filter);
                    std::thread::sleep(Duration::from_secs(3));
                    let _ = p.magnify(level, center, filter);
                });
                self.answer("overview");
            }
            MagnifierPanLeft | MagnifierPanRight | MagnifierPanUp | MagnifierPanDown | MagnifierEdgeLeft | MagnifierEdgeRight | MagnifierEdgeTop
            | MagnifierEdgeBottom => {
                let (sw, sh) = self.platform.screen_size().unwrap_or((1920.0, 1080.0));
                let step = sw / self.x.mag_level / 4.0;
                let (half_w, half_h) = (sw / self.x.mag_level / 2.0, sh / self.x.mag_level / 2.0);
                let c = &mut self.x.mag_center;
                match cmd {
                    MagnifierPanLeft => c.0 -= step,
                    MagnifierPanRight => c.0 += step,
                    MagnifierPanUp => c.1 -= step,
                    MagnifierPanDown => c.1 += step,
                    MagnifierEdgeLeft => c.0 = half_w,
                    MagnifierEdgeRight => c.0 = sw - half_w,
                    MagnifierEdgeTop => c.1 = half_h,
                    _ => c.1 = sh - half_h,
                }
                c.0 = c.0.clamp(half_w, (sw - half_w).max(half_w));
                c.1 = c.1.clamp(half_h, (sh - half_h).max(half_h));
                self.apply_magnifier(true);
            }
            MagnifierMouseToView => {
                let (x, y) = self.x.mag_center;
                let _ = self.platform.inject(&SyntheticInput::MoveMouse { x, y });
                self.answer("mouse moved to view");
            }
            SoundSplit => {
                let next = match self.cfg.audio.sound_split.as_str() {
                    "off" => "left",
                    "left" => "right",
                    _ => "off",
                };
                self.cfg.audio.sound_split = next.into();
                let err = self.apply_sound_split();
                let msg = match next {
                    "left" => "Speechyaap on the left, applications on the right",
                    "right" => "Speechyaap on the right, applications on the left",
                    _ => "sound split off",
                };
                self.answer(match err {
                    Some(_) if next != "off" => format!("{msg}; other applications cannot be moved on this system"),
                    _ => msg.to_string(),
                });
            }
            AudioDucking => {
                let next = match self.cfg.audio.ducking.as_str() {
                    "off" => "speaking",
                    "speaking" => "always",
                    _ => "off",
                };
                self.cfg.audio.ducking = next.into();
                self.x.ducking.store(duck_mode_id(next), Ordering::Relaxed);
                self.ensure_duck_thread();
                let probe = if next == "off" { Ok(()) } else { self.platform.other_apps_audio(1.0, 1.0, 1.0).map(|_| ()) };
                match probe {
                    Err(e) => self.answer(e),
                    Ok(()) => self.answer(match next {
                        "speaking" => "duck when speaking",
                        "always" => "always duck",
                        _ => "no ducking",
                    }),
                }
            }
            MathInteract => {
                let n = self.navigator.clone().or_else(|| self.focus.clone());
                let math = n.and_then(|n| {
                    let mut cur = Some(n.clone());
                    for _ in 0..6 {
                        let c = cur?;
                        if c.info().role == Role::Math {
                            return Some(c);
                        }
                        cur = c.parent();
                    }
                    // Or the first math inside the navigator.
                    super::find_role(&n, Role::Math, 6)
                });
                match math {
                    Some(m) => {
                        let t = math_text(&m, 0);
                        self.navigator = Some(m);
                        self.answer(format!("math, {t}. Use object navigation to explore its parts."));
                    }
                    None => self.answer("no math content here"),
                }
            }
            BrailleNextLine | BraillePrevLine => {
                let c = if cmd == BrailleNextLine { ReviewNextLine } else { ReviewPrevLine };
                self.run_command(c, 0);
            }
            BrailleToFocus => {
                let i = self.focus_info.clone();
                self.braille_show(&object_region(&i), None);
            }
            BrailleMode => {
                self.cfg.braille.show_speech ^= true;
                self.answer(if self.cfg.braille.show_speech { "braille shows speech" } else { "braille follows cursors" });
            }
            BrailleCursor => {
                let Some(b) = self.braille.as_mut() else { return self.answer_ret("no braille display") };
                b.show_cursor ^= true;
                let on = b.show_cursor;
                b.refresh();
                self.answer(if on { "braille cursor on" } else { "braille cursor off" });
            }
            BrailleGrade => {
                let t = Table::from_id(&self.cfg.braille.table).next();
                self.cfg.braille.table = t.id().into();
                if let Some(b) = self.braille.as_mut() {
                    b.table = t;
                    b.refresh();
                }
                self.answer(t.label());
            }
            AddonsReload => self.load_addons(true),
            AddonsList => {
                let (list, _, _) = addons::load(&addons::addons_dir(&self.cfg_path));
                if list.is_empty() {
                    let d = addons::addons_dir(&self.cfg_path);
                    self.answer(format!("no add-ons installed. Put add-on folders in {}", d.display()));
                } else {
                    let t = list
                        .iter()
                        .map(|a| {
                            let keys: Vec<String> = a.commands.iter().map(|c| format!("{} {}", c.gesture.replace('+', " "), c.description)).collect();
                            format!("{}: {}", a.name, if keys.is_empty() { a.description.clone() } else { keys.join(", ") })
                        })
                        .collect::<Vec<_>>()
                        .join(". ");
                    self.answer(t);
                }
            }
            _ => return false,
        }
        true
    }

    fn answer_ret(&mut self, t: impl Into<String>) -> bool {
        self.answer(t.into());
        true
    }

    // --- sentences ------------------------------------------------------

    fn sentence(&mut self, forward: bool) {
        let Some(f) = self.platform.focused().or_else(|| self.focus.clone()) else { return };
        let Some(t) = f.text() else { return self.answer("no text") };
        let v = TextView::new(&t.text);
        match v.sentence_step(t.caret, forward) {
            Some(off) => {
                let moved = f.set_caret(off);
                let (s, e) = v.sentence_range(off);
                let text = v.slice(s, e);
                self.review.load(f.key(), t.text.clone(), off);
                self.focus_text = Some(TextSnapshot { caret: off, selection: (off, off), ..t });
                let p = process(&text, self.cfg.speech.symbol_level);
                self.answer(if moved { p } else { format!("{p} (the caret could not be moved here)") });
            }
            None => {
                self.sound(Earcon::Error);
                self.answer(if forward { "bottom" } else { "top" });
            }
        }
    }

    // --- tables ---------------------------------------------------------

    fn current_cell(&self) -> Option<table::CellRef> {
        let f = self.focus.clone().or_else(|| self.platform.focused())?;
        table::locate(&f)
    }

    fn table_move(&mut self, m: Move) {
        let Some(at) = self.current_cell() else { return self.answer("not in a table cell") };
        let Some((r, c)) = table::target(&at, m) else {
            self.sound(Earcon::Error);
            return self.answer("edge of table");
        };
        let Some(cell) = table::cell_at(&at.table, r, c) else { return self.answer("edge of table") };
        if !cell.set_focus() {
            cell.activate();
        }
        // The focus event for this cell would repeat what we say now.
        self.focus = Some(cell.clone());
        self.focus_info = cell.info();
        self.injected_at = Some(Instant::now());
        let (hr, hc) = self.x.headers.get(&at.table.key()).copied().unwrap_or_default();
        let mut parts = vec![];
        if c != at.col {
            if let Some(h) = table::column_header(&at.table, c, hr).filter(|_| Some(r) != hr) {
                parts.push(h);
            }
            parts.push(format!("column {}", c + 1));
        }
        if r != at.row {
            if let Some(h) = table::row_header(&at.table, r, hc).filter(|_| Some(c) != hc) {
                parts.push(h);
            }
            parts.push(format!("row {}", r + 1));
        }
        let text = table::cell_text(&cell);
        parts.push(if text.is_empty() { "blank".into() } else { text });
        self.navigator = Some(cell.clone());
        let info = cell.info();
        self.load_review_from(&cell, &info);
        self.braille_show(&object_region(&info), None);
        let t = process(&parts.join(", "), self.cfg.speech.symbol_level);
        self.answer(t);
    }

    fn table_read(&mut self, cmd: Command) {
        let Some(at) = self.current_cell() else { return self.answer("not in a table cell") };
        let (rows, cols) = table::size(&at.table);
        let cells: Vec<(usize, usize)> = match cmd {
            Command::SayAllRow => (at.col..cols).map(|c| (at.row, c)).collect(),
            Command::ReadRow => (0..cols).map(|c| (at.row, c)).collect(),
            Command::SayAllColumn => (at.row..rows).map(|r| (r, at.col)).collect(),
            _ => (0..rows).map(|r| (r, at.col)).collect(),
        };
        self.speech.cancel();
        for (r, c) in cells.into_iter().take(500) {
            let t = table::cell_at(&at.table, r, c).map(|n| table::cell_text(&n)).unwrap_or_default();
            let t = if t.is_empty() { "blank".to_string() } else { process(&t, self.cfg.speech.symbol_level) };
            self.say(t);
        }
    }

    // --- application helpers ---------------------------------------------

    fn find_in_window(&self, want: &dyn Fn(&NodeInfo) -> bool) -> Option<Node> {
        let root = self.platform.foreground_window()?;
        let mut cur = root.clone();
        for _ in 0..3000 {
            cur = super::flow_step(&cur, true, Some(&root))?;
            if want(&cur.info()) {
                return Some(cur);
            }
        }
        None
    }

    fn page_address(&self) -> Option<String> {
        if let Some(u) = self.browse_root.as_ref().map(|r| r.info().url).filter(|u| !u.is_empty()) {
            return Some(u);
        }
        let field = self.find_in_window(&|i| {
            let n = i.name.to_lowercase();
            i.role.is_editable_text() && (n.contains("address") || n.contains("url") || n.contains("location") || n.contains("search or enter"))
        });
        if let Some(v) = field.map(|f| f.info().value).filter(|v| !v.is_empty()) {
            return Some(v);
        }
        self.find_in_window(&|i| i.role == Role::WebArea && !i.url.is_empty()).map(|w| w.info().url)
    }

    fn list_tabs(&mut self) {
        let Some(list) = self.find_in_window(&|i| i.role == Role::TabList) else { return self.answer("no tabs in this window") };
        let tabs: Vec<Node> = list.children().into_iter().filter(|t| t.info().role == Role::Tab).collect();
        if tabs.is_empty() {
            return self.answer("no tabs in this window");
        }
        let names: Vec<String> = tabs
            .iter()
            .map(|t| {
                let i = t.info();
                let sel = if i.states.contains(States::SELECTED) { ", selected" } else { "" };
                format!("{}{sel}", i.display_text())
            })
            .collect();
        let (platform, tx) = (self.platform.clone(), self.tx.clone());
        self.answer(format!("{} tabs", tabs.len()));
        let _ = std::thread::Builder::new().name("tabs".into()).spawn(move || {
            if let Some(i) = platform.choose_from_list("Tabs", &names) {
                if !tabs[i].activate() {
                    tabs[i].set_focus();
                }
                let _ = tx.send(AppEvent::Speak(names[i].clone()));
            }
        });
    }

    /// Once per app: when a window opens with nothing focused (apps that
    /// do not support the keyboard, like many Catalyst and Electron apps),
    /// say how to explore it.
    pub(super) fn explore_hint(&mut self, window: &Node) {
        if self.explore || super::is_browser(&self.app_name) || is_terminal(&self.app_name) || self.x.hinted.contains(&self.app_name) {
            return;
        }
        let focused = self.platform.focused();
        let nothing = match &focused {
            None => true,
            Some(f) => f.key() == window.key() || matches!(f.info().role, Role::Window | Role::Application | Role::Unknown | Role::Group | Role::Pane),
        };
        if nothing {
            self.x.hinted.insert(self.app_name.clone());
            let files = super::is_file_manager(&self.app_name);
            let (command, action) = if files { (Command::FocusFileList, "go to the files") } else { (Command::ToggleBrowseMode, "explore this window") };
            let key = self.router.keymap.lock().unwrap().gestures_for(command).into_iter().next();
            if let Some(key) = key {
                self.say(format!("Press {} to {action}", key.spoken()));
            }
        }
    }

    /// The application commands that matter in the foreground app.
    fn app_keys_help(&self) -> String {
        use Command::*;
        let app = self.app_name.to_lowercase();
        let has = |names: &[&str]| names.iter().any(|n| app.contains(n));
        let (kind, cmds): (&str, Vec<Command>) = if is_terminal(&self.app_name) {
            ("terminal", vec![AppStatusLine, AppHelpLines, ToggleTerminalEcho, RecentMessage1, ReviewPrevLine, ReviewNextLine, ReviewSayAll])
        } else if super::is_browser(&self.app_name) {
            ("browser", vec![AppAddress, AppTabs, ToggleBrowseMode, ElementsList, Find, FindNext, NextHeading, NextLink, NextFormField, NextLandmark])
        } else if has(&["excel", "numbers", "calc", "sheets", "gnumeric"]) {
            ("spreadsheet", vec![CellRight, CellDown, SetColumnHeaders, SetRowHeaders, ReadRow, ReadColumn, AppFormula, AppComment])
        } else if has(&["powerpnt", "powerpoint", "keynote", "impress"]) {
            ("presentation", vec![AppNotes, SayAll, AppDocStats])
        } else if has(&["word", "winword", "pages", "textedit", "notepad", "gedit", "gnome-text-editor", "kate", "mousepad", "wordpad", "writer", "code", "sublime", "bbedit"]) {
            ("editor", vec![NextSentence, PrevSentence, AppDocStats, AppTabs, AppComment, Formatting, SayAll, CaretLocation])
        } else if has(&["mail", "outlook", "thunderbird", "messages", "whatsapp", "slack", "teams", "discord", "telegram", "signal", "skype", "zoom"]) {
            ("messaging", vec![RecentMessage1, RecentMessage2, RecentMessage3, ToggleTerminalEcho, ToggleBrowseMode])
        } else if super::is_file_manager(&self.app_name) {
            ("file manager", vec![FocusFileList, FileOpen, FileParent, FileCopyPath, FileProperties, FileWhere, FileGoTo])
        } else {
            ("any application", vec![NavNextInFlow, NavPrevInFlow, Activate, Find, ReadForeground, Title, StatusBar])
        };
        let km = self.router.keymap.lock().unwrap();
        let mut parts = vec![format!("{} commands", kind)];
        for c in cmds {
            let g = km.gestures_for(c).into_iter().next().map(|g| g.spoken()).unwrap_or_else(|| {
                // Context keys (tables, sentences) are not in the global map.
                km.all().into_iter().find(|(_, cc, _)| *cc == c).map(|(g, _, _)| g.spoken()).unwrap_or_default()
            });
            parts.push(format!("{g}: {}", c.description()));
        }
        parts.join(". ")
    }

    // --- magnifier ------------------------------------------------------

    fn center_on_focus(&mut self) {
        let b = self.focus_info.bounds.or_else(|| self.platform.focused().and_then(|f| f.info().bounds));
        self.x.mag_center = match b {
            Some(b) => b.center(),
            None => self.platform.screen_size().map(|(w, h)| (w / 2.0, h / 2.0)).unwrap_or((960.0, 540.0)),
        };
    }

    /// Returns false (after saying why) when the platform refused.
    fn apply_magnifier(&mut self, report: bool) -> bool {
        let level = if self.x.mag_on { self.x.mag_level } else { 1.0 };
        match self.platform.magnify(level, self.x.mag_center, self.x.mag_filter) {
            Ok(()) => {
                self.router.magnifier.store(self.x.mag_on, Ordering::Relaxed);
                true
            }
            Err(e) => {
                if report {
                    self.answer(e);
                }
                if level > 1.0 {
                    self.x.mag_on = false;
                    self.router.magnifier.store(false, Ordering::Relaxed);
                }
                false
            }
        }
    }

    // --- audio ----------------------------------------------------------

    /// Returns the platform error for other apps, if any.
    fn apply_sound_split(&mut self) -> Option<String> {
        let (pan, l, r) = split_levels(&self.cfg.audio.sound_split);
        speechyaap_speech::audio::set_pan(pan);
        *self.x.split_levels.lock().unwrap() = (l, r);
        if self.cfg.audio.sound_split == "off" && self.cfg.audio.ducking == "off" {
            // Only touch other apps once the user has used these features.
            return None;
        }
        self.platform.other_apps_audio(1.0, l, r).err()
    }

    fn ensure_duck_thread(&mut self) {
        if self.x.duck_thread || self.x.ducking.load(Ordering::Relaxed) == 0 {
            return;
        }
        self.x.duck_thread = true;
        let (mode, levels, speech, platform, vol) = (self.x.ducking.clone(), self.x.split_levels.clone(), self.speech.clone(), self.platform.clone(), self.cfg.audio.duck_volume);
        let _ = std::thread::Builder::new().name("audio-ducking".into()).spawn(move || {
            let mut ducked = false;
            let mut quiet_since = Instant::now();
            loop {
                std::thread::sleep(Duration::from_millis(40));
                let m = mode.load(Ordering::Relaxed);
                let idle = speech.is_idle();
                if !idle {
                    quiet_since = Instant::now();
                }
                // Stay ducked briefly between utterances, so music does not pump.
                let want = match m {
                    2 => true,
                    1 => !idle || quiet_since.elapsed() < Duration::from_millis(600),
                    _ => false,
                };
                if want != ducked {
                    let (l, r) = *levels.lock().unwrap();
                    if platform.other_apps_audio(if want { vol } else { 1.0 }, l, r).is_err() && want {
                        // Not supported here: stop trying.
                        mode.store(0, Ordering::Relaxed);
                        continue;
                    }
                    ducked = want;
                }
            }
        });
    }

    // --- braille display keys -------------------------------------------

    pub(super) fn braille_key(&mut self, code: u64) {
        use speechyaap_platform::brlapi::keys::{decode, Key as BK};
        match decode(code) {
            BK::ScrollBack | BK::ScrollForward => {
                let fwd = matches!(decode(code), BK::ScrollForward);
                let moved = self.braille.as_mut().is_some_and(|b| b.scroll(fwd));
                if !moved {
                    // At the end of the line, continue on the next one (NVDA).
                    self.run_command(if fwd { Command::ReviewNextLine } else { Command::ReviewPrevLine }, 0);
                }
            }
            BK::LineUp => self.run_command(Command::ReviewPrevLine, 0),
            BK::LineDown => self.run_command(Command::ReviewNextLine, 0),
            BK::Top | BK::Home => {
                self.extra_command(Command::BrailleToFocus, 0);
            }
            BK::Bottom => self.run_command(Command::ReviewBottom, 0),
            BK::Route(cell) => {
                let offset = self.braille.as_ref().map(|b| b.route(cell)).unwrap_or(cell);
                let focus = self.focus.clone();
                let text = focus.as_ref().filter(|_| self.focus_info.role.is_editable_text()).and_then(|f| f.text());
                match (focus, text) {
                    (Some(f), Some(t)) => {
                        // The display shows the caret's line: route within it.
                        let v = TextView::new(&t.text);
                        let (ls, le) = v.unit_range(t.caret, Unit::Line);
                        let off = (ls + offset).min(le);
                        f.set_caret(off);
                        if let Some(c) = v.char_at(off) {
                            self.say_char(c);
                        }
                    }
                    _ => {
                        if let Some(n) = self.navigator.clone().or_else(|| self.focus.clone()) {
                            if !n.activate() {
                                n.set_focus();
                            }
                        }
                    }
                }
            }
            BK::Dots(0) => {
                let _ = self.platform.inject(&SyntheticInput::Type(" ".into()));
            }
            BK::Dots(d) => match back_translate(d) {
                Some(c) => {
                    let _ = self.platform.inject(&SyntheticInput::Type(c.to_string()));
                }
                None => self.sound(Earcon::Error),
            },
            BK::Char(c) => {
                let _ = self.platform.inject(&SyntheticInput::Type(c.to_string()));
            }
            BK::Other(k) => log::debug!("braille key {k:#x} not bound"),
        }
    }

    // --- add-ons --------------------------------------------------------

    fn load_addons(&mut self, report: bool) {
        let dir = addons::addons_dir(&self.cfg_path);
        let (list, bound, errors) = addons::load(&dir);
        for e in &errors {
            log::warn!("add-on: {e}");
        }
        let mut keys = self.router.addon_keys.lock().unwrap();
        keys.clear();
        for (i, b) in bound.iter().enumerate() {
            keys.insert(b.gesture, i);
        }
        drop(keys);
        self.x.addons = bound;
        self.x.addon_count = list.len();
        if report {
            let mut t = format!("{} add-on{} loaded", list.len(), if list.len() == 1 { "" } else { "s" });
            if !errors.is_empty() {
                t.push_str(&format!(", {} problems: {}", errors.len(), errors.join("; ")));
            }
            self.answer(t);
        }
    }

    pub(super) fn run_addon(&mut self, i: usize) {
        let Some(b) = self.x.addons.get(i).cloned() else { return };
        if !b.cmd.applies_to(&self.app_name) {
            // Not for this app: give the key to the application.
            let mods = b.gesture.mods;
            if !mods.has(Mods::SPEECHYAAP) {
                let _ = self.platform.inject(&SyntheticInput::Key(b.gesture.to_string()));
            }
            return;
        }
        for k in &b.cmd.keys {
            if let Err(e) = self.platform.inject(&SyntheticInput::Key(k.clone())) {
                self.answer(format!("{}: {e}", b.addon));
                return;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        if !b.cmd.say.is_empty() {
            let t = b.cmd.say.clone();
            self.answer(t);
        }
        if !b.cmd.run.is_empty() {
            let (run, dir, tx, name) = (b.cmd.run.clone(), b.dir.clone(), self.tx.clone(), b.addon.clone());
            let _ = std::thread::Builder::new().name("addon".into()).spawn(move || {
                let out = if cfg!(windows) {
                    std::process::Command::new("cmd").args(["/C", &run]).current_dir(&dir).output()
                } else {
                    std::process::Command::new("sh").args(["-c", &run]).current_dir(&dir).output()
                };
                let text = match out {
                    Ok(o) => {
                        let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
                        if s.is_empty() && !o.status.success() {
                            format!("{name} failed: {}", String::from_utf8_lossy(&o.stderr).trim())
                        } else {
                            s
                        }
                    }
                    Err(e) => format!("{name} failed: {e}"),
                };
                if !text.is_empty() {
                    let _ = tx.send(AppEvent::Speak(text));
                }
            });
        }
    }

    /// Is this key one the user typed (for terminal echo)?
    pub(super) fn is_typing_key(k: Key) -> bool {
        matches!(k, Key::Char(_) | Key::Space | Key::Enter | Key::Backspace | Key::Tab)
    }
}

fn fmt_level(l: f64) -> String {
    if l.fract() == 0.0 {
        format!("{}", l as i64)
    } else {
        format!("{l:.1}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nano_screen() {
        let screen = "  GNU nano 7.2   notes.txt\nhello world\n\n[ Wrote 1 line ]\n^G Help  ^O Write Out  ^W Where Is\n^X Exit  ^R Read File  M-U Undo\n";
        let (status, help) = terminal_lines(screen);
        assert_eq!(status.as_deref(), Some("[ Wrote 1 line ]"));
        assert_eq!(help.len(), 2);
        assert_eq!(speak_shortcut_line(&help[1]), "control X Exit, control R Read File, alt U Undo");
        let (status, help) = terminal_lines("$ ls\nfile.txt\n$ ");
        assert_eq!(status.as_deref(), Some("$"));
        assert!(help.is_empty());
        assert!(is_terminal("Terminal") && is_terminal("WindowsTerminal.exe") && is_terminal("gnome-terminal-server"));
        assert!(!is_terminal("Safari"));
    }
}
