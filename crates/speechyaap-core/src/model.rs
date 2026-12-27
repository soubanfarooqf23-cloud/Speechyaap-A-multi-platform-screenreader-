//! Platform-neutral accessibility object model.
//!
//! This is the Rust counterpart of NVDA's `NVDAObjects` + `controlTypes`.
//! Every platform backend (AX on macOS, UIA on Windows, AT-SPI on Linux)
//! maps its native objects onto [`Accessible`] and [`NodeInfo`].

use std::fmt;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Role {
    #[default]
    Unknown,
    Application,
    Window,
    Dialog,
    Alert,
    Button,
    ToggleButton,
    MenuButton,
    CheckBox,
    RadioButton,
    Switch,
    Edit,
    PasswordEdit,
    SearchField,
    ComboBox,
    StaticText,
    Label,
    Link,
    Heading,
    Paragraph,
    List,
    ListItem,
    Menu,
    MenuBar,
    MenuItem,
    CheckMenuItem,
    RadioMenuItem,
    Tab,
    TabList,
    TabPanel,
    Table,
    Row,
    Cell,
    ColumnHeader,
    RowHeader,
    Tree,
    TreeItem,
    Slider,
    SpinButton,
    ProgressBar,
    ScrollBar,
    Toolbar,
    StatusBar,
    Group,
    Image,
    Document,
    WebArea,
    Landmark,
    Article,
    BlockQuote,
    Figure,
    Separator,
    Terminal,
    Tooltip,
    Grid,
    Pane,
    Math,
    /// A document nested in a document (iframe).
    Frame,
    /// Video, audio, plug-ins and other embedded applications.
    Embedded,
}

impl Role {
    /// Spoken role name (English; translated via the locale table at runtime).
    pub fn label(self) -> &'static str {
        use Role::*;
        match self {
            Unknown => "",
            Application => "application",
            Window => "window",
            Dialog => "dialog",
            Alert => "alert",
            Button => "button",
            ToggleButton => "toggle button",
            MenuButton => "menu button",
            CheckBox => "check box",
            RadioButton => "radio button",
            Switch => "switch",
            Edit => "edit",
            PasswordEdit => "protected edit",
            SearchField => "search field",
            ComboBox => "combo box",
            StaticText => "",
            Label => "",
            Link => "link",
            Heading => "heading",
            Paragraph => "",
            List => "list",
            ListItem => "",
            Menu => "menu",
            MenuBar => "menu bar",
            MenuItem => "menu item",
            CheckMenuItem => "check menu item",
            RadioMenuItem => "radio menu item",
            Tab => "tab",
            TabList => "tab control",
            TabPanel => "property page",
            Table => "table",
            Row => "row",
            Cell => "cell",
            ColumnHeader => "column header",
            RowHeader => "row header",
            Tree => "tree view",
            TreeItem => "tree view item",
            Slider => "slider",
            SpinButton => "spin button",
            ProgressBar => "progress bar",
            ScrollBar => "scroll bar",
            Toolbar => "tool bar",
            StatusBar => "status bar",
            Group => "grouping",
            Image => "graphic",
            Document => "document",
            WebArea => "document",
            Landmark => "landmark",
            Article => "article",
            BlockQuote => "block quote",
            Figure => "figure",
            Separator => "separator",
            Terminal => "terminal",
            Tooltip => "tool tip",
            Grid => "grid",
            Pane => "pane",
            Math => "math",
            Frame => "frame",
            Embedded => "embedded object",
        }
    }

    /// Short braille abbreviation (as NVDA's `braille.roleLabels`).
    pub fn braille_label(self) -> &'static str {
        use Role::*;
        match self {
            Button | ToggleButton | MenuButton => "btn",
            CheckBox => "chk",
            RadioButton => "rbtn",
            Edit | SearchField => "edt",
            PasswordEdit => "pwd",
            ComboBox => "cbo",
            Link => "lnk",
            Heading => "h",
            List => "lst",
            Menu => "mnu",
            MenuBar => "mnubar",
            MenuItem | CheckMenuItem | RadioMenuItem => "mnuitem",
            Tab => "tab",
            TabList => "tabctl",
            Table => "tbl",
            Tree => "tv",
            TreeItem => "tvitem",
            Slider => "sldr",
            ProgressBar => "prgbar",
            Dialog => "dlg",
            Image => "gra",
            Landmark => "lmk",
            _ => "",
        }
    }

    pub fn is_editable_text(self) -> bool {
        matches!(self, Role::Edit | Role::PasswordEdit | Role::SearchField | Role::Terminal | Role::Document)
    }

    pub fn is_form_field(self) -> bool {
        use Role::*;
        matches!(
            self,
            Button | ToggleButton | MenuButton | CheckBox | RadioButton | Switch | Edit | PasswordEdit
                | SearchField | ComboBox | Slider | SpinButton | List
        )
    }

    pub fn is_container_only(self) -> bool {
        use Role::*;
        matches!(self, Group | Pane | Unknown | Paragraph | Window | Application)
    }
}

/// Bitset of object states, mirroring `controlTypes.State`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct States(pub u64);

macro_rules! states {
    ($($name:ident = $bit:expr, $label:expr, $neg:expr;)*) => {
        impl States {
            $(pub const $name: States = States(1 << $bit);)*
            const TABLE: &'static [(States, &'static str, &'static str)] = &[$((States::$name, $label, $neg)),*];
        }
    };
}

states! {
    FOCUSED = 0, "focused", "";
    FOCUSABLE = 1, "", "";
    SELECTED = 2, "selected", "not selected";
    SELECTABLE = 3, "", "";
    CHECKED = 4, "checked", "not checked";
    CHECKABLE = 5, "", "";
    HALF_CHECKED = 6, "half checked", "";
    PRESSED = 7, "pressed", "not pressed";
    EXPANDED = 8, "expanded", "";
    COLLAPSED = 9, "collapsed", "";
    UNAVAILABLE = 10, "unavailable", "available";
    READ_ONLY = 11, "read only", "";
    REQUIRED = 12, "required", "";
    INVALID = 13, "invalid entry", "";
    PROTECTED = 14, "protected", "";
    VISITED = 15, "visited", "";
    MULTILINE = 16, "multi line", "";
    HAS_POPUP = 17, "submenu", "";
    BUSY = 18, "busy", "";
    EDITABLE = 19, "editable", "";
    INVISIBLE = 20, "", "";
    OFFSCREEN = 21, "", "";
    MODAL = 22, "modal", "";
    SORTED_ASC = 23, "sorted ascending", "";
    SORTED_DESC = 24, "sorted descending", "";
    CURRENT = 25, "current", "";
    HAS_DETAILS = 26, "has details", "";
    ON = 27, "on", "off";
}

impl States {
    pub const fn empty() -> Self {
        States(0)
    }
    pub fn contains(self, other: States) -> bool {
        self.0 & other.0 == other.0 && other.0 != 0
    }
    pub fn insert(&mut self, other: States) {
        self.0 |= other.0;
    }
    pub fn remove(&mut self, other: States) {
        self.0 &= !other.0;
    }
    pub fn set(&mut self, other: States, on: bool) {
        if on {
            self.insert(other)
        } else {
            self.remove(other)
        }
    }
    pub fn iter(self) -> impl Iterator<Item = (States, &'static str, &'static str)> {
        Self::TABLE.iter().copied().filter(move |(s, _, _)| self.contains(*s))
    }
    pub fn label_of(state: States) -> (&'static str, &'static str) {
        Self::TABLE
            .iter()
            .find(|(s, _, _)| *s == state)
            .map(|(_, l, n)| (*l, *n))
            .unwrap_or(("", ""))
    }
}

impl std::ops::BitOr for States {
    type Output = States;
    fn bitor(self, rhs: States) -> States {
        States(self.0 | rhs.0)
    }
}

impl fmt::Debug for States {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = self.iter().map(|(_, l, _)| l).filter(|l| !l.is_empty()).collect();
        write!(f, "States({})", names.join("|"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn center(&self) -> (f64, f64) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
    pub fn contains(&self, px: f64, py: f64) -> bool {
        px >= self.x && py >= self.y && px < self.x + self.w && py < self.y + self.h
    }
}

/// A snapshot of everything we need to speak/braille an object. Fetched in
/// one batch so backends can use bulk IPC (e.g. `AXUIElementCopyMultipleAttributeValues`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NodeInfo {
    pub role: Role,
    /// Platform-provided localized role text, used when `role == Unknown`.
    pub role_text: String,
    /// A platform-identified navigation sidebar or source list.
    pub is_sidebar: bool,
    pub name: String,
    pub value: String,
    pub description: String,
    pub placeholder: String,
    pub states: States,
    /// Heading level, tree level, etc.
    pub level: Option<u32>,
    /// (index, count), 1-based.
    pub position: Option<(u32, u32)>,
    pub shortcut: String,
    pub bounds: Option<Rect>,
    pub url: String,
}

impl NodeInfo {
    pub fn new(role: Role, name: impl Into<String>) -> Self {
        NodeInfo { role, name: name.into(), ..Default::default() }
    }
    pub fn with_value(mut self, v: impl Into<String>) -> Self {
        self.value = v.into();
        self
    }
    pub fn with_states(mut self, s: States) -> Self {
        self.states = s;
        self
    }
    /// The best single line of text describing this node.
    /// Cleans what an app reports before anyone speaks or shows it:
    /// invisible direction marks (WhatsApp wraps every string in them) go,
    /// and touch-screen hints ("Double tap to open chat", from apps built
    /// for phones) are dropped: they are wrong on a computer and long.
    pub fn tidy(&mut self) {
        for s in [&mut self.name, &mut self.value, &mut self.description, &mut self.placeholder, &mut self.role_text] {
            if s.chars().any(is_invisible_mark) {
                *s = s.chars().filter(|c| !is_invisible_mark(*c)).collect::<String>().trim().to_string();
            }
        }
        if is_touch_hint(&self.description) {
            self.description.clear();
        }
        if is_touch_hint(&self.name) && !self.value.is_empty() {
            self.name.clear();
        }
        // Window titles and labels that are full paths ("C:\Users\me\Tools\
        // app.exe") are spoken as the file's name, as Explorer shows it.
        // Text being edited keeps its paths.
        if !matches!(self.role, Role::Edit | Role::PasswordEdit | Role::SearchField | Role::ComboBox | Role::Document | Role::Terminal | Role::WebArea) {
            for s in [&mut self.name, &mut self.description] {
                if let Some(short) = shorten_paths(s) {
                    *s = short;
                }
            }
        }
    }

    pub fn display_text(&self) -> &str {
        if !self.name.is_empty() {
            &self.name
        } else if !self.value.is_empty() {
            &self.value
        } else {
            &self.description
        }
    }
}

/// Replace each absolute Windows path in `s` by its last part, without
/// `.exe`: "Administrator: C:\Windows\system32\cmd.exe" → "Administrator: cmd".
/// None when there is no such path.
pub fn shorten_paths(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let is_start = |i: usize| {
        (i + 2 < b.len() && b[i].is_ascii_alphabetic() && b[i + 1] == b':' && b[i + 2] == b'\\' && (i == 0 || !b[i - 1].is_ascii_alphanumeric()))
            || (i + 2 < b.len() && b[i] == b'\\' && b[i + 1] == b'\\' && b[i + 2].is_ascii_alphanumeric() && (i == 0 || b[i - 1] == b' '))
    };
    if !(0..b.len()).any(is_start) {
        return None;
    }
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < b.len() {
        if !is_start(i) {
            let ch = s[i..].chars().next().unwrap_or(' ');
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        // The path runs to a separator: ", ", " - ", "|", quotes, brackets, end.
        let rest = &s[i..];
        let mut end = rest.len();
        for pat in [", ", " - ", " — ", "|", "\"", "(", ")", "<", ">", "\n", "\t"] {
            if let Some(p) = rest.find(pat) {
                end = end.min(p);
            }
        }
        let path = rest[..end].trim_end();
        let last = path.trim_end_matches('\\').rsplit('\\').next().unwrap_or(path);
        let last = if last.len() > 4 && last[last.len() - 4..].eq_ignore_ascii_case(".exe") { &last[..last.len() - 4] } else { last };
        // "C:\" alone is the drive.
        if last.len() == 2 && last.ends_with(':') {
            out.push_str(&format!("{} drive", &last[..1]));
        } else {
            out.push_str(last);
        }
        i += path.len();
    }
    Some(out)
}

/// Bidirectional and zero-width format characters: never spoken.
pub fn is_invisible_mark(c: char) -> bool {
    matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}')
}

/// A phone screen reader's usage hint ("Double tap to open chat, double
/// tap and hold for more options", "Swipe up or down to adjust").
pub fn is_touch_hint(s: &str) -> bool {
    let l = s.trim().to_lowercase();
    ["double tap", "double-tap", "triple tap", "swipe up or down", "swipe left or right", "tap and hold", "touch and hold", "double tap and hold"]
        .iter()
        .any(|p| l.starts_with(p))
}

/// A developer identifier made speakable: "playPauseButton" → "play pause",
/// "search_field" → "search". Generated ids ("_NS:42", hex) give "".
/// One bullet per char: hides a secret but keeps its length ("N characters hidden").
pub fn mask_secret(s: &str) -> String {
    s.chars().map(|_| '\u{2022}').collect()
}

pub fn humanize_identifier(id: &str) -> String {
    let id = id.rsplit(['.', '/']).next().unwrap_or(id);
    if id.is_empty() || id.starts_with('_') || id.chars().filter(|c| c.is_ascii_digit()).count() * 3 > id.len() {
        return String::new();
    }
    let mut words: Vec<String> = vec![];
    let mut cur = String::new();
    let mut prev_lower = false;
    for c in id.chars() {
        if c == '_' || c == '-' || c == ' ' {
            if !cur.is_empty() { words.push(std::mem::take(&mut cur)); }
            prev_lower = false;
            continue;
        }
        if c.is_uppercase() && prev_lower && !cur.is_empty() {
            words.push(std::mem::take(&mut cur));
        }
        prev_lower = c.is_lowercase() || c.is_ascii_digit();
        cur.extend(c.to_lowercase());
    }
    if !cur.is_empty() { words.push(cur); }
    const NOISE: &[&str] = &["button", "btn", "view", "control", "item", "icon", "field", "ax", "ns", "ui", "cell", "label", "image", "img"];
    let kept: Vec<String> = words.into_iter().filter(|w| !NOISE.contains(&w.as_str())).collect();
    kept.join(" ")
}

/// Editable/readable text exposed by an object.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TextSnapshot {
    pub text: String,
    /// Caret as a char offset.
    pub caret: usize,
    /// Selection as char offsets (start, end); equal when empty.
    pub selection: (usize, usize),
}

pub type Node = Arc<dyn Accessible>;

/// A live accessible object. Implementations must be cheap to clone via `Arc`
/// and must never block for long: platform backends apply IPC timeouts.
pub trait Accessible: Send + Sync + fmt::Debug {
    /// Stable identity for equality (CFHash, UIA runtime id, D-Bus path hash).
    fn key(&self) -> u64;
    fn info(&self) -> NodeInfo;
    /// Just the role: platforms override this with a cheaper fetch.
    fn role(&self) -> Role {
        self.info().role
    }
    fn parent(&self) -> Option<Node>;
    fn children(&self) -> Vec<Node>;
    fn child_count(&self) -> usize {
        self.children().len()
    }
    fn text(&self) -> Option<TextSnapshot> {
        None
    }
    /// Default action (press/click/activate).
    fn activate(&self) -> bool {
        false
    }
    fn set_focus(&self) -> bool {
        false
    }
    /// Platform-specific developer info (NVDA+F1 equivalent).
    fn dev_info(&self) -> String {
        format!("{:#?}", self.info())
    }
    fn app_name(&self) -> String {
        String::new()
    }

    fn next_sibling(&self) -> Option<Node> {
        let parent = self.parent()?;
        let kids = parent.children();
        let me = self.key();
        let idx = kids.iter().position(|k| k.key() == me)?;
        kids.get(idx + 1).cloned()
    }
    fn prev_sibling(&self) -> Option<Node> {
        let parent = self.parent()?;
        let kids = parent.children();
        let me = self.key();
        let idx = kids.iter().position(|k| k.key() == me)?;
        if idx == 0 {
            None
        } else {
            kids.get(idx - 1).cloned()
        }
    }
    fn first_child(&self) -> Option<Node> {
        self.children().into_iter().next()
    }
    /// A read-only copy of this whole subtree fetched in one round trip, if
    /// the platform can do that (UIA cache requests). Browse mode builds
    /// from it so large pages never cost one IPC call per node.
    fn snapshot(&self) -> Option<Node> {
        None
    }
    /// The selected children of a list, table or outline in one call, when
    /// the platform can (so selection changes never scan every item).
    fn selected_items(&self) -> Option<Vec<Node>> {
        None
    }
    /// Scroll the object into view (browse mode follows the reading cursor).
    fn scroll_into_view(&self) -> bool {
        false
    }
    /// Text of this object with U+FFFC marking each embedded child object,
    /// for platforms that expose web text that way (AT-SPI hypertext).
    fn hypertext(&self) -> Option<String> {
        None
    }
    /// Move the system caret to a char offset in this object's text
    /// (sentence navigation, braille routing, review-to-caret).
    fn set_caret(&self, _offset: usize) -> bool {
        false
    }
    /// For a table cell: (row, column), 0-based, and the table, when the
    /// platform knows them directly (UIA GridItem, Excel). `None` makes the
    /// table code fall back to the object tree (rows of cells).
    fn grid_location(&self) -> Option<(usize, usize, Node)> {
        None
    }
    /// For a table: the cell at (row, column), 0-based, from the platform.
    fn grid_cell(&self, _row: usize, _col: usize) -> Option<Node> {
        None
    }
    /// For a table: (rows, columns) from the platform.
    fn grid_size(&self) -> Option<(usize, usize)> {
        None
    }
    /// Everything this object can do, as (action id, spoken label): press,
    /// show menu, increase, and the app's own custom actions (reply,
    /// delete, collapse...). VoiceOver's actions menu lists the same.
    fn actions(&self) -> Vec<(String, String)> {
        vec![]
    }
    /// Perform one of `actions()` by id.
    fn do_action(&self, _id: &str) -> bool {
        false
    }
    /// Make this row, cell or item the selected one in its list.
    fn select(&self) -> bool {
        false
    }
    /// Scroll the list or area holding this object by a page; false when
    /// nothing scrolled.
    fn scroll_page(&self, _down: bool) -> bool {
        false
    }
}

pub fn same(a: &Option<Node>, b: &Option<Node>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.key() == b.key(),
        (None, None) => true,
        _ => false,
    }
}

/// In-memory tree used by tests, the browse-mode builder, and the AI agent
/// (which synthesises nodes for inaccessible UIs from screenshots).
#[derive(Debug)]
pub struct StaticNode {
    pub id: u64,
    pub info: NodeInfo,
    pub text: Option<TextSnapshot>,
    /// AT-SPI style hypertext (U+FFFC per embedded child), for tests.
    pub hyper: std::sync::RwLock<Option<String>>,
    pub children: std::sync::RwLock<Vec<Arc<StaticNode>>>,
    pub parent: std::sync::RwLock<std::sync::Weak<StaticNode>>,
}

impl StaticNode {
    pub fn new(id: u64, info: NodeInfo) -> Arc<Self> {
        Arc::new(StaticNode {
            id,
            info,
            text: None,
            hyper: Default::default(),
            children: Default::default(),
            parent: Default::default(),
        })
    }
    pub fn with_text(id: u64, info: NodeInfo, text: TextSnapshot) -> Arc<Self> {
        Arc::new(StaticNode { id, info, text: Some(text), hyper: Default::default(), children: Default::default(), parent: Default::default() })
    }
    pub fn add(self: &Arc<Self>, child: Arc<StaticNode>) -> Arc<StaticNode> {
        *child.parent.write().unwrap() = Arc::downgrade(self);
        self.children.write().unwrap().push(child.clone());
        child
    }
}

impl Accessible for StaticNode {
    fn key(&self) -> u64 {
        self.id
    }
    fn hypertext(&self) -> Option<String> {
        self.hyper.read().unwrap().clone()
    }
    fn info(&self) -> NodeInfo {
        self.info.clone()
    }
    fn parent(&self) -> Option<Node> {
        self.parent.read().unwrap().upgrade().map(|p| p as Node)
    }
    fn children(&self) -> Vec<Node> {
        self.children.read().unwrap().iter().map(|c| c.clone() as Node).collect()
    }
    fn text(&self) -> Option<TextSnapshot> {
        self.text.clone()
    }
}

#[cfg(test)]
mod humanize_tests {
    use super::humanize_identifier as h;
    #[test]
    fn mask_secret_keeps_length_hides_content() {
        assert_eq!(super::mask_secret("hunter2"), "\u{2022}".repeat(7));
        assert_eq!(super::mask_secret("p\u{e4}ss"), "\u{2022}".repeat(4));
        assert_eq!(super::mask_secret(""), "");
    }
    #[test]
    fn full_paths_in_titles_are_spoken_as_names() {
        assert_eq!(super::shorten_paths("Administrator: C:\\Windows\\system32\\cmd.exe").as_deref(), Some("Administrator: cmd"));
        assert_eq!(super::shorten_paths("C:\\ProgramData\\GitHub\\agent\\hosted-compute-agent").as_deref(), Some("hosted-compute-agent"));
        assert_eq!(super::shorten_paths("C:\\Program Files\\My App\\tool.EXE - Notepad").as_deref(), Some("tool - Notepad"));
        assert_eq!(super::shorten_paths("Local Disk (C:\\)").as_deref(), Some("Local Disk (C drive)"));
        assert_eq!(super::shorten_paths("\\\\server\\share\\notes.txt").as_deref(), Some("notes.txt"));
        assert_eq!(super::shorten_paths("Untitled - Notepad"), None);
        assert_eq!(super::shorten_paths("ratio 3:\\ x"), None);
        let mut i = super::NodeInfo { role: super::Role::Window, name: "D:\\a\\Speechyaap\\target\\release\\speechyaap.exe".into(), ..Default::default() };
        i.tidy();
        assert_eq!(i.name, "speechyaap");
        let mut e = super::NodeInfo { role: super::Role::Edit, name: "Address".into(), value: "C:\\Users\\me".into(), ..Default::default() };
        e.tidy();
        assert_eq!(e.value, "C:\\Users\\me");
    }

    #[test]
    fn tidy_drops_marks_and_touch_hints() {
        let mut i = super::NodeInfo::new(super::Role::Button, "\u{200e}Ann\u{200e}");
        i.value = "\u{200e}See you at 5\u{200f}".into();
        i.description = "\u{200e}Double tap to open chat, \u{200e}Double tap and hold for more options".into();
        i.tidy();
        assert_eq!((i.name.as_str(), i.value.as_str(), i.description.as_str()), ("Ann", "See you at 5", ""));
        let mut j = super::NodeInfo::new(super::Role::Button, "Send");
        j.description = "Sends the message".into();
        j.tidy();
        assert_eq!(j.description, "Sends the message");
    }
    #[test]
    fn identifiers_become_words() {
        assert_eq!(h("playPauseButton"), "play pause");
        assert_eq!(h("search_field"), "search");
        assert_eq!(h("com.app.sendVoiceMessage"), "send voice message");
        assert_eq!(h("_NS:42"), "");
        assert_eq!(h("a1b2c3d4"), "");
    }
}
