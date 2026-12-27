//! AXUIElement-backed implementation of [`Accessible`].

use speechyaap_core::LockExt;
use super::ffi::*;
use speechyaap_core::model::{Accessible, Node, NodeInfo, Rect, Role, States, TextSnapshot};
use std::sync::{Arc, OnceLock};

/// Attributes fetched in a single IPC round trip for `info()`.
const INFO_ATTRS: &[&str] = &[
    "AXRole",
    "AXSubrole",
    "AXRoleDescription",
    "AXTitle",
    "AXDescription",
    "AXValue",
    "AXHelp",
    "AXEnabled",
    "AXFocused",
    "AXSelected",
    "AXExpanded",
    "AXRequired",
    "AXPlaceholderValue",
    "AXTitleUIElement",
    "AXPosition",
    "AXSize",
    "AXVisited",
    "AXURL",
    "AXARIAPosInSet",
    "AXARIASetSize",
    "AXValueDescription",
    "AXInvalid",
    "AXDisclosureLevel",
    "AXElementBusy",
    "AXDisclosing",
    "AXMenuItemCmdChar",
    "AXMenuItemCmdModifiers",
    "AXEditableAncestor",
    "AXIdentifier",
];

const I_ROLE: usize = 0;
const I_SUBROLE: usize = 1;
const I_ROLEDESC: usize = 2;
const I_TITLE: usize = 3;
const I_DESC: usize = 4;
const I_VALUE: usize = 5;
const I_HELP: usize = 6;
const I_ENABLED: usize = 7;
const I_FOCUSED: usize = 8;
const I_SELECTED: usize = 9;
const I_EXPANDED: usize = 10;
const I_REQUIRED: usize = 11;
const I_PLACEHOLDER: usize = 12;
const I_TITLE_EL: usize = 13;
const I_POS: usize = 14;
const I_SIZE: usize = 15;
const I_VISITED: usize = 16;
const I_URL: usize = 17;
const I_POSINSET: usize = 18;
const I_SETSIZE: usize = 19;
const I_VALUEDESC: usize = 20;
const I_INVALID: usize = 21;
const I_LEVEL: usize = 22;
const I_BUSY: usize = 23;
const I_DISCLOSING: usize = 24;
const I_CMDCHAR: usize = 25;
const I_CMDMODS: usize = 26;
const I_EDITABLE_ANCESTOR: usize = 27;
const I_IDENTIFIER: usize = 28;

fn info_attrs() -> &'static CF {
    static A: OnceLock<CF> = OnceLock::new();
    A.get_or_init(|| {
        let strs: Vec<CF> = INFO_ATTRS.iter().map(|s| cfstr(s)).collect();
        let refs: Vec<&CF> = strs.iter().collect();
        cfarray(&refs)
    })
}

/// Interned attribute-name CFStrings.
pub fn attr(name: &'static str) -> CFStringRef {
    use std::collections::HashMap;
    use std::sync::Mutex;
    static CACHE: OnceLock<Mutex<HashMap<&'static str, CF>>> = OnceLock::new();
    let mut m = CACHE.get_or_init(Default::default).lock_ok();
    m.entry(name).or_insert_with(|| cfstr(name)).0
}

#[derive(Clone)]
pub struct MacNode {
    pub el: CF,
}

impl std::fmt::Debug for MacNode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "MacNode({:?})", self.el)
    }
}

impl MacNode {
    pub fn new(el: CF) -> Arc<MacNode> {
        Arc::new(MacNode { el })
    }
    pub fn node(el: CF) -> Node {
        MacNode::new(el)
    }

    /// Text inside a control (a label or image description in its first
    /// few descendants), for controls with no name of their own.
    fn inner_text(&self, depth: u32) -> String {
        if depth == 0 {
            return String::new();
        }
        let kids = self.get("AXChildren").map(|v| v.array().into_iter().filter(|c| c.is_element()).take(4).collect::<Vec<_>>()).unwrap_or_default();
        for el in kids {
            let k = MacNode { el };
            for a in ["AXValue", "AXTitle", "AXDescription"] {
                let t = k.get_string(a);
                if !t.trim().is_empty() {
                    return t.trim().to_string();
                }
            }
            let t = k.inner_text(depth - 1);
            if !t.is_empty() {
                return t;
            }
        }
        String::new()
    }

    pub fn get(&self, name: &'static str) -> Option<CF> {
        let mut out: CFTypeRef = std::ptr::null();
        let err = unsafe { AXUIElementCopyAttributeValue(self.el.0, attr(name), &mut out) };
        if err == kAXErrorSuccess {
            unsafe { CF::owned(out) }
        } else {
            if std::env::var_os("SPEECHYAAP_AX_DEBUG").or_else(|| std::env::var_os("LUMEN_AX_DEBUG")).is_some() {
                eprintln!("AX {name}: error {err}");
            }
            None
        }
    }

    pub fn get_string(&self, name: &'static str) -> String {
        self.get(name).map(|v| v.to_text()).unwrap_or_default()
    }

    pub fn get_element(&self, name: &'static str) -> Option<MacNode> {
        self.get(name).filter(|v| v.is_element()).map(|el| MacNode { el })
    }

    pub fn set_bool(&self, name: &'static str, v: bool) -> bool {
        unsafe {
            let b = if v { kCFBooleanTrue } else { kCFBooleanFalse };
            AXUIElementSetAttributeValue(self.el.0, attr(name), b) == kAXErrorSuccess
        }
    }

    pub fn perform(&self, action: &'static str) -> bool {
        unsafe { AXUIElementPerformAction(self.el.0, attr(action)) == kAXErrorSuccess }
    }

    pub fn pid(&self) -> i32 {
        let mut pid = 0;
        unsafe { AXUIElementGetPid(self.el.0, &mut pid) };
        pid
    }

    pub fn role_str(&self) -> String {
        self.get_string("AXRole")
    }

    fn bulk(&self) -> Vec<Option<CF>> {
        let mut out: CFArrayRef = std::ptr::null();
        let err = unsafe { AXUIElementCopyMultipleAttributeValues(self.el.0, info_attrs().0, 0, &mut out) };
        let mut vals: Vec<Option<CF>> = vec![];
        if err == kAXErrorSuccess {
            if let Some(arr) = unsafe { CF::owned(out) } {
                vals = arr.array().into_iter().map(|v| (!v.is_ax_error()).then_some(v)).collect();
            }
        }
        vals.resize_with(INFO_ATTRS.len(), || None);
        vals
    }
}

/// A spoken label for an AX action; None for ones that are not useful to
/// offer (scrolling into view, raising).
fn action_label(id: &str) -> Option<String> {
    // Custom actions arrive as "Name:Reply\nTarget:0x0\nSelector:(null)".
    if let Some(rest) = id.strip_prefix("Name:") {
        return Some(rest.lines().next().unwrap_or(rest).trim().to_string()).filter(|s| !s.is_empty());
    }
    Some(
        match id {
            "AXPress" => "press",
            "AXShowMenu" => "show menu",
            "AXIncrement" => "increase",
            "AXDecrement" => "decrease",
            "AXConfirm" => "confirm",
            "AXPick" => "pick",
            "AXOpen" => "open",
            "AXShowDefaultUI" => "show default view",
            "AXShowAlternateUI" => "show more options",
            "AXDelete" => "delete",
            "AXZoomWindow" => "zoom window",
            "AXScrollDownByPage" => "scroll down",
            "AXScrollUpByPage" => "scroll up",
            // AXCancel sits on every SwiftUI element and does nothing useful.
            "AXRaise" | "AXCancel" | "AXScrollToVisible" | "AXScrollLeftByPage" | "AXScrollRightByPage" | "AXShowWritingTools" => return None,
            other => return Some(other.trim_start_matches("AX").to_string()),
        }
        .to_string(),
    )
}

/// aria-pressed buttons: AXCheckBox whose role description is "toggle button".
fn is_toggle_button(role: &str, role_desc: &str) -> bool {
    role == "AXCheckBox" && role_desc.trim().eq_ignore_ascii_case("toggle button")
}

pub fn map_role(role: &str, subrole: &str) -> Role {
    match (role, subrole) {
        ("AXButton", "AXToggle") => Role::ToggleButton,
        ("AXButton", _) => Role::Button,
        ("AXMenuButton", _) => Role::MenuButton,
        ("AXPopUpButton", _) => Role::ComboBox,
        ("AXCheckBox", "AXSwitch") => Role::Switch,
        ("AXCheckBox", "AXToggle") => Role::ToggleButton,
        ("AXCheckBox", _) => Role::CheckBox,
        ("AXRadioButton", "AXTabButton") => Role::Tab,
        ("AXRadioButton", _) => Role::RadioButton,
        ("AXTextField", "AXSecureTextField") => Role::PasswordEdit,
        ("AXTextField", "AXSearchField") => Role::SearchField,
        ("AXTextField", _) | ("AXTextArea", _) => Role::Edit,
        ("AXComboBox", _) => Role::ComboBox,
        ("AXStaticText", _) => Role::StaticText,
        ("AXLink", _) => Role::Link,
        ("AXHeading", _) => Role::Heading,
        ("AXList", _) => Role::List,
        ("AXCollection", _) => Role::Grid,
        ("AXOutline", _) | ("AXBrowser", _) => Role::Tree,
        ("AXRow", "AXOutlineRow") => Role::TreeItem,
        ("AXRow", _) => Role::Row,
        ("AXCell", _) => Role::Cell,
        ("AXTable", _) => Role::Table,
        ("AXGrid", _) => Role::Grid,
        ("AXMenu", _) => Role::Menu,
        ("AXMenuBar", _) => Role::MenuBar,
        ("AXMenuBarItem", _) | ("AXMenuItem", _) => Role::MenuItem,
        ("AXSlider", _) => Role::Slider,
        ("AXIncrementor", _) | ("AXStepper", _) => Role::SpinButton,
        ("AXProgressIndicator", _) | ("AXBusyIndicator", _) | ("AXLevelIndicator", _) => Role::ProgressBar,
        ("AXScrollBar", _) => Role::ScrollBar,
        ("AXToolbar", _) => Role::Toolbar,
        ("AXImage", _) => Role::Image,
        ("AXWebArea", _) => Role::WebArea,
        ("AXWindow", "AXDialog") | ("AXWindow", "AXSystemDialog") | ("AXSheet", _) | ("AXPopover", _) => Role::Dialog,
        ("AXWindow", _) | ("AXDrawer", _) => Role::Window,
        ("AXApplication", _) => Role::Application,
        ("AXTabGroup", _) => Role::TabList,
        ("AXGroup", "AXTabPanel") => Role::TabPanel,
        ("AXGroup", "AXApplicationAlert") | ("AXGroup", "AXApplicationAlertDialog") => Role::Alert,
        ("AXGroup", "AXDocumentArticle") => Role::Article,
        // ARIA role="application" (WebKit and Chromium name it differently):
        // a web app that handles its own keys, like VS Code's workbench.
        ("AXGroup", "AXLandmarkApplication" | "AXWebApplication") => Role::Embedded,
        ("AXGroup", s) if s.starts_with("AXLandmark") => Role::Landmark,
        ("AXGroup", "AXApplicationGroup") | ("AXGroup", _) => Role::Group,
        ("AXSplitGroup", _) | ("AXScrollArea", _) | ("AXLayoutArea", _) => Role::Pane,
        ("AXSplitter", _) => Role::Separator,
        ("AXDisclosureTriangle", _) => Role::ToggleButton,
        ("AXHelpTag", _) => Role::Tooltip,
        ("AXColorWell", _) | ("AXDateTimeArea", _) => Role::Button,
        ("AXMathFraction", _) | ("AXMathRoot", _) => Role::Math,
        _ => Role::Unknown,
    }
}

fn landmark_name(subrole: &str) -> &'static str {
    match subrole {
        "AXLandmarkNavigation" => "navigation",
        "AXLandmarkMain" => "main",
        "AXLandmarkBanner" => "banner",
        "AXLandmarkContentInfo" => "content info",
        "AXLandmarkComplementary" => "complementary",
        "AXLandmarkSearch" => "search",
        "AXLandmarkRegion" => "region",
        "AXLandmarkForm" => "form",
        _ => "landmark",
    }
}

fn cmd_shortcut(ch: &str, mods: Option<i64>) -> String {
    if ch.is_empty() {
        return String::new();
    }
    // AXMenuItemCmdModifiers: bit0 shift, bit1 option, bit2 control, bit3 = NO command.
    let m = mods.unwrap_or(0);
    let mut s = String::new();
    if m & 4 != 0 {
        s.push_str("control ");
    }
    if m & 2 != 0 {
        s.push_str("option ");
    }
    if m & 1 != 0 {
        s.push_str("shift ");
    }
    if m & 8 == 0 {
        s.push_str("command ");
    }
    s.push_str(&ch.to_lowercase());
    s
}

/// UTF-16 offset → char offset (AX ranges are UTF-16 based).
pub fn utf16_to_char(text: &str, u16off: usize) -> usize {
    let mut units = 0;
    for (i, c) in text.chars().enumerate() {
        if units >= u16off {
            return i;
        }
        units += c.len_utf16();
    }
    text.chars().count()
}

pub fn char_to_utf16(text: &str, off: usize) -> usize {
    text.chars().take(off).map(char::len_utf16).sum()
}

impl Accessible for MacNode {
    fn key(&self) -> u64 {
        unsafe { CFHash(self.el.0) as u64 }
    }

    fn role(&self) -> Role {
        let role_s = self.get_string("AXRole");
        let role = map_role(&role_s, &self.get_string("AXSubrole"));
        if role_s == "AXTextArea" && (self.get_string("AXDescription") == "shell" || is_terminal_pid(self.pid())) {
            return Role::Terminal;
        }
        role
    }

    // The body reads the attributes (with early returns); tidy runs on every result.
    #[allow(clippy::redundant_closure_call)]
    fn info(&self) -> NodeInfo {
        let mut info = (|| -> NodeInfo {
        let v = self.bulk();
        let s = |i: usize| v[i].as_ref().map(|c| c.to_text()).unwrap_or_default();
        let b = |i: usize| v[i].as_ref().and_then(|c| c.as_bool());
        let role_s = s(I_ROLE);
        let sub = s(I_SUBROLE);
        let mut role = map_role(&role_s, &sub);
        // Chrome exposes aria-pressed buttons as AXCheckBox with no toggle subrole.
        if is_toggle_button(&role_s, &s(I_ROLEDESC)) {
            role = Role::ToggleButton;
        }
        // Terminal.app names its text view "shell"; other terminal apps
        // (iTerm2, Warp, Ghostty...) are recognised by their process.
        if role_s == "AXTextArea" && (s(I_DESC) == "shell" || is_terminal_pid(self.pid())) {
            role = Role::Terminal;
        }
        let mut info = NodeInfo { role, role_text: s(I_ROLEDESC), ..Default::default() };
        info.is_sidebar = sub == "AXSourceList" || s(I_IDENTIFIER).to_ascii_lowercase().contains("sidebar");
        if role == Role::Group {
            // WebKit marks some HTML semantics only in the role description.
            match info.role_text.to_lowercase().as_str() {
                "blockquote" | "block quote" | "quote" => info.role = Role::BlockQuote,
                "article" => info.role = Role::Article,
                "figure" => info.role = Role::Figure,
                // Catalyst / SwiftUI apps (WhatsApp, Messages, Settings)
                // expose collection and table views as groups that only
                // say what they are in the role description.
                "table" | "list" | "collection" | "outline" | "grid" => info.role = Role::List,
                "nav bar" | "navigation bar" | "toolbar" | "tool bar" | "tab bar" => info.role = Role::Toolbar,
                _ => {}
            }
        }

        let title = s(I_TITLE);
        let desc = s(I_DESC);
        let value_cf = v[I_VALUE].as_ref();
        let value_text = value_cf.map(|c| c.to_text()).unwrap_or_default();

        // Name: title → label element → description.
        info.name = if !title.is_empty() {
            title
        } else if let Some(label) = v[I_TITLE_EL].as_ref().filter(|c| c.is_element()) {
            let l = MacNode { el: label.clone() };
            let t = l.get_string("AXValue");
            if t.is_empty() {
                l.get_string("AXTitle")
            } else {
                t
            }
        } else {
            String::new()
        };
        if info.name.is_empty() && !desc.is_empty() {
            info.name = desc.clone();
        } else if !desc.is_empty() && desc != info.name {
            info.description = desc;
        }
        let help = s(I_HELP);
        // Icon-only controls: the tooltip, then the text inside, then the
        // developer's identifier ("playPauseButton" → "play pause"), so no
        // control is just "button".
        let nameless_control = info.name.is_empty()
            && matches!(role, Role::Button | Role::MenuButton | Role::ToggleButton | Role::CheckBox | Role::RadioButton | Role::Link | Role::Tab | Role::MenuItem | Role::Switch | Role::Image);
        // The window's own buttons say what they are only in their subrole.
        let window_button = match sub.as_str() {
            "AXCloseButton" => "close window",
            "AXMinimizeButton" => "minimize",
            "AXFullScreenButton" => "full screen",
            "AXZoomButton" => "zoom",
            _ => "",
        };
        if nameless_control && !window_button.is_empty() {
            info.name = window_button.to_string();
        } else if nameless_control && !help.is_empty() {
            info.name = help.clone();
        } else if !help.is_empty() && help != info.name && info.description.is_empty() {
            info.description = help;
        }
        if nameless_control && info.name.is_empty() {
            info.name = self.inner_text(2);
        }
        if nameless_control && info.name.is_empty() {
            info.name = speechyaap_core::model::humanize_identifier(&s(I_IDENTIFIER));
        }

        match role {
            Role::StaticText => {
                if info.name.is_empty() {
                    info.name = value_text;
                }
            }
            Role::CheckBox | Role::RadioButton | Role::Switch | Role::ToggleButton => {
                info.states.insert(States::CHECKABLE);
                match value_cf.and_then(|c| c.as_i64()) {
                    Some(1) => info.states.insert(if role == Role::ToggleButton { States::PRESSED } else { States::CHECKED }),
                    Some(2) => info.states.insert(States::HALF_CHECKED),
                    _ => {}
                }
                if role_s == "AXDisclosureTriangle" {
                    info.states.remove(States::CHECKABLE);
                    info.states.remove(States::PRESSED);
                    info.states.insert(if value_cf.and_then(|c| c.as_i64()) == Some(1) { States::EXPANDED } else { States::COLLAPSED });
                }
            }
            Role::Heading => {
                // Safari: AXValue is the level as a number. Chrome may give it
                // as text or only as a disclosure level.
                info.level = value_cf
                    .and_then(|c| c.as_i64())
                    .or_else(|| value_text.trim().parse::<i64>().ok())
                    .or_else(|| v[I_LEVEL].as_ref().and_then(|c| c.as_i64()).map(|l| l + 1))
                    .filter(|l| (1..=9).contains(l))
                    .map(|l| l as u32);
            }
            Role::Slider | Role::ProgressBar | Role::SpinButton => {
                let vd = s(I_VALUEDESC);
                info.value = if vd.is_empty() { value_text } else { vd };
            }
            Role::Landmark => {
                // Unnamed forms are not landmarks (ARIA), as NVDA treats them.
                if sub == "AXLandmarkForm" && info.name.is_empty() {
                    info.role = Role::Group;
                }
                info.role_text = landmark_name(&sub).into();
            }
            Role::Edit | Role::Terminal if role_s == "AXTextArea" => {
                info.states.insert(States::MULTILINE);
                info.value = value_text;
            }
            Role::Unknown | Role::Group | Role::Window | Role::Row | Role::Cell => {}
            // Tabs report 1 / 0 for selected: say that instead of a number.
            Role::Tab if matches!(value_text.as_str(), "0" | "1") => {
                info.states.set(States::SELECTED, value_text == "1");
            }
            _ => info.value = value_text,
        }
        if role == Role::Edit || role == Role::SearchField {
            if info.value.is_empty() {
                info.value = v[I_VALUE].as_ref().map(|c| c.to_text()).unwrap_or_default();
            }
            info.placeholder = s(I_PLACEHOLDER);
        }
        if role == Role::PasswordEdit {
            // Never hand out the plaintext; the length is all speech needs.
            info.value = speechyaap_core::model::mask_secret(&v[I_VALUE].as_ref().map(|c| c.to_text()).unwrap_or_default());
            info.states.insert(States::PROTECTED);
        }

        if v[I_EDITABLE_ANCESTOR].as_ref().is_some_and(|ancestor| ancestor.is_element()) {
            info.states.insert(States::EDITABLE);
        } else if matches!(role, Role::Edit | Role::SearchField) {
            let mut writable = 0;
            let result = unsafe { AXUIElementIsAttributeSettable(self.el.0, attr("AXValue"), &mut writable) };
            info.states.set(States::READ_ONLY, result == kAXErrorSuccess && writable == 0);
        }
        if b(I_ENABLED) == Some(false) {
            info.states.insert(States::UNAVAILABLE);
        }
        if b(I_FOCUSED) == Some(true) {
            info.states.insert(States::FOCUSED);
        }
        if b(I_SELECTED) == Some(true) {
            info.states.insert(States::SELECTED);
        }
        match b(I_EXPANDED).or_else(|| if role == Role::TreeItem { b(I_DISCLOSING) } else { None }) {
            Some(true) => info.states.insert(States::EXPANDED),
            Some(false) if matches!(role, Role::TreeItem | Role::ComboBox | Role::MenuButton) => info.states.insert(States::COLLAPSED),
            _ => {}
        }
        if b(I_REQUIRED) == Some(true) {
            info.states.insert(States::REQUIRED);
        }
        if b(I_VISITED) == Some(true) {
            info.states.insert(States::VISITED);
        }
        if b(I_BUSY) == Some(true) {
            info.states.insert(States::BUSY);
        }
        // WebKit/Chromium report "false" (or nothing) for valid fields and
        // "true"/"spelling"/"grammar" for invalid ones; anything else is noise.
        let invalid = s(I_INVALID);
        if b(I_INVALID) == Some(true) || matches!(invalid.as_str(), "true" | "spelling" | "grammar") {
            info.states.insert(States::INVALID);
        }
        if let (Some(p), Some(n)) = (v[I_POSINSET].as_ref().and_then(|c| c.as_i64()), v[I_SETSIZE].as_ref().and_then(|c| c.as_i64())) {
            if p > 0 && n > 0 {
                info.position = Some((p as u32, n as u32));
            }
        }
        if role == Role::TreeItem {
            info.level = v[I_LEVEL].as_ref().and_then(|c| c.as_i64()).map(|l| l as u32 + 1);
        }
        if let (Some(p), Some(sz)) = (v[I_POS].as_ref().and_then(|c| c.point()), v[I_SIZE].as_ref().and_then(|c| c.size())) {
            info.bounds = Some(Rect { x: p.x, y: p.y, w: sz.width, h: sz.height });
        }
        info.url = s(I_URL);
        // Rows, outline items and cells (Settings sidebar, Mail, Finder
        // lists) carry their text in children: name them from it.
        if info.name.is_empty() && matches!(info.role, Role::TreeItem | Role::Row | Role::Cell | Role::ListItem) {
            info.name = child_text(self, 3);
        }
        if role == Role::MenuItem {
            info.shortcut = cmd_shortcut(&s(I_CMDCHAR), v[I_CMDMODS].as_ref().and_then(|c| c.as_i64()));
        }
        info
        })();
        info.tidy();
        info
    }

    fn parent(&self) -> Option<Node> {
        self.get_element("AXParent").map(|n| Arc::new(n) as Node)
    }

    fn children(&self) -> Vec<Node> {
        let elements = |v: CF| v.array().into_iter().filter(|c| c.is_element()).map(|el| Arc::new(MacNode { el }) as Node).collect::<Vec<_>>();
        // Tables and outlines (Finder lists) list every cell twice: under its
        // row and again under AXColumn objects. AXRows returns just the rows
        // in one call, instead of asking every child for its role.
        if matches!(self.role_str().as_str(), "AXTable" | "AXGrid" | "AXOutline") {
            if let Some(rows) = self.get("AXRows").map(elements) {
                return rows;
            }
        }
        self.get("AXChildren").map(elements).unwrap_or_default()
    }

    fn child_count(&self) -> usize {
        for key in ["AXRows", "AXChildren"] {
            let mut count = 0;
            if unsafe { AXUIElementGetAttributeValueCount(self.el.0, attr(key), &mut count) } == kAXErrorSuccess {
                return count.max(0) as usize;
            }
        }
        0
    }

    fn selected_items(&self) -> Option<Vec<Node>> {
        let mut supported = false;
        for key in ["AXSelectedRows", "AXSelectedChildren", "AXSelectedCells"] {
            if let Some(selection) = self.get(key).filter(|v| v.is_array()) {
                supported = true;
                let items: Vec<_> = selection.array().into_iter().filter(|c| c.is_element()).map(MacNode::node).collect();
                if !items.is_empty() {
                    return Some(items);
                }
            }
        }
        supported.then(Vec::new)
    }

    fn text(&self) -> Option<TextSnapshot> {
        let v = self.get("AXValue")?;
        let text = v.as_string()?;
        let secret = self.role_str() == "AXTextField" && self.get_string("AXSubrole") == "AXSecureTextField";
        let sel = self.get("AXSelectedTextRange").and_then(|r| r.range());
        let (a, b) = match sel {
            Some(r) => {
                let a = utf16_to_char(&text, r.location.max(0) as usize);
                let b = utf16_to_char(&text, (r.location + r.length).max(0) as usize);
                (a, b)
            }
            None => (0, 0),
        };
        // Offsets were computed on the real text; masking preserves char count.
        let text = if secret { speechyaap_core::model::mask_secret(&text) } else { text };
        Some(TextSnapshot { text, caret: b, selection: (a, b) })
    }

    fn activate(&self) -> bool {
        if ["AXPress", "AXConfirm", "AXPick", "AXOpen"].iter().any(|a| self.perform(a)) {
            return true;
        }
        // Rows, cells and list items (Calendar, Mail, App Store): select them.
        if self.set_bool("AXSelected", true) {
            return true;
        }
        self.perform("AXShowMenu")
    }

    fn actions(&self) -> Vec<(String, String)> {
        let names: Vec<String> = unsafe {
            let mut out: CFArrayRef = std::ptr::null();
            AXUIElementCopyActionNames(self.el.0, &mut out);
            CF::owned(out).map(|a| a.array().iter().map(|s| s.to_text()).collect()).unwrap_or_default()
        };
        names
            .into_iter()
            .filter_map(|id| {
                let label = action_label(&id)?;
                Some((id, label))
            })
            .collect()
    }

    fn do_action(&self, id: &str) -> bool {
        let s = crate::macos::ffi::cfstr(id);
        unsafe { AXUIElementPerformAction(self.el.0, s.0 as CFStringRef) == kAXErrorSuccess }
    }

    fn select(&self) -> bool {
        self.set_bool("AXSelected", true)
    }

    fn scroll_page(&self, down: bool) -> bool {
        let action = if down { "AXScrollDownByPage" } else { "AXScrollUpByPage" };
        // The object itself, or the scroll area around it.
        let mut cur: Option<MacNode> = Some(MacNode { el: self.el.clone() });
        for _ in 0..8 {
            let Some(n) = cur else { return false };
            if n.perform(action) {
                return true;
            }
            cur = n.get_element("AXParent");
        }
        false
    }

    fn scroll_into_view(&self) -> bool {
        self.perform("AXScrollToVisible")
    }

    fn set_caret(&self, offset: usize) -> bool {
        let text = self.get_string("AXValue");
        let r = CFRange { location: char_to_utf16(&text, offset) as CFIndex, length: 0 };
        unsafe {
            let v = AXValueCreate(kAXValueCFRangeType, &r as *const CFRange as *const std::ffi::c_void);
            let Some(v) = CF::owned(v as CFTypeRef) else { return false };
            AXUIElementSetAttributeValue(self.el.0, attr("AXSelectedTextRange"), v.0) == kAXErrorSuccess
        }
    }

    fn grid_location(&self) -> Option<(usize, usize, Node)> {
        // AXCell in AXTable / spreadsheet grids: AXRowIndexRange / AXColumnIndexRange.
        if self.role_str() != "AXCell" {
            return None;
        }
        let row = self.get("AXRowIndexRange").and_then(|v| v.range())?;
        let col = self.get("AXColumnIndexRange").and_then(|v| v.range())?;
        let mut table = self.get_element("AXParent")?;
        for _ in 0..3 {
            if matches!(table.role_str().as_str(), "AXTable" | "AXGrid") {
                return Some((row.location.max(0) as usize, col.location.max(0) as usize, Arc::new(table) as Node));
            }
            table = table.get_element("AXParent")?;
        }
        None
    }

    fn set_focus(&self) -> bool {
        if self.set_bool("AXFocused", true) {
            return true;
        }
        self.get("AXFocused").and_then(|v| v.as_bool()) == Some(true)
            || (self.role_str() == "AXWindow" && self.perform("AXRaise"))
    }

    fn app_name(&self) -> String {
        let app = unsafe { CF::owned(AXUIElementCreateApplication(self.pid())) };
        app.map(|el| MacNode { el }.get_string("AXTitle")).unwrap_or_default()
    }

    fn dev_info(&self) -> String {
        let actions = unsafe {
            let mut out: CFArrayRef = std::ptr::null();
            AXUIElementCopyActionNames(self.el.0, &mut out);
            CF::owned(out).map(|a| a.array().iter().map(|s| s.to_text()).collect::<Vec<_>>().join(", ")).unwrap_or_default()
        };
        format!(
            "AXRole: {}\nAXSubrole: {}\nAXRoleDescription: {}\npid: {}\nactions: {}\n{:#?}",
            self.role_str(),
            self.get_string("AXSubrole"),
            self.get_string("AXRoleDescription"),
            self.pid(),
            actions,
            self.info()
        )
    }
}

/// Visible text inside an element, a few levels down.
fn child_text(n: &MacNode, depth: u32) -> String {
    let mut parts: Vec<String> = vec![];
    let Some(kids) = n.get("AXChildren") else { return String::new() };
    for el in kids.array().into_iter().filter(|c| c.is_element()).take(12) {
        let c = MacNode { el };
        let role = c.role_str();
        let t = match role.as_str() {
            "AXStaticText" => c.get_string("AXValue"),
            "AXImage" => String::new(),
            _ => {
                let title = c.get_string("AXTitle");
                if title.is_empty() && depth > 1 {
                    child_text(&c, depth - 1)
                } else {
                    title
                }
            }
        };
        let t = t.trim().to_string();
        if !t.is_empty() && !parts.contains(&t) {
            parts.push(t);
        }
    }
    parts.join(", ")
}

/// Whether a process is a terminal emulator (cached per process).
fn is_terminal_pid(pid: i32) -> bool {
    use std::collections::HashMap;
    use std::sync::Mutex;
    static CACHE: OnceLock<Mutex<HashMap<i32, bool>>> = OnceLock::new();
    let mut m = CACHE.get_or_init(Default::default).lock_ok();
    if let Some(v) = m.get(&pid) {
        return *v;
    }
    let name = application(pid).get_string("AXTitle").to_lowercase();
    let v = matches!(name.as_str(), "terminal" | "iterm2" | "iterm" | "warp" | "alacritty" | "kitty" | "wezterm" | "wezterm-gui" | "hyper" | "ghostty" | "tabby");
    if m.len() > 256 {
        m.clear();
    }
    m.insert(pid, v);
    v
}

pub fn system_wide() -> MacNode {
    MacNode { el: CF(unsafe { AXUIElementCreateSystemWide() }) }
}

pub fn application(pid: i32) -> MacNode {
    MacNode { el: CF(unsafe { AXUIElementCreateApplication(pid) }) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roles() {
        assert_eq!(map_role("AXTextField", "AXSecureTextField"), Role::PasswordEdit);
        assert_eq!(map_role("AXRadioButton", "AXTabButton"), Role::Tab);
        assert_eq!(map_role("AXGroup", "AXLandmarkMain"), Role::Landmark);
    assert_eq!(map_role("AXGroup", "AXWebApplication"), Role::Embedded);
        assert_eq!(map_role("AXWhatever", ""), Role::Unknown);
        assert!(is_toggle_button("AXCheckBox", " Toggle Button "));
        assert!(!is_toggle_button("AXCheckBox", "checkbox"));
        assert!(!is_toggle_button("AXButton", "toggle button"));
    }
    #[test]
    fn utf16() {
        let t = "a😀b";
        assert_eq!(utf16_to_char(t, 3), 2);
        assert_eq!(char_to_utf16(t, 2), 3);
        assert_eq!(cmd_shortcut("S", Some(1)), "shift command s");
        assert_eq!(cmd_shortcut("", None), "");
    }
}
