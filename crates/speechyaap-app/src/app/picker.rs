//! Pop-up lists that work in every application: the actions menu (VoiceOver's
//! VO+Command+Space), the Dock, the menu bar's status menus, every item of a
//! long list (gathered by scrolling through it, so chat lists that only show
//! a screenful at a time are complete), and the voice-message key.

use super::menu::Ui;
use super::{item_label, App};
use speechyaap_core::events::AppEvent;
use speechyaap_core::keys::{Gesture, Key, Mods};
use speechyaap_core::model::{Node, Role};
use speechyaap_core::platform::{Earcon, MouseButton, SyntheticInput};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// What choosing an entry does.
#[derive(Clone)]
pub enum Pick {
    /// Perform this accessibility action on the object.
    Action(Node, String),
    /// A mouse click at the object's centre (left or right button).
    Click(Node, MouseButton),
    /// Press it (Dock icons, status menus, buttons).
    Press(Node),
    /// An entry of a long list: scroll to it (page from the top) and open it.
    ListEntry { list: Node, label: String, page: usize },
}

/// Pages scrolled at most while reading a long list (a few thousand items).
const MAX_PAGES: usize = 120;

impl App {
    pub(super) fn open_picker(&mut self, title: &str, items: Vec<(String, Pick)>) {
        if items.is_empty() {
            self.sound(Earcon::Error);
            return self.answer(format!("{title}: nothing found"));
        }
        let n = items.len();
        let first = items[0].0.clone();
        self.ui = Some(Ui::Picker { items, idx: 0, typed: String::new(), typed_at: Instant::now() });
        self.router.capture.store(true, Ordering::SeqCst);
        self.sound(Earcon::MenuOpen);
        self.say_now(format!("{title}, {n} items. {first}, 1 of {n}"));
    }

    pub(super) fn picker_key(&mut self, g: Gesture) {
        let Some(Ui::Picker { items, idx, typed, typed_at, .. }) = &mut self.ui else { return };
        let n = items.len();
        let plain = g.mods.without(Mods::SHIFT) == Mods::NONE;
        let new_idx = match g.key {
            Key::Escape => return self.close_ui(true),
            Key::Down | Key::Tab if !g.mods.has(Mods::SHIFT) => (*idx + 1) % n,
            Key::Up | Key::Tab => (*idx + n - 1) % n,
            Key::Home | Key::PageUp => 0,
            Key::End | Key::PageDown => n - 1,
            Key::Enter | Key::Space | Key::NumpadEnter => {
                let pick = items[*idx].1.clone();
                self.close_ui(false);
                return self.picker_choose(pick);
            }
            Key::Char(c) if plain => {
                // Type-ahead: the next entry starting with what was typed.
                if typed_at.elapsed() > Duration::from_millis(900) {
                    typed.clear();
                }
                typed.extend(c.to_lowercase());
                *typed_at = Instant::now();
                let pref = typed.clone();
                let start = if pref.chars().count() == 1 { *idx + 1 } else { *idx };
                match (0..n).map(|k| (start + k) % n).find(|&k| items[k].0.to_lowercase().starts_with(&pref)) {
                    Some(k) => k,
                    None => return self.sound(Earcon::Error),
                }
            }
            _ => return,
        };
        *idx = new_idx;
        let t = format!("{}, {} of {n}", items[new_idx].0, new_idx + 1);
        self.say_now(t);
    }

    fn picker_choose(&mut self, pick: Pick) {
        match pick {
            Pick::Action(node, id) => {
                if !node.do_action(&id) {
                    self.sound(Earcon::Error);
                    self.answer("that action did not work here");
                }
            }
            Pick::Click(node, button) => match node.info().bounds {
                Some(b) => {
                    node.scroll_into_view();
                    let (x, y) = b.center();
                    let _ = self.platform.inject(&SyntheticInput::Click { x, y, button });
                }
                None => self.answer("it has no position on screen"),
            },
            Pick::Press(node) => {
                let role = node.info().role;
                self.activate_checked(&node, role);
            }
            Pick::ListEntry { list, label, page } => {
                self.answer(label.clone());
                let tx = self.tx.clone();
                // Scrolling takes a moment: off the main loop.
                let _ = std::thread::Builder::new().name("list-go".into()).spawn(move || {
                    if let Some(item) = scroll_to_entry(&list, &label, page) {
                        let _ = tx.send(AppEvent::ListChosen(item));
                    } else {
                        let _ = tx.send(AppEvent::Speak(format!("{label} is no longer in the list")));
                    }
                });
            }
        }
    }

    /// The object the actions menu and similar commands act on: the reading
    /// cursor in browse mode, else the navigator / focus.
    pub(super) fn current_object(&self) -> Option<Node> {
        if self.router.browse_mode.load(Ordering::Relaxed) {
            if let Some(n) = self.browse.as_ref().and_then(|b| b.current()).and_then(|it| it.node.clone()) {
                return Some(n);
            }
        }
        self.navigator.clone().or_else(|| self.focus.clone()).or_else(|| self.platform.focused())
    }

    /// VoiceOver's actions menu: everything the current object can do.
    pub(super) fn actions_menu(&mut self) {
        let Some(node) = self.current_object() else { return self.answer("no object") };
        let info = node.info();
        // Rows and icons often carry their actions on the cell or image
        // inside, or on the row around them.
        let candidates = std::iter::once(node.clone()).chain(node.children().into_iter().take(3)).chain(node.parent());
        let mut items: Vec<(String, Pick)> = vec![];
        for n in candidates {
            for (id, label) in n.actions() {
                if !items.iter().any(|(l, _)| *l == label) {
                    items.push((label, Pick::Action(n.clone(), id)));
                }
            }
            if !items.is_empty() {
                break;
            }
        }
        if info.bounds.is_some() {
            // Always possible, and what works when an app ignores the others.
            items.push(("click".into(), Pick::Click(node.clone(), MouseButton::Left)));
            items.push(("right click, context menu".into(), Pick::Click(node.clone(), MouseButton::Right)));
        }
        let name = item_label(&node);
        let title = if name.is_empty() { "Actions".to_string() } else { format!("Actions for {name}") };
        self.open_picker(&title, items);
    }

    /// The Dock, the menu bar, or the status menus (Wi-Fi, battery, clock).
    pub(super) fn shell_menu(&mut self, part: &str, repeat: u32) {
        match (part, repeat) {
            ("menubar", 0) => {
                // Open the front app's own menu, like Control+F2 then Down:
                // the native menu takes the arrows from there.
                let bar = self.platform.shell_items("menubar");
                match bar.get(1).or_else(|| bar.first()) {
                    Some(m) => {
                        if !m.activate() {
                            self.answer("the menu bar did not open");
                        }
                    }
                    None => {
                        // Windows and Linux menus open with F10.
                        let _ = self.platform.inject(&SyntheticInput::Key("f10".into()));
                    }
                }
            }
            ("menubar", _) => {
                let _ = self.platform.inject(&SyntheticInput::Key("escape".into()));
                let items = self.platform.shell_items("extras");
                let items = items.into_iter().map(|n| (shell_label(&n), Pick::Press(n))).filter(|(l, _)| !l.is_empty()).collect();
                self.open_picker("Status menus", items);
            }
            ("dock", _) => {
                let items = self.platform.shell_items("dock");
                if items.is_empty() && !cfg!(target_os = "macos") {
                    // The Windows taskbar takes the keyboard with Windows+T.
                    let _ = self.platform.inject(&SyntheticInput::Key(if cfg!(windows) { "win+t".into() } else { "super".into() }));
                    return;
                }
                let items = items.into_iter().map(|n| (shell_label(&n), Pick::Press(n))).filter(|(l, _)| !l.is_empty()).collect();
                self.open_picker("Dock", items);
            }
            _ => {}
        }
    }

    /// Every item of the list around the reading cursor or focus (or the
    /// window's biggest list), gathered by scrolling through all of it.
    pub(super) fn list_items(&mut self) {
        let Some(list) = self.list_target() else { return self.answer("no list here") };
        let name = list.info().name;
        self.say_now(format!("reading {}", if name.is_empty() { "the list".to_string() } else { name }));
        let tx = self.tx.clone();
        let _ = std::thread::Builder::new().name("list-read".into()).spawn(move || {
            let entries = collect_list(&list);
            let _ = tx.send(AppEvent::ListRead(list, entries));
        });
    }

    pub(super) fn on_list_read(&mut self, list: Node, entries: Vec<(String, usize)>) {
        let name = list.info().name;
        let title = if name.is_empty() { "List".to_string() } else { name };
        let items = entries.into_iter().map(|(label, page)| (label.clone(), Pick::ListEntry { list: list.clone(), label, page })).collect();
        self.open_picker(&title, items);
    }

    /// A chosen list entry is on screen: open it (WhatsApp opens the chat).
    pub(super) fn on_list_chosen(&mut self, item: Node) {
        item.scroll_into_view();
        item.select();
        let role = item.info().role;
        self.activate_checked(&item, role);
    }

    fn list_target(&self) -> Option<Node> {
        let is_list = |r: Role| matches!(r, Role::List | Role::Table | Role::Grid | Role::Tree);
        // The list the reading cursor is in.
        if let Some(b) = self.browse.as_ref().filter(|_| self.router.browse_mode.load(Ordering::Relaxed)) {
            let owner = (0..=b.pos.min(b.items.len().saturating_sub(1))).rev().find(|&k| {
                let it = &b.items[k];
                it.marker && is_list(it.info.role) && it.end >= b.pos && it.node.is_some()
            });
            if let Some(k) = owner {
                return b.items[k].node.clone();
            }
        }
        // The list holding the focus.
        let mut cur = self.focus.clone();
        for _ in 0..8 {
            let Some(n) = cur else { break };
            if is_list(n.info().role) {
                return Some(n);
            }
            cur = n.parent();
        }
        // The window's biggest list.
        let b = self.browse.as_ref()?;
        (0..b.items.len())
            .filter(|&k| b.items[k].marker && is_list(b.items[k].info.role) && b.items[k].node.is_some())
            .max_by_key(|&k| b.items[k].end - k)
            .and_then(|k| b.items[k].node.clone())
    }

    /// Record a voice message: the app's record / voice / microphone button
    /// (WhatsApp, Telegram, Messages, Signal...).
    pub(super) fn voice_message(&mut self) {
        let Some(w) = self.platform.foreground_window() else { return };
        let found = find_node(&w, 14, &|n| {
            let i = n.info();
            matches!(i.role, Role::Button | Role::ToggleButton) && {
                let t = format!("{} {}", i.name, i.description).to_lowercase();
                ["voice message", "voice note", "record", "microphone", "audio message", "push to talk"].iter().any(|k| t.contains(k))
            }
        });
        match found {
            Some(b) => {
                let name = b.info().name;
                self.answer(name);
                self.activate_checked(&b, Role::Button);
            }
            None => {
                self.sound(Earcon::Error);
                self.answer("no voice message button here; open a chat first");
            }
        }
    }
}

fn shell_label(n: &Node) -> String {
    let i = n.info();
    let mut t = if i.name.is_empty() { i.description.clone() } else { i.name.clone() };
    if !i.value.is_empty() && i.value != t {
        t = format!("{t}, {}", i.value);
    }
    t
}

fn find_node(root: &Node, depth: u32, want: &dyn Fn(&Node) -> bool) -> Option<Node> {
    if want(root) {
        return Some(root.clone());
    }
    if depth == 0 {
        return None;
    }
    root.children().into_iter().take(400).find_map(|k| find_node(&k, depth - 1, want))
}

/// Scroll the list (or the area around it) by a page.
fn scroll(list: &Node, down: bool) -> bool {
    let mut cur = Some(list.clone());
    for _ in 0..4 {
        let Some(n) = cur else { return false };
        if n.scroll_page(down) {
            return true;
        }
        cur = n.parent();
    }
    false
}

fn visible_labels(list: &Node) -> Vec<String> {
    list.children().into_iter().take(500).map(|k| item_label(&k)).filter(|l| !l.trim().is_empty()).collect()
}

fn settle() {
    std::thread::sleep(Duration::from_millis(160));
}

/// Scroll to the top, then page down to the bottom, noting every entry and
/// the page it was on. Lists that hold everything at once never scroll.
pub(super) fn collect_list(list: &Node) -> Vec<(String, usize)> {
    let start = visible_labels(list);
    for _ in 0..MAX_PAGES {
        let before = visible_labels(list);
        if !scroll(list, false) {
            break;
        }
        settle();
        if visible_labels(list) == before {
            break;
        }
    }
    let mut out: Vec<(String, usize)> = vec![];
    let mut seen = std::collections::HashSet::new();
    for page in 0..MAX_PAGES {
        let now = visible_labels(list);
        for l in &now {
            if seen.insert(l.clone()) {
                out.push((l.clone(), page));
            }
        }
        if !scroll(list, true) {
            break;
        }
        settle();
        if visible_labels(list) == now {
            break;
        }
    }
    // Back to where the user was.
    if let Some(first) = start.first() {
        if let Some((_, page)) = out.iter().find(|(l, _)| l == first) {
            go_to_page(list, *page);
        }
    }
    out
}

fn go_to_page(list: &Node, page: usize) {
    for _ in 0..MAX_PAGES {
        let before = visible_labels(list);
        if !scroll(list, false) {
            break;
        }
        settle();
        if visible_labels(list) == before {
            break;
        }
    }
    for _ in 0..page {
        scroll(list, true);
        settle();
    }
}

fn scroll_to_entry(list: &Node, label: &str, page: usize) -> Option<Node> {
    let find = |l: &Node| l.children().into_iter().take(500).find(|k| item_label(k) == label);
    if let Some(n) = find(list) {
        return Some(n);
    }
    go_to_page(list, page);
    find(list).or_else(|| {
        // Rows shift as messages arrive: look a page either side.
        scroll(list, true);
        settle();
        find(list)
    })
}
