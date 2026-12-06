//! The interface every OS backend implements.

use crate::events::EventSink;
use crate::model::{Node, Rect};
use crate::router::InputRouter;
use std::sync::Arc;

/// Short sounds that tell the user what Speechyaap is doing without words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Earcon {
    Start,
    Exit,
    BrowseMode,
    FocusMode,
    /// OCR / AI work started.
    Working,
    /// OCR / AI work finished.
    Done,
    Error,
    ToggleOn,
    ToggleOff,
    Notification,
    /// Speech mode "beeps".
    Tick,
    /// Focus landed in a text field (edit, search, password).
    TextField,
    MenuOpen,
    MenuClose,
}

impl Earcon {
    pub const ALL: &'static [Earcon] = &[
        Earcon::Start,
        Earcon::Exit,
        Earcon::BrowseMode,
        Earcon::FocusMode,
        Earcon::Working,
        Earcon::Done,
        Earcon::Error,
        Earcon::ToggleOn,
        Earcon::ToggleOff,
        Earcon::Notification,
        Earcon::Tick,
        Earcon::TextField,
        Earcon::MenuOpen,
        Earcon::MenuClose,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
}

/// Synthetic input the agent and mouse commands can inject.
#[derive(Debug, Clone, PartialEq)]
pub enum SyntheticInput {
    Click { x: f64, y: f64, button: MouseButton },
    MoveMouse { x: f64, y: f64 },
    /// A key chord in gesture syntax, e.g. "control+s", "enter", "w".
    Key(String),
    /// Hold a key for a duration (games: "hold w for 500ms").
    HoldKey { key: String, millis: u64 },
    Type(String),
    /// Press or release a mouse button at the current pointer position
    /// (NVDA's mouse button lock: drag with the button held).
    MouseButton { button: MouseButton, down: bool },
    /// Scroll the wheel at the pointer, in lines (positive = down / right).
    Scroll { dx: i32, dy: i32 },
}

#[derive(Debug, Clone, Default)]
pub struct Battery {
    pub percent: Option<u8>,
    pub charging: bool,
    pub on_ac: bool,
    pub minutes_left: Option<u32>,
}

pub trait Platform: Send + Sync {
    fn name(&self) -> &'static str;

    /// Whether the OS has granted the screen reader the access it needs.
    /// Returns a human explanation when it has not.
    fn check_permissions(&self, prompt: bool) -> Result<(), String>;

    /// Start delivering accessibility events on background threads.
    fn start_events(&self, sink: EventSink) -> Result<(), String>;
    /// Install the global keyboard hook.
    fn start_input(&self, router: Arc<InputRouter>) -> Result<(), String>;
    fn stop(&self) {}

    fn focused(&self) -> Option<Node>;
    fn foreground_window(&self) -> Option<Node>;
    fn foreground_app(&self) -> String;
    fn element_at(&self, _x: f64, _y: f64) -> Option<Node> {
        None
    }
    fn mouse_position(&self) -> Option<(f64, f64)> {
        None
    }

    fn clipboard_text(&self) -> Option<String>;
    fn set_clipboard_text(&self, text: &str) -> bool;
    fn battery(&self) -> Option<Battery>;

    fn inject(&self, input: &SyntheticInput) -> Result<(), String>;

    /// Capture a screen region (or the foreground window when None) as PNG.
    fn screenshot_png(&self, region: Option<Rect>) -> Result<(Vec<u8>, Rect), String>;
    /// On-device OCR. Returns lines with their screen rectangles.
    fn ocr(&self, png: &[u8], origin: Rect) -> Result<Vec<(String, Rect)>, String>;

    fn set_screen_curtain(&self, _on: bool) -> Result<(), String> {
        Err("screen curtain is not supported on this platform".into())
    }
    fn toggle_caps_lock(&self) {}
    fn beep(&self, _hz: u32, _ms: u32) {}
    fn play(&self, _sound: Earcon) {}
    /// The folder shown in the front file manager window, if known.
    fn current_folder(&self) -> Option<std::path::PathBuf> {
        None
    }
    /// Show an accessible native list and return the chosen index.
    /// Parts of the desktop itself: "dock" (Dock items / taskbar buttons),
    /// "menubar" (the front app's menu bar titles), "extras" (status menus:
    /// Wi-Fi, battery, clock, apps' menu bar icons).
    fn shell_items(&self, _part: &str) -> Vec<Node> {
        vec![]
    }
    fn choose_from_list(&self, _title: &str, _items: &[String]) -> Option<usize> {
        None
    }
    fn set_follow_mouse(&self, _on: bool) {}
    /// Ask the user for a line of text in an accessible native dialog.
    fn prompt_text(&self, _title: &str, _message: &str) -> Option<String> {
        None
    }
    /// Another screen reader that is running and competing for the
    /// keyboard: (name, how to turn it off).
    fn other_screen_reader(&self) -> Option<(String, String)> {
        None
    }
    /// Size of the main screen in the coordinates `bounds` use.
    fn screen_size(&self) -> Option<(f64, f64)> {
        None
    }
    /// Full-screen magnification: `level` 1.0 = off; `center` is the screen
    /// point to keep in the middle of the view.
    fn magnify(&self, _level: f64, _center: (f64, f64), _filter: ColorFilter) -> Result<(), String> {
        Err("the magnifier is not supported on this system".into())
    }
    /// Volume and left/right balance of every other application's audio
    /// (audio ducking and sound split). 1.0 everywhere restores them.
    fn other_apps_audio(&self, _volume: f32, _left: f32, _right: f32) -> Result<(), String> {
        Err("controlling other applications' audio is not supported on this system".into())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorFilter {
    #[default]
    Normal,
    Grayscale,
    Inverted,
}

impl ColorFilter {
    pub fn next(self) -> Self {
        match self {
            ColorFilter::Normal => ColorFilter::Grayscale,
            ColorFilter::Grayscale => ColorFilter::Inverted,
            ColorFilter::Inverted => ColorFilter::Normal,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            ColorFilter::Normal => "normal colors",
            ColorFilter::Grayscale => "grayscale",
            ColorFilter::Inverted => "inverted colors",
        }
    }
}
