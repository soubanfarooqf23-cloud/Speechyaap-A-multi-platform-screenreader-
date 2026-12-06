//! Universal file commands and clipboard feedback.
//!
//! The same keys work in Finder, File Explorer and the Linux file managers:
//! Enter opens, Backspace goes up, Delete trashes, Control+C/X/V copy, cut
//! and paste, F2 renames, Control+Shift+N makes a folder. Speechyaap sends each
//! system's own shortcut (Finder's Command+Down, Command+Option+V to move...)
//! and says what happened. In text, copy, cut, paste, select all and undo are
//! announced the way NVDA's add-ons do.

use super::App;
use speechyaap_core::commands::Command;
use speechyaap_core::events::AppEvent;
use speechyaap_core::keys::{Gesture, Key, Mods};
use speechyaap_core::model::{Node, NodeInfo, Role, States};
use speechyaap_core::platform::SyntheticInput;
use speechyaap_core::text::TextView;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// This system's own shortcut for a file command (gesture syntax).
pub fn native_file_key(cmd: Command, cut_pending: bool) -> Option<&'static str> {
    use Command::*;
    if cfg!(target_os = "macos") {
        Some(match cmd {
            FileOpen => "command+downArrow",
            FileParent => "command+upArrow",
            FileTrash => "command+backspace",
            // Finder has no cut: copy now, and "move here" on paste.
            FileCopy | FileCut => "command+c",
            FilePaste if cut_pending => "command+alt+v",
            FilePaste => "command+v",
            FileSelectAll => "command+a",
            FileRename => "enter",
            FileNewFolder => "command+shift+n",
            FileCopyPath => "command+alt+c",
            FileProperties => "command+i",
            FileGoTo => "command+shift+g",
            _ => return None,
        })
    } else if cfg!(windows) {
        Some(match cmd {
            FileOpen => "enter",
            FileParent => "alt+upArrow",
            FileTrash => "delete",
            FileCopy => "control+c",
            FileCut => "control+x",
            FilePaste => "control+v",
            FileSelectAll => "control+a",
            FileRename => "f2",
            FileNewFolder => "control+shift+n",
            FileCopyPath => "control+shift+c",
            FileProperties => "alt+enter",
            FileGoTo => "alt+d",
            _ => return None,
        })
    } else {
        Some(match cmd {
            FileOpen => "enter",
            FileParent => "alt+upArrow",
            FileTrash => "delete",
            FileCopy => "control+c",
            FileCut => "control+x",
            FilePaste => "control+v",
            FileSelectAll => "control+a",
            FileRename => "f2",
            FileNewFolder => "control+shift+n",
            FileProperties => "control+i",
            FileGoTo => "control+l",
            _ => return None,
        })
    }
}

/// "untitled.txt", "untitled 2.txt", ... — the first name not taken.
pub fn unique_name(dir: &std::path::Path, stem: &str, ext: &str) -> std::path::PathBuf {
    let first = dir.join(format!("{stem}.{ext}"));
    if !first.exists() {
        return first;
    }
    (2..10_000).map(|n| dir.join(format!("{stem} {n}.{ext}"))).find(|p| !p.exists()).unwrap_or(first)
}

fn snippet(t: &str) -> String {
    let t = t.trim();
    let n = t.chars().count();
    if n > 100 {
        format!("{} ... {n} characters", t.chars().take(80).collect::<String>())
    } else {
        t.to_string()
    }
}

/// Marks an automatic folder announcement after Open / Parent.
const AUTO: u32 = 1000;

pub(super) fn is_collection(role: Role) -> bool {
    matches!(role, Role::Tree | Role::List | Role::Table | Role::Grid)
}

pub(super) fn may_own_icons(role: Role) -> bool {
    matches!(role, Role::Group | Role::Pane | Role::Unknown)
}

pub(super) fn outside_file_view(info: &NodeInfo) -> bool {
    info.is_sidebar || matches!(info.role, Role::Toolbar | Role::Menu | Role::MenuBar | Role::Dialog | Role::Alert)
        || [info.name.as_str(), info.role_text.as_str()].iter().any(|s| s.eq_ignore_ascii_case("sidebar")
            || s.eq_ignore_ascii_case("source list") || s.eq_ignore_ascii_case("navigation pane"))
}

// Search window containers only. A folder with thousands of rows must cost
// the same to focus as an empty folder. Skip the sidebar and toolbar branches.
fn find_file_view(window: Node) -> Option<Node> {
    let mut queue = std::collections::VecDeque::from([window]);
    let mut seen = std::collections::HashSet::new();
    while let Some(node) = queue.pop_front() {
        if !seen.insert(node.key()) { continue; }
        if seen.len() > 200 { break; }
        let info = node.info();
        if outside_file_view(&info) || info.states.contains(States::INVISIBLE) { continue; }
        if is_collection(info.role) || (may_own_icons(info.role) && node.selected_items().is_some()) {
            return Some(node);
        }
        if may_own_icons(info.role) || matches!(info.role, Role::Window | Role::Application | Role::TabPanel) {
            queue.extend(node.children().into_iter().take(128));
        }
    }
    None
}

impl App {
    pub(super) fn focus_file_list(&mut self) {
        if !super::is_file_manager(&self.app_name) {
            return self.answer("Open a file manager to use the file list.");
        }
        let view = self.selection_owner.clone().filter(|_| self.router.file_manager.load(Ordering::Relaxed))
            .or_else(|| self.platform.foreground_window().and_then(find_file_view));
        let Some(view) = view else { return self.answer("No file list found in this window."); };
        let target = if self.is_focus(&view) || view.set_focus() {
            view
        } else if let Some(item) = view.selected_items().and_then(|items| items.into_iter().next()).filter(|n| n.set_focus()) {
            item
        } else {
            return self.answer("The file list did not accept keyboard focus.");
        };
        self.explore = false;
        self.focus_info = NodeInfo::default();
        self.on_focus(target);
        self.announce_folder();
    }

    fn after(&self, ms: u64, cmd: Command) {
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(ms));
            let _ = tx.send(AppEvent::Command { cmd, repeat: AUTO });
        });
    }

    pub(super) fn file_command(&mut self, cmd: Command) {
        use Command::*;
        if !self.router.file_manager.load(Ordering::Relaxed) {
            return;
        }
        if cmd == FileWhere {
            return self.announce_folder();
        }
        if cmd == FileNewFile {
            return self.new_text_file();
        }
        let selected = self.selection_owner.as_ref().and_then(|owner| owner.selected_items());
        let what = match selected.as_deref().unwrap_or(&[]) {
            [] => String::new(),
            [one] => super::item_name(one),
            many => format!("{} items", many.len()),
        };
        let Some(key) = native_file_key(cmd, self.cut_pending) else {
            return self.answer(format!("{} is not available in this file manager", cmd.description().to_lowercase()));
        };
        if matches!(cmd, FileCopy | FileCut | FileTrash | FileCopyPath | FileRename)
            && selected.as_ref().is_some_and(Vec::is_empty)
        {
            return self.answer("nothing selected");
        }
        // Capture the origin before Finder processes the shortcut. On local
        // folders the title and the focus can already have changed on return.
        let origin = matches!(cmd, FileOpen | FileParent).then(|| {
            let title = self.platform.foreground_window().map(|w| w.info().name).unwrap_or_default();
            (title, self.platform.current_folder(), Instant::now() + Duration::from_secs(2))
        });
        if let Err(e) = self.platform.inject(&SyntheticInput::Key(key.to_string())) {
            return self.answer(e);
        }
        self.injected_at = Some(std::time::Instant::now());
        match cmd {
            FileOpen | FileParent => {
                let waiting = self.folder_before.is_some();
                self.folder_before = origin;
                if !waiting { self.after(180, FileWhere); }
            }
            FileTrash => self.answer(format!("{what} moved to the trash")),
            FileCopy => {
                self.cut_pending = false;
                self.answer(format!("{what} copied"));
            }
            FileCut => {
                self.cut_pending = cfg!(target_os = "macos");
                self.answer(format!("{what} cut, paste to move"));
            }
            FilePaste => {
                let moved = std::mem::take(&mut self.cut_pending);
                self.answer(if moved { "moved here" } else { "pasted" });
            }
            FileSelectAll => {
                let n = self.selection_owner.as_ref().map(|f| f.child_count()).unwrap_or(0);
                self.answer(format!("all {n} items selected"));
            }
            FileRename => self.answer(format!("rename {what}")),
            FileNewFolder => self.answer("new folder, type a name and press enter"),
            FileCopyPath => self.answer(format!("path of {what} copied")),
            _ => {}
        }
    }

    /// "Documents, 12 items, Report.pdf selected" — after entering a folder
    /// (automatically) or on request (speechyaap+alt+w).
    fn announce_folder(&mut self) {
        let title = self.platform.foreground_window().map(|w| w.info().name).unwrap_or_default();
        let mut parts = vec![if title.is_empty() { "folder".to_string() } else { title }];
        if let Some(view) = &self.selection_owner {
            let n = view.child_count();
            parts.push(match n {
                0 => "empty".into(),
                1 => "1 item".into(),
                _ => format!("{n} items"),
            });
            if let Some(sel) = view.selected_items().and_then(|s| s.into_iter().next()) {
                parts.push(format!("{} selected", super::item_name(&sel)));
            }
        }
        self.say_now(parts.join(", "));
    }

    pub(super) fn auto_folder_announcement(&mut self) {
        let Some((title, path, deadline)) = &self.folder_before else { return };
        if self.router.file_manager.load(Ordering::Relaxed) {
            let window = self.platform.foreground_window();
            let now = window.as_ref().map(|w| w.info().name).unwrap_or_default();
            // Finder renames the window before focus reaches the new list:
            // wait for the list, or the old folder's item count is read.
            let in_window = |n: &Node| {
                let Some(w) = &window else { return true };
                let mut cur = Some(n.clone());
                for _ in 0..40 {
                    match cur {
                        Some(c) if c.key() == w.key() => return true,
                        Some(c) => cur = c.parent(),
                        None => return false,
                    }
                }
                false
            };
            let ready = self.selection_owner.as_ref().map_or(true, in_window);
            if ready && !now.is_empty() && (now != *title || path.as_ref().zip(self.platform.current_folder().as_ref()).is_some_and(|(a,b)| a != b)) {
                self.folder_before = None;
                return self.announce_folder();
            }
        }
        if Instant::now() < *deadline {
            self.after(220, super::Command::FileWhere);
        } else {
            self.folder_before = None;
        }
    }

    fn new_text_file(&mut self) {
        let Some(dir) = self.platform.current_folder() else { return self.answer("can't tell which folder is open here") };
        let path = unique_name(&dir, "untitled", "txt");
        match std::fs::write(&path, b"") {
            Ok(()) => {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.answer(format!("created {name}"));
            }
            Err(e) => self.answer(format!("could not create the file: {e}")),
        }
    }

    /// Speaks what copy, cut, paste, select all, undo and redo did in text.
    pub(super) fn clipboard_echo(&mut self, g: Gesture) {
        let primary = if cfg!(target_os = "macos") { Mods::META } else { Mods::CTRL };
        if !g.mods.has(primary) || g.mods.has(Mods::ALT) || g.mods.has(Mods::SPEECHYAAP) {
            return;
        }
        let shift = g.mods.has(Mods::SHIFT);
        let Key::Char(c) = g.key else { return };
        let selected = self
            .focus_text
            .as_ref()
            .map(|t| TextView::new(&t.text).slice(t.selection.0.min(t.selection.1), t.selection.0.max(t.selection.1)))
            .unwrap_or_default();
        match (c.to_ascii_lowercase(), shift) {
            ('c', false) | ('x', false) => {
                let verb = if c.eq_ignore_ascii_case(&'c') { "copied" } else { "cut" };
                if !selected.is_empty() {
                    return self.say_now(format!("{verb}, {}", snippet(&selected)));
                }
                // Selection unknown to Speechyaap (web pages): read the clipboard.
                let (p, tx) = (self.platform.clone(), self.tx.clone());
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(150));
                    if let Some(t) = p.clipboard_text().filter(|t| !t.trim().is_empty()) {
                        let _ = tx.send(AppEvent::Speak(format!("{verb}, {}", snippet(&t))));
                    }
                });
            }
            ('v', false) => {
                let (p, tx) = (self.platform.clone(), self.tx.clone());
                std::thread::spawn(move || {
                    let t = p.clipboard_text().unwrap_or_default();
                    let msg = if t.trim().is_empty() { "pasted".to_string() } else { format!("pasted, {}", snippet(&t)) };
                    let _ = tx.send(AppEvent::Speak(msg));
                });
            }
            ('a', false) => {
                let n = self.focus_text.as_ref().map(|t| t.text.chars().count()).unwrap_or(0);
                self.say_now(if n > 0 { format!("all selected, {n} characters") } else { "all selected".to_string() });
            }
            ('z', false) => self.say_now("undo"),
            ('z', true) | ('y', false) => self.say_now("redo"),
            ('s', false) => self.say_now("saved"),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_keys_and_names() {
        assert!(native_file_key(Command::FileOpen, false).is_some());
        if cfg!(target_os = "macos") {
            assert_eq!(native_file_key(Command::FileOpen, false), Some("command+downArrow"));
            assert_eq!(native_file_key(Command::FilePaste, true), Some("command+alt+v"));
        }
        for c in speechyaap_core::commands::Command::ALL.iter().filter(|c| c.category() == "files") {
            if let Some(k) = native_file_key(*c, false) {
                assert!(k.parse::<Gesture>().is_ok(), "{k}");
            }
        }
        let d = std::env::temp_dir().join(format!("speechyaap-un-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(unique_name(&d, "untitled", "txt").file_name().unwrap(), "untitled.txt");
        std::fs::write(d.join("untitled.txt"), b"").unwrap();
        assert_eq!(unique_name(&d, "untitled", "txt").file_name().unwrap(), "untitled 2.txt");
        let _ = std::fs::remove_dir_all(d);
        assert_eq!(snippet("  hi  "), "hi");
    }
}
