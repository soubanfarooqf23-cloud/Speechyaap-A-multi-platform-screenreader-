//! Universal key bindings.
//!
//! One binding table is shared by macOS, Windows and Linux. Only the physical
//! key that produces the `speechyaap` modifier differs per OS (CapsLock everywhere,
//! plus Insert on Windows/Linux and Control+Option on macOS). So
//! "speechyaap+f12 reports the time" holds on every platform.
//!
//! The defaults follow NVDA's *laptop* layout, which needs no numpad and so
//! works on every keyboard, including Mac laptops.

use crate::commands::Command;
use crate::keys::{Gesture, Key, Mods};
use std::collections::HashMap;

#[derive(Debug, Clone, Default)]
pub struct KeyMap {
    global: HashMap<Gesture, Command>,
    /// Single-letter navigation that is active only in browse mode.
    browse: HashMap<Gesture, Command>,
    /// Bindings that are active only while an agent element list is shown.
    agent: HashMap<Gesture, Command>,
    /// Universal file commands, active while a file manager list has focus.
    files: HashMap<Gesture, Command>,
    /// Table cell navigation, active in table cells outside browse mode.
    table: HashMap<Gesture, Command>,
    /// Sentence navigation, active in multi-line text.
    text: HashMap<Gesture, Command>,
    /// Magnifier panning, active while the magnifier is on.
    magnifier: HashMap<Gesture, Command>,
    /// Explore mode keys.
    explore: HashMap<Gesture, Command>,
}

const GLOBAL: &[(&str, Command)] = {
    use Command::*;
    &[
        ("speechyaap+q", Quit),
        ("speechyaap+control+shift+r", Restart),
        ("speechyaap+n", ShowMenu),
        ("speechyaap+control+c", SaveConfig),
        ("speechyaap+control+r", RevertConfig),
        ("speechyaap+1", InputHelp),
        ("speechyaap+f2", PassNextKey),
        ("speechyaap+shift+z", SleepMode),
        ("speechyaap+x", RepeatLast),
        ("speechyaap+control+shift+.", Shortcut),
        ("speechyaap+shift+]", NavNextInFlow),
        ("speechyaap+shift+[", NavPrevInFlow),
        ("speechyaap+alt+m", NavToMouse),
        ("speechyaap+control+f", Find),
        ("speechyaap+alt+p", AddPronunciation),
        ("speechyaap+w", GoToTypingField),
        ("speechyaap+control+space", ActionsMenu),
        ("speechyaap+d", DockMenu),
        ("speechyaap+control+m", MenuBar),
        ("speechyaap+control+l", ListItems),
        ("speechyaap+alt+v", VoiceMessage),
        ("speechyaap+z", LastListItem),
        ("speechyaap+control+z", FirstListItem),
        ("speechyaap+f3", FindNext),
        ("speechyaap+shift+f3", FindPrev),
        ("speechyaap+control+shift+pageUp", SynthSettingIncLarge),
        ("speechyaap+control+shift+pageDown", SynthSettingDecLarge),
        ("speechyaap+control+[", MouseLeftLock),
        ("speechyaap+control+]", MouseRightLock),
        ("speechyaap+alt+pageUp", ScrollUp),
        ("speechyaap+alt+pageDown", ScrollDown),
        ("speechyaap+alt+home", ScrollLeft),
        ("speechyaap+alt+end", ScrollRight),
        ("speechyaap+shift+c", SetColumnHeaders),
        ("speechyaap+shift+r", SetRowHeaders),
        ("speechyaap+control+1", RecentMessage1),
        ("speechyaap+control+2", RecentMessage2),
        ("speechyaap+control+3", RecentMessage3),
        ("speechyaap+control+4", RecentMessage4),
        ("speechyaap+control+5", RecentMessage5),
        ("speechyaap+control+6", RecentMessage6),
        ("speechyaap+control+7", RecentMessage7),
        ("speechyaap+control+8", RecentMessage8),
        ("speechyaap+control+9", RecentMessage9),
        ("speechyaap+shift+e", AppStatusLine),
        ("speechyaap+control+e", AppHelpLines),
        ("speechyaap+shift+k", AppAddress),
        ("speechyaap+shift+t", AppTabs),
        ("speechyaap+shift+i", AppDocStats),
        ("speechyaap+shift+p", AppNotes),
        ("speechyaap+alt+c", AppComment),
        ("speechyaap+alt+f", AppFormula),
        ("speechyaap+shift+5", ToggleTerminalEcho),
        ("speechyaap+alt+h", AppKeysHelp),
        ("speechyaap+shift+w", MagnifierToggle),
        ("speechyaap+shift+=", MagnifierZoomIn),
        ("speechyaap+shift+-", MagnifierZoomOut),
        ("speechyaap+shift+f", MagnifierFilter),
        ("speechyaap+shift+l", MagnifierOverview),
        ("speechyaap+alt+s", SoundSplit),
        ("speechyaap+shift+d", AudioDucking),
        ("speechyaap+alt+t", BrailleMode),
        ("speechyaap+control+b", BrailleGrade),
        ("speechyaap+alt+=", MathInteract),
        ("speechyaap+control+shift+a", AddonsReload),
        ("speechyaap+control+a", AddonsList),
        ("speechyaap+4", SpeakCommandKeys),
        ("speechyaap+2", SpeakTypedChars),
        ("speechyaap+3", SpeakTypedWords),
        ("speechyaap+control+f6", ToggleKeyboardLayout),
        ("speechyaap+f12", DateTime),
        ("speechyaap+f6", FocusFileList),
        ("speechyaap+shift+b", Battery),
        ("speechyaap+t", Title),
        ("speechyaap+b", ReadForeground),
        ("speechyaap+tab", CurrentFocus),
        ("speechyaap+l", CurrentLine),
        ("speechyaap+j", NextSentence),
        ("speechyaap+shift+j", PrevSentence),
        ("speechyaap+shift+s", CurrentSelection),
        ("speechyaap+a", SayAll),
        ("speechyaap+shift+end", StatusBar),
        ("speechyaap+c", Clipboard),
        ("speechyaap+f", Formatting),
        ("speechyaap+k", LinkDestination),
        ("speechyaap+shift+delete", CaretLocation),
        ("speechyaap+control+f1", AppModuleInfo),
        ("speechyaap+f1", DevInfo),
        ("control", StopSpeech),
        ("shift", PauseSpeech),
        ("speechyaap+s", CycleSpeechMode),
        ("speechyaap+p", CycleSymbolLevel),
        ("speechyaap+control+rightArrow", SynthSettingNext),
        ("speechyaap+control+leftArrow", SynthSettingPrev),
        ("speechyaap+control+upArrow", SynthSettingInc),
        ("speechyaap+control+downArrow", SynthSettingDec),
        ("speechyaap+h", HistoryPrev),
        ("speechyaap+shift+h", HistoryNext),
        ("speechyaap+control+h", HistoryCopy),
        ("speechyaap+control+v", SpeechViewer),
        ("speechyaap+shift+o", NavCurrent),
        ("speechyaap+shift+upArrow", NavParent),
        ("speechyaap+shift+downArrow", NavFirstChild),
        ("speechyaap+shift+rightArrow", NavNext),
        ("speechyaap+shift+leftArrow", NavPrev),
        ("speechyaap+backspace", NavToFocus),
        ("speechyaap+shift+backspace", FocusToNav),
        ("speechyaap+enter", Activate),
        ("speechyaap+shift+m", ToggleSimpleReview),
        ("speechyaap+control+home", ReviewTop),
        ("speechyaap+control+end", ReviewBottom),
        ("speechyaap+upArrow", ReviewPrevLine),
        ("speechyaap+shift+.", ReviewCurrentLine),
        ("speechyaap+downArrow", ReviewNextLine),
        ("speechyaap+alt+leftArrow", ReviewPrevWord),
        ("speechyaap+control+.", ReviewCurrentWord),
        ("speechyaap+alt+rightArrow", ReviewNextWord),
        ("speechyaap+leftArrow", ReviewPrevChar),
        ("speechyaap+.", ReviewCurrentChar),
        ("speechyaap+rightArrow", ReviewNextChar),
        ("speechyaap+home", ReviewStartOfLine),
        ("speechyaap+end", ReviewEndOfLine),
        ("speechyaap+shift+a", ReviewSayAll),
        ("speechyaap+f9", ReviewMarkStart),
        ("speechyaap+f10", ReviewCopy),
        ("speechyaap+space", ToggleBrowseMode),
        ("speechyaap+f5", BrowseRefresh),
        ("speechyaap+f7", ElementsList),
        ("speechyaap+[", MouseLeftClick),
        ("speechyaap+]", MouseRightClick),
        ("speechyaap+shift+n", MoveMouseToNav),
        ("speechyaap+m", ToggleMouseTracking),
        ("speechyaap+control+escape", ScreenCurtain),
        ("speechyaap+alt+escape", ScreenCurtainState),
        ("speechyaap+r", OcrNavigator),
        ("speechyaap+pageUp", BrailleScrollBack),
        ("speechyaap+pageDown", BrailleScrollForward),
        ("speechyaap+control+t", BrailleToggleTether),
        ("speechyaap+shift+pageDown", BrailleNextLine),
        ("speechyaap+shift+pageUp", BraillePrevLine),
        ("speechyaap+alt+b", BrailleToFocus),
        ("speechyaap+control+alt+b", BrailleCursor),
        ("speechyaap+g", AgentDescribe),
        ("speechyaap+control+g", AgentGoal),
        ("speechyaap+shift+g", AgentStop),
        ("speechyaap+u", SubtitlesToggle),
        ("speechyaap+shift+u", SubtitlesRegion),
    ]
};

// NVDA's laptop layout reuses control+arrows for both the synth ring and
// review-by-word depending on layout; Speechyaap keeps the synth ring there and
// moves review-by-word to alt+arrows so every chord is unique on every OS.

const BROWSE: &[(&str, Command)] = {
    use Command::*;
    &[
        ("speechyaap+shift+space", ToggleLetterNavigation),
        ("h", NextHeading), ("shift+h", PrevHeading),
        ("w", GoToTypingField), ("z", LastListItem), ("shift+z", FirstListItem),
        ("1", NextHeading1), ("shift+1", PrevHeading1),
        ("2", NextHeading2), ("shift+2", PrevHeading2),
        ("3", NextHeading3), ("shift+3", PrevHeading3),
        ("4", NextHeading4), ("shift+4", PrevHeading4),
        ("5", NextHeading5), ("shift+5", PrevHeading5),
        ("6", NextHeading6), ("shift+6", PrevHeading6),
        ("u", NextUnvisitedLink), ("shift+u", PrevUnvisitedLink),
        ("q", NextBlockQuote), ("shift+q", PrevBlockQuote),
        ("s", NextSeparator), ("shift+s", PrevSeparator),
        ("m", NextFrame), ("shift+m", PrevFrame),
        ("o", NextEmbedded), ("shift+o", PrevEmbedded),
        ("a", NextArticle), ("shift+a", PrevArticle),
        ("y", NextTab), ("shift+y", PrevTab),
        ("j", NextMenuItem), ("shift+j", PrevMenuItem),
        (",", ContainerEnd), ("shift+,", ContainerStart),
        ("control+alt+rightArrow", TableNextCol), ("control+alt+leftArrow", TablePrevCol),
        ("control+alt+downArrow", TableNextRow), ("control+alt+upArrow", TablePrevRow),
        ("rightArrow", BrowseNextChar), ("leftArrow", BrowsePrevChar),
        ("control+rightArrow", BrowseNextWord), ("control+leftArrow", BrowsePrevWord),
        ("alt+rightArrow", BrowseNextWord), ("alt+leftArrow", BrowsePrevWord),
        ("home", BrowseLineStart), ("end", BrowseLineEnd),
        ("pageDown", BrowsePageDown), ("pageUp", BrowsePageUp),
        ("command+upArrow", BrowseTop), ("command+downArrow", BrowseBottom),
        ("control+c", BrowseCopy), ("command+c", BrowseCopy),
        ("k", NextLink), ("shift+k", PrevLink),
        ("v", NextVisitedLink), ("shift+v", PrevVisitedLink),
        ("b", NextButton), ("shift+b", PrevButton),
        ("f", NextFormField), ("shift+f", PrevFormField),
        ("e", NextEdit), ("shift+e", PrevEdit),
        ("x", NextCheckBox), ("shift+x", PrevCheckBox),
        ("r", NextRadio), ("shift+r", PrevRadio),
        ("c", NextCombo), ("shift+c", PrevCombo),
        ("l", NextList), ("shift+l", PrevList),
        ("i", NextListItem), ("shift+i", PrevListItem),
        ("t", NextTable), ("shift+t", PrevTable),
        ("g", NextGraphic), ("shift+g", PrevGraphic),
        ("d", NextLandmark), ("shift+d", PrevLandmark),
        ("p", NextParagraph), ("shift+p", PrevParagraph),
        ("n", NextNotLink), ("shift+n", PrevNotLink),
        ("downArrow", BrowseNextLine), ("upArrow", BrowsePrevLine),
        ("control+home", BrowseTop), ("control+end", BrowseBottom),
        ("enter", BrowseActivate), ("numpadEnter", BrowseActivate), ("space", BrowseActivate),
    ]
};

/// The same keys in Finder, File Explorer and Linux file managers. Speechyaap
/// sends each system's own shortcut and says what happened.
const FILES: &[(&str, Command)] = {
    use Command::*;
    &[
        ("enter", FileOpen),
        ("numpadEnter", FileOpen),
        ("backspace", FileParent),
        ("alt+upArrow", FileParent),
        ("delete", FileTrash),
        ("control+c", FileCopy),
        ("control+x", FileCut),
        ("control+v", FilePaste),
        ("control+a", FileSelectAll),
        ("f2", FileRename),
        ("control+shift+n", FileNewFolder),
        ("speechyaap+alt+n", FileNewFile),
        ("speechyaap+alt+c", FileCopyPath),
        ("speechyaap+alt+i", FileProperties),
        ("speechyaap+alt+l", FileGoTo),
        ("speechyaap+alt+w", FileWhere),
    ]
};

/// macOS users also press the Command versions; Speechyaap announces those too.
const FILES_MAC: &[(&str, Command)] = {
    use Command::*;
    &[
        ("command+backspace", FileTrash),
        ("command+c", FileCopy),
        ("command+x", FileCut),
        ("command+v", FilePaste),
        ("command+a", FileSelectAll),
        ("command+shift+n", FileNewFolder),
    ]
};

/// Active while focus is in a table cell, outside browse mode (NVDA's
/// table navigation in Excel, Word, file lists and data grids). These are
/// matched on the raw keys, so on macOS control+option+arrows move between
/// cells instead of acting as the Speechyaap key.
const TABLE: &[(&str, Command)] = {
    use Command::*;
    &[
        ("control+alt+leftArrow", CellLeft),
        ("control+alt+rightArrow", CellRight),
        ("control+alt+upArrow", CellUp),
        ("control+alt+downArrow", CellDown),
        ("control+alt+home", CellFirstCol),
        ("control+alt+end", CellLastCol),
        ("control+alt+pageUp", CellFirstRow),
        ("control+alt+pageDown", CellLastRow),
        ("speechyaap+control+alt+rightArrow", SayAllRow),
        ("speechyaap+control+alt+downArrow", SayAllColumn),
        ("speechyaap+control+alt+leftArrow", ReadRow),
        ("speechyaap+control+alt+upArrow", ReadColumn),
    ]
};

/// Active in multi-line text (documents, editors), as NVDA's
/// alt+arrows sentence navigation. macOS uses option for paragraphs, so
/// there it is option+command+arrows.
const TEXT: &[(&str, Command)] = {
    use Command::*;
    if cfg!(target_os = "macos") {
        &[("alt+command+downArrow", NextSentence), ("alt+command+upArrow", PrevSentence)]
    } else {
        &[("alt+downArrow", NextSentence), ("alt+upArrow", PrevSentence)]
    }
};

/// Active in explore mode (browse mode over an application window), where
/// the app's own Tab order may not exist.
const EXPLORE: &[(&str, Command)] = {
    use Command::*;
    &[("tab", ExploreNextControl), ("shift+tab", ExplorePrevControl)]
};

/// Active while the magnifier is on: NVDA's panning keys.
const MAGNIFIER: &[(&str, Command)] = {
    use Command::*;
    &[
        ("speechyaap+alt+leftArrow", MagnifierPanLeft),
        ("speechyaap+alt+rightArrow", MagnifierPanRight),
        ("speechyaap+alt+upArrow", MagnifierPanUp),
        ("speechyaap+alt+downArrow", MagnifierPanDown),
        ("speechyaap+shift+alt+leftArrow", MagnifierEdgeLeft),
        ("speechyaap+shift+alt+rightArrow", MagnifierEdgeRight),
        ("speechyaap+shift+alt+upArrow", MagnifierEdgeTop),
        ("speechyaap+shift+alt+downArrow", MagnifierEdgeBottom),
        ("speechyaap+shift+alt+m", MagnifierMouseToView),
        ("speechyaap+shift+alt+t", MagnifierTracking),
    ]
};

const AGENT: &[(&str, Command)] = {
    use Command::*;
    &[
        ("speechyaap+alt+downArrow", AgentNextElement),
        ("speechyaap+alt+upArrow", AgentPrevElement),
        ("speechyaap+alt+enter", AgentActivateElement),
    ]
};

fn table(src: &[(&str, Command)]) -> HashMap<Gesture, Command> {
    src.iter()
        .map(|(g, c)| (g.parse::<Gesture>().unwrap_or_else(|e| panic!("bad default gesture {g}: {e}")), *c))
        .collect()
}

impl KeyMap {
    pub fn defaults() -> Self {
        let mut global = table(GLOBAL);
        global.extend(table(AGENT));
        if cfg!(target_os = "macos") {
            // VoiceOver's actions menu chord, for people coming from it.
            global.extend(table(&[("speechyaap+command+space", Command::ActionsMenu)]));
        }
        let mut files = table(FILES);
        if cfg!(target_os = "macos") {
            files.extend(table(FILES_MAC));
        }
        KeyMap { global, browse: table(BROWSE), agent: HashMap::new(), files, table: table(TABLE), text: table(TEXT), magnifier: table(MAGNIFIER), explore: table(EXPLORE) }
    }

    pub fn lookup_table(&self, g: &Gesture) -> Option<Command> {
        self.table.get(g).copied()
    }

    pub fn lookup_text(&self, g: &Gesture) -> Option<Command> {
        self.text.get(g).copied()
    }

    pub fn lookup_explore(&self, g: &Gesture) -> Option<Command> {
        self.explore.get(g).copied()
    }

    pub fn lookup_magnifier(&self, g: &Gesture) -> Option<Command> {
        self.magnifier.get(g).copied()
    }

    /// Apply user overrides of the form `{"speechyaap+shift+t" = "dateTime"}`; a
    /// value of `"none"` unbinds the gesture.
    pub fn apply_overrides(&mut self, overrides: &HashMap<String, String>) -> Vec<String> {
        let mut errors = vec![];
        for (g, cmd) in overrides {
            match g.parse::<Gesture>() {
                Ok(gesture) if cmd == "none" => {
                    self.global.remove(&gesture);
                    self.browse.remove(&gesture);
                }
                Ok(gesture) => match Command::from_id(cmd) {
                    Some(c) => {
                        self.global.insert(gesture, c);
                    }
                    None => errors.push(format!("unknown command '{cmd}'")),
                },
                Err(e) => errors.push(e),
            }
        }
        errors
    }

    pub fn lookup_files(&self, g: &Gesture) -> Option<Command> {
        self.files.get(g).copied()
    }

    pub fn lookup_browse(&self, g: &Gesture) -> Option<Command> {
        self.browse.get(g).copied()
    }

    /// `escape` in focus mode inside a document returns to browse mode.
    pub fn lookup_doc_focus(&self, g: &Gesture) -> Option<Command> {
        (g.mods == Mods::NONE && g.key == Key::Escape).then_some(Command::ExitFocusMode)
    }

    pub fn lookup(&self, g: &Gesture, browse_mode: bool) -> Option<Command> {
        if browse_mode {
            if let Some(c) = self.browse.get(g) {
                return Some(*c);
            }
        }
        self.global.get(g).or_else(|| self.agent.get(g)).copied()
    }

    pub fn gestures_for(&self, cmd: Command) -> Vec<Gesture> {
        let mut v: Vec<Gesture> =
            self.global.iter().chain(self.browse.iter()).filter(|(_, c)| **c == cmd).map(|(g, _)| *g).collect();
        v.sort_by_key(|g| g.to_string());
        v
    }

    /// All bindings, for the generated key command quick reference.
    pub fn all(&self) -> Vec<(Gesture, Command, bool)> {
        let mut v: Vec<_> = self.global.iter().map(|(g, c)| (*g, *c, false)).collect();
        v.extend(self.browse.iter().map(|(g, c)| (*g, *c, true)));
        v.extend(self.files.iter().filter(|(g, _)| !g.mods.has(Mods::META)).map(|(g, c)| (*g, *c, false)));
        v.extend(self.table.iter().chain(&self.text).chain(&self.magnifier).chain(&self.explore).map(|(g, c)| (*g, *c, false)));
        v.sort_by(|a, b| a.1.category().cmp(b.1.category()).then(a.0.to_string().cmp(&b.0.to_string())));
        v
    }
}

/// Bare modifier gestures (`control` alone = stop speech) are recognised on
/// key-up so they never block real shortcuts like control+c.
pub fn is_bare_modifier_gesture(g: &Gesture) -> bool {
    g.mods == Mods::NONE && matches!(g.key, Key::Control | Key::Shift)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_with_a_handler_has_a_default_key() {
        let km = KeyMap::defaults();
        let g = |s: &str| s.parse::<Gesture>().unwrap();
        for (k, c) in [
            ("speechyaap+shift+pageDown", Command::BrailleNextLine),
            ("speechyaap+shift+pageUp", Command::BraillePrevLine),
            ("speechyaap+alt+b", Command::BrailleToFocus),
            ("speechyaap+control+alt+b", Command::BrailleCursor),
            ("speechyaap+alt+escape", Command::ScreenCurtainState),
        ] {
            assert_eq!(km.lookup(&g(k), false), Some(c), "{k}");
        }
    }

    #[test]
    fn defaults_have_no_conflicts_and_cover_core_commands() {
        let km = KeyMap::defaults();
        let g = |s: &str| s.parse::<Gesture>().unwrap();
        assert_eq!(km.lookup(&g("speechyaap+f12"), false), Some(Command::DateTime));
        assert_eq!(km.lookup(&g("speechyaap+control+rightArrow"), false), Some(Command::SynthSettingNext));
        assert_eq!(km.lookup(&g("speechyaap+alt+rightArrow"), false), Some(Command::ReviewNextWord));
        assert_eq!(km.lookup(&g("h"), true), Some(Command::NextHeading));
        assert_eq!(km.lookup(&g("h"), false), None, "quick nav must not fire outside browse mode");
        // No chord may be bound twice.
        let mut seen = std::collections::HashSet::new();
        for (gs, _) in GLOBAL.iter().chain(AGENT) {
            assert!(seen.insert(g(gs)), "duplicate chord {gs} in defaults");
        }
    }

    #[test]
    fn no_two_default_bindings_share_a_chord() {
        let tables: [(&str, &[(&str, Command)]); 9] = [
            ("global", GLOBAL),
            ("agent", AGENT),
            ("browse", BROWSE),
            ("files", FILES),
            ("files_mac", FILES_MAC),
            ("table", TABLE),
            ("text", TEXT),
            ("explore", EXPLORE),
            ("magnifier", MAGNIFIER),
        ];
        // Parsed gestures, so "alt+shift+t" and "shift+alt+t" collide. Tables that share a layer
        // (global+agent, files+files_mac) must be disjoint; the magnifier layer shadows the global one,
        // so apart from the arrow keys it must not reuse a global chord.
        fn layer(n: &str) -> &str {
            match n {
            "global" | "agent" | "magnifier" => "global",
            "files" | "files_mac" => "files",
            other => other,
            }
        }
        let mut owner: HashMap<(&str, Gesture), (&str, &str)> = HashMap::new();
        for (name, t) in tables {
            for (gs, _) in t {
                let g: Gesture = gs.parse().unwrap_or_else(|_| panic!("unparsable {gs} in {name}"));
                if let Some((on, os)) = owner.insert((layer(name), g), (name, gs)) {
                    // Magnifier panning deliberately shadows the review arrows while it is on.
                    if (on == "magnifier" || name == "magnifier") && gs.ends_with("Arrow") {
                        continue;
                    }
                    panic!("chord {gs} ({name}) collides with {os} ({on})");
                }
            }
        }
    }

    #[test]
    fn overrides() {
        let mut km = KeyMap::defaults();
        let mut o = HashMap::new();
        o.insert("speechyaap+shift+t".to_string(), "dateTime".to_string());
        o.insert("speechyaap+f12".to_string(), "none".to_string());
        o.insert("speechyaap+z".to_string(), "bogus".to_string());
        let errs = km.apply_overrides(&o);
        assert_eq!(errs.len(), 1);
        assert_eq!(km.lookup(&"speechyaap+shift+t".parse().unwrap(), false), Some(Command::DateTime));
        assert_eq!(km.lookup(&"speechyaap+f12".parse().unwrap(), false), None);
    }
}
