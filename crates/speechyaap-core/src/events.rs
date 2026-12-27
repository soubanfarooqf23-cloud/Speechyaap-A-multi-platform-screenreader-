//! Events flowing into the Speechyaap main loop from platform threads.

use crate::commands::Command;
use crate::keys::Gesture;
use crate::browse::BrowseBuffer;
use crate::model::Node;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Politeness {
    Polite,
    Assertive,
}

#[derive(Debug, Clone)]
pub enum AppEvent {
    // Accessibility events (NVDA's eventHandler event_* family).
    Focus(Node),
    Foreground { window: Option<Node>, app: String },
    ValueChanged(Node),
    NameChanged(Node),
    StateChanged(Node),
    CaretMoved(Node),
    TextChanged(Node),
    SelectionChanged(Node),
    MenuOpened(Node),
    MenuClosed,
    /// Live region / notification / AXAnnouncementRequested.
    Announcement(String, Politeness),
    MouseOver(Node),

    // Input.
    Command { cmd: Command, repeat: u32 },
    InputHelp { gesture: Gesture, cmd: Option<Command> },
    TypedChar(char),
    /// A character typed while the browse cursor is on a text field.
    TypeInField(char),
    /// A key that was passed to the app; used for caret-movement echo and
    /// "speak command keys".
    KeyPassed(Gesture),
    /// Any key-down at all: interrupts speech like NVDA.
    KeyActivity,
    /// A key captured by Speechyaap's own menu or list while one is open.
    CapturedKey(Gesture),

    // Speechyaap subsystems.
    /// A browse-mode buffer finished building on a worker thread (build generation).
    BrowseReady(Arc<BrowseBuffer>, u64),
    /// Elements-list choice: move the browse cursor to this item.
    BrowseJump(usize),
    /// Text recognised by OCR: load into the review cursor and read it.
    ReviewText(String),
    Speak(String),
    /// Text to search for, typed in the Find dialog.
    FindText(String),
    /// "word = how to say it", typed in the pronunciation dialog.
    Pronunciation(String),
    /// Every entry of a long list, with the page it was found on.
    ListRead(Node, Vec<(String, usize)>),
    /// The list entry the user chose is on screen now.
    ListChosen(Node),
    /// An add-on key was pressed (index into the loaded add-on commands).
    Addon(usize),
    /// A key from a braille display (BrlAPI key code).
    BrailleKey(u64),
    /// Shortly after an activation: if nothing visibly changed, activate the
    /// row or item around the object instead. Carries the object and the
    /// (window title, focus key) from before, and the check number (0 first,
    /// 1 the late re-check of a toggle).
    ActivateCheck(Node, String, u64, u8),
    AgentResult(String),
    Quit,
}

/// Abstract sink so platform threads do not depend on the channel type.
pub type EventSink = std::sync::mpsc::Sender<AppEvent>;
