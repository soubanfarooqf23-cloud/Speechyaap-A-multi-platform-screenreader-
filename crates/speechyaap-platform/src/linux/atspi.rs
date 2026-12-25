//! AT-SPI2 over D-Bus (pure Rust, via zbus).

use speechyaap_core::LockExt;
use speechyaap_core::events::{AppEvent, EventSink, Politeness};
use speechyaap_core::model::{Accessible, Node, NodeInfo, Rect, Role, States, TextSnapshot};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zbus::blocking::Connection;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};

const ACC: &str = "org.a11y.atspi.Accessible";
const ACTION: &str = "org.a11y.atspi.Action";
const PROPS: &str = "org.freedesktop.DBus.Properties";

pub fn connect() -> Result<Connection, String> {
    let session = zbus::blocking::connection::Builder::session()
        .map_err(|e| format!("no D-Bus session: {e}"))?
        .method_timeout(Duration::from_secs(2))
        .build()
        .map_err(|e| format!("no D-Bus session: {e}"))?;
    let addr: String = session
        .call_method(Some("org.a11y.Bus"), "/org/a11y/bus", Some("org.a11y.Bus"), "GetAddress", &())
        .map_err(|e| format!("accessibility bus not running: {e}"))?
        .body()
        .deserialize()
        .map_err(|e| e.to_string())?;
    zbus::blocking::connection::Builder::address(addr.as_str())
        .map_err(|e| e.to_string())?
        .method_timeout(Duration::from_millis(1500))
        .build()
        .map_err(|e| e.to_string())
}

#[derive(Clone)]
pub struct AtspiNode {
    pub conn: Arc<Connection>,
    pub bus: String,
    pub path: String,
}

impl std::fmt::Debug for AtspiNode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "AtspiNode({} {})", self.bus, self.path)
    }
}

fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}

impl AtspiNode {
    pub fn new(conn: Arc<Connection>, bus: String, path: String) -> Arc<AtspiNode> {
        Arc::new(AtspiNode { conn, bus, path })
    }

    fn call<B, R>(&self, iface: &str, method: &str, body: &B) -> Option<R>
    where
        B: serde::Serialize + zbus::zvariant::DynamicType,
        R: for<'d> serde::Deserialize<'d> + zbus::zvariant::Type,
    {
        let msg = self.conn.call_method(Some(self.bus.as_str()), self.path.as_str(), Some(iface), method, body).ok()?;
        msg.body().deserialize::<R>().ok()
    }

    fn prop(&self, iface: &str, name: &str) -> Option<OwnedValue> {
        self.call::<_, OwnedValue>(PROPS, "Get", &(iface, name))
    }

    fn prop_str(&self, iface: &str, name: &str) -> String {
        self.prop(iface, name).and_then(|v| String::try_from(v).ok()).unwrap_or_default()
    }

    fn prop_i32(&self, iface: &str, name: &str) -> Option<i32> {
        self.prop(iface, name).and_then(|v| i32::try_from(v).ok())
    }

    fn node_at(&self, r: (String, OwnedObjectPath)) -> Option<Node> {
        let path = r.1.as_str().to_string();
        if path == "/org/a11y/atspi/null" || r.0.is_empty() {
            return None;
        }
        Some(AtspiNode::new(self.conn.clone(), r.0, path))
    }

    pub fn interfaces(&self) -> Vec<String> {
        self.call::<_, Vec<String>>(ACC, "GetInterfaces", &()).unwrap_or_default()
    }
}

/// AtspiRole → Role. Numbers from atspi-constants.h.
pub fn map_role(r: u32) -> Role {
    match r {
        2 => Role::Alert,
        7 => Role::CheckBox,
        8 => Role::CheckMenuItem,
        10 | 57 => Role::ColumnHeader,
        11 => Role::ComboBox,
        16 => Role::Dialog,
        23 | 69 => Role::Window,
        26 | 27 => Role::Image,
        29 => Role::Label,
        31 | 98 => Role::List,
        32 => Role::ListItem,
        33 | 41 => Role::Menu,
        34 => Role::MenuBar,
        35 => Role::MenuItem,
        37 => Role::Tab,
        38 => Role::TabList,
        39 | 49 => Role::Pane,
        40 => Role::PasswordEdit,
        42 => Role::ProgressBar,
        43 => Role::Button,
        44 => Role::RadioButton,
        45 => Role::RadioMenuItem,
        47 | 58 => Role::RowHeader,
        48 => Role::ScrollBar,
        50 => Role::Separator,
        51 => Role::Slider,
        52 => Role::SpinButton,
        54 => Role::StatusBar,
        55 => Role::Table,
        56 => Role::Cell,
        60 => Role::Terminal,
        61 | 77 | 79 => Role::Edit,
        62 => Role::ToggleButton,
        63 => Role::Toolbar,
        64 => Role::Tooltip,
        65 | 66 => Role::Tree,
        73 => Role::Paragraph,
        75 => Role::Application,
        82 | 92..=94 | 96 => Role::Document,
        95 => Role::WebArea,
        83 => Role::Heading,
        88 => Role::Link,
        90 => Role::Row,
        91 => Role::TreeItem,
        99 | 87 | 85 => Role::Group,
        105 => Role::BlockQuote,
        109 => Role::Article,
        110 => Role::Landmark,
        113 => Role::Math,
        116 => Role::StaticText,
        78 | 106 | 107 => Role::Embedded,
        129 => Role::MenuButton,
        130 => Role::Switch,
        _ => Role::Unknown,
    }
}

fn has(bits: &[u32], state: u32) -> bool {
    let (w, b) = ((state / 32) as usize, state % 32);
    bits.get(w).is_some_and(|v| v & (1 << b) != 0)
}

pub fn map_states(bits: &[u32]) -> States {
    let mut s = States::empty();
    s.set(States::FOCUSABLE, has(bits, 11));
    s.set(States::FOCUSED, has(bits, 12));
    s.set(States::CHECKED, has(bits, 4));
    s.set(States::PRESSED, has(bits, 20));
    s.set(States::SELECTED, has(bits, 23));
    s.set(States::EXPANDED, has(bits, 10));
    s.set(States::COLLAPSED, has(bits, 9) && !has(bits, 10));
    s.set(States::UNAVAILABLE, !has(bits, 8) && !has(bits, 24));
    s.set(States::BUSY, has(bits, 3));
    s.set(States::MULTILINE, has(bits, 17));
    s.set(States::HALF_CHECKED, has(bits, 32));
    s.set(States::REQUIRED, has(bits, 33));
    s.set(States::INVALID, has(bits, 36));
    s.set(States::VISITED, has(bits, 40));
    s.set(States::CHECKABLE, has(bits, 41));
    s.set(States::HAS_POPUP, has(bits, 42));
    s.set(States::READ_ONLY, has(bits, 43));
    s.set(States::EDITABLE, has(bits, 7));
    s.set(States::MODAL, has(bits, 16));
    s.set(States::INVISIBLE, !has(bits, 25) && !has(bits, 30));
    s
}

impl AtspiNode {
    fn selected_option_name(&self) -> Option<String> {
        let mut frontier: Vec<Node> = self.children();
        for _ in 0..2 {
            let mut next = vec![];
            for c in frontier.iter().take(300) {
                let i = c.info();
                if i.states.contains(States::SELECTED) && matches!(i.role, Role::MenuItem | Role::ListItem | Role::RadioMenuItem | Role::CheckMenuItem) && !i.name.is_empty() {
                    return Some(i.name);
                }
                next.extend(c.children());
            }
            frontier = next;
        }
        None
    }
}

impl Accessible for AtspiNode {
    fn key(&self) -> u64 {
        fnv(&self.bus) ^ fnv(&self.path).rotate_left(1)
    }

    // The body reads the attributes (with early returns); tidy runs on every result.
    #[allow(clippy::redundant_closure_call)]
    fn info(&self) -> NodeInfo {
        let mut info = (|| -> NodeInfo {
        let role_n: u32 = self.call(ACC, "GetRole", &()).unwrap_or(0);
        let states: Vec<u32> = self.call(ACC, "GetState", &()).unwrap_or_default();
        let attrs: HashMap<String, String> = self.call(ACC, "GetAttributes", &()).unwrap_or_default();
        let mut info = NodeInfo {
            role: map_role(role_n),
            role_text: self.call::<_, String>(ACC, "GetLocalizedRoleName", &()).unwrap_or_default(),
            name: self.prop_str(ACC, "Name"),
            description: self.prop_str(ACC, "Description"),
            states: map_states(&states),
            ..Default::default()
        };
        if let Some(roles) = attrs.get("xml-roles") {
            match roles.split_whitespace().next() {
                Some("application") => info.role = Role::Embedded,
                Some("grid" | "treegrid") => info.role = Role::Grid,
                Some("searchbox") if info.role != Role::PasswordEdit => info.role = Role::SearchField,
                _ => {}
            }
        }
        if role_n == 61 && info.states.contains(States::READ_ONLY) && !info.states.contains(States::EDITABLE) && !info.states.contains(States::FOCUSABLE) {
            info.role = Role::StaticText;
        }
        if let Some(l) = attrs.get("level").and_then(|l| l.parse().ok()) {
            info.level = Some(l);
        }
        info.placeholder = attrs.get("placeholder-text").cloned().unwrap_or_default();
        if let (Some(p), Some(n)) = (attrs.get("posinset").and_then(|v| v.parse().ok()), attrs.get("setsize").and_then(|v| v.parse().ok())) {
            info.position = Some((p, n));
        }
        if info.role == Role::Landmark {
            info.role_text = attrs.get("xml-roles").cloned().unwrap_or(info.role_text);
        }
        let ifaces = self.interfaces();
        if ifaces.iter().any(|i| i == "org.a11y.atspi.Value") {
            if let Some(v) = self.prop("org.a11y.atspi.Value", "CurrentValue").and_then(|v| f64::try_from(v).ok()) {
                let text = self.prop_str("org.a11y.atspi.Value", "Text");
                info.value = if !text.is_empty() { text } else if v.fract() == 0.0 { format!("{}", v as i64) } else { format!("{v:.1}") };
            }
        }
        // Icon-only controls: the description (tooltip), then the toolkit's
        // accessible id / widget name made speakable.
        if info.name.is_empty() && matches!(info.role, Role::Button | Role::MenuButton | Role::ToggleButton | Role::CheckBox | Role::RadioButton | Role::Link | Role::Tab | Role::MenuItem | Role::Image) {
            info.name = if info.description.is_empty() {
                let id = self.prop_str(ACC, "AccessibleId");
                let id = if id.is_empty() { attrs.get("id").cloned().unwrap_or_default() } else { id };
                speechyaap_core::model::humanize_identifier(&id)
            } else {
                std::mem::take(&mut info.description)
            };
        }
        if info.role == Role::ComboBox && info.value.is_empty() {
            // <select>: the value is the selected option, one or two levels down.
            info.value = self.selected_option_name().unwrap_or_default();
        }
        if (info.role.is_editable_text() || matches!(info.role, Role::StaticText | Role::Label))
            && ifaces.iter().any(|i| i == "org.a11y.atspi.Text")
        {
            if let Some(t) = self.call::<_, String>("org.a11y.atspi.Text", "GetText", &(0i32, 4096i32)) {
                if info.role.is_editable_text() {
                    info.value = t;
                } else if info.name.is_empty() {
                    info.name = t;
                }
            }
        }
        if info.role == Role::PasswordEdit {
            // AT-SPI has no protected state; the password-text role is the signal.
            info.states.insert(States::PROTECTED);
            info.value = speechyaap_core::model::mask_secret(&info.value);
        }
        if ifaces.iter().any(|i| i == "org.a11y.atspi.Component") {
            if let Some((x, y, w, h)) = self.call::<_, (i32, i32, i32, i32)>("org.a11y.atspi.Component", "GetExtents", &(0u32,)) {
                info.bounds = Some(Rect { x: x as f64, y: y as f64, w: w as f64, h: h as f64 });
            }
        }
        if info.role == Role::Link {
            if let Some(uri) = self.call::<_, String>("org.a11y.atspi.Hyperlink", "GetURI", &(0i32,)) {
                info.url = uri;
            }
        }
        info
        })();
        info.tidy();
        info
    }

    fn parent(&self) -> Option<Node> {
        let v = self.prop(ACC, "Parent")?;
        let r: (String, OwnedObjectPath) = v.try_into().ok()?;
        self.node_at(r)
    }

    fn child_count(&self) -> usize {
        self.prop_i32(ACC, "ChildCount").unwrap_or(0).max(0) as usize
    }

    fn children(&self) -> Vec<Node> {
        self.call::<_, Vec<(String, OwnedObjectPath)>>(ACC, "GetChildren", &())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|r| self.node_at(r))
            .collect()
    }

    fn selected_items(&self) -> Option<Vec<Node>> {
        const SELECTION: &str = "org.a11y.atspi.Selection";
        let n = self.prop_i32(SELECTION, "NSelectedChildren")?;
        if !(0..=200).contains(&n) { return None; }
        (0..n).map(|i| self.node_at(self.call(SELECTION, "GetSelectedChild", &(i,))?)).collect()
    }

    fn text(&self) -> Option<TextSnapshot> {
        const T: &str = "org.a11y.atspi.Text";
        let n = self.prop_i32(T, "CharacterCount")?;
        let mut text: String = self.call(T, "GetText", &(0i32, n.min(500_000)))?;
        if self.call::<_, u32>(ACC, "GetRole", &()) == Some(40) {
            text = speechyaap_core::model::mask_secret(&text);
        }
        let caret = self.prop_i32(T, "CaretOffset").unwrap_or(0).max(0) as usize;
        let sel = self.call::<_, (i32, i32)>(T, "GetSelection", &(0i32,)).map(|(a, b)| (a.max(0) as usize, b.max(0) as usize)).unwrap_or((caret, caret));
        Some(TextSnapshot { text, caret, selection: sel })
    }

    fn hypertext(&self) -> Option<String> {
        const T: &str = "org.a11y.atspi.Text";
        if !self.interfaces().iter().any(|i| i == T) {
            return None;
        }
        let n = self.prop_i32(T, "CharacterCount")?;
        if n <= 0 {
            return None;
        }
        if self.call::<_, u32>(ACC, "GetRole", &()) == Some(40) {
            return None;
        }
        let t: String = self.call(T, "GetText", &(0i32, n.min(200_000)))?;
        (!t.trim().is_empty()).then_some(t)
    }

    fn activate(&self) -> bool {
        self.call::<_, bool>("org.a11y.atspi.Action", "DoAction", &(0i32,)).unwrap_or(false)
    }

    fn set_caret(&self, offset: usize) -> bool {
        self.call::<_, bool>("org.a11y.atspi.Text", "SetCaretOffset", &(offset as i32,)).unwrap_or(false)
    }

    fn grid_location(&self) -> Option<(usize, usize, Node)> {
        // AT-SPI TableCell: GetRowColumnSpan → (ok, row, col, rowspan, colspan).
        const TC: &str = "org.a11y.atspi.TableCell";
        if !self.interfaces().iter().any(|i| i == TC) {
            return None;
        }
        let (ok, row, col, _, _): (bool, i32, i32, i32, i32) = self.call(TC, "GetRowColumnSpan", &())?;
        if !ok {
            return None;
        }
        let table = self.prop(TC, "Table").and_then(|v| <(String, OwnedObjectPath)>::try_from(v).ok()).and_then(|r| self.node_at(r))?;
        Some((row.max(0) as usize, col.max(0) as usize, table))
    }

    fn grid_cell(&self, row: usize, col: usize) -> Option<Node> {
        let r: (String, OwnedObjectPath) = self.call("org.a11y.atspi.Table", "GetAccessibleAt", &(row as i32, col as i32))?;
        self.node_at(r)
    }

    fn grid_size(&self) -> Option<(usize, usize)> {
        const T: &str = "org.a11y.atspi.Table";
        Some((self.prop_i32(T, "NRows")?.max(0) as usize, self.prop_i32(T, "NColumns")?.max(0) as usize))
    }

    fn actions(&self) -> Vec<(String, String)> {
        let n: i32 = self.call(ACTION, "GetNActions", &()).unwrap_or(0);
        (0..n.min(20))
            .filter_map(|i| {
                let id: String = self.call(ACTION, "GetName", &(i,))?;
                let label: String = self.call::<_, String>(ACTION, "GetLocalizedName", &(i,)).filter(|l| !l.is_empty()).unwrap_or_else(|| id.clone());
                Some((i.to_string(), label))
            })
            .collect()
    }

    fn do_action(&self, id: &str) -> bool {
        id.parse::<i32>().ok().and_then(|i| self.call::<_, bool>(ACTION, "DoAction", &(i,))).unwrap_or(false)
    }

    fn select(&self) -> bool {
        // Ask the parent list to select this child.
        let Some(v) = self.prop(ACC, "Parent") else { return false };
        let Ok((bus, path)) = <(String, OwnedObjectPath)>::try_from(v) else { return false };
        let parent = AtspiNode::new(self.conn.clone(), bus, path.as_str().to_string());
        let idx: i32 = self.call(ACC, "GetIndexInParent", &()).unwrap_or(-1);
        idx >= 0 && parent.call::<_, bool>("org.a11y.atspi.Selection", "SelectChild", &(idx,)).unwrap_or(false)
    }

    fn set_focus(&self) -> bool {
        self.call::<_, bool>("org.a11y.atspi.Component", "GrabFocus", &()).unwrap_or(false)
    }

    fn scroll_into_view(&self) -> bool {
        // ATSPI_SCROLL_ANYWHERE
        self.call::<_, bool>("org.a11y.atspi.Component", "ScrollTo", &(6u32,)).unwrap_or(false)
    }

    fn app_name(&self) -> String {
        self.call::<_, (String, OwnedObjectPath)>(ACC, "GetApplication", &())
            .and_then(|r| self.node_at(r))
            .map(|a| a.info().name)
            .unwrap_or_default()
    }

    fn dev_info(&self) -> String {
        format!("bus: {}\npath: {}\ninterfaces: {:?}\n{:#?}", self.bus, self.path, self.interfaces(), self.info())
    }
}

pub fn register_events(conn: &Connection) {
    for ev in ["object:", "window:", "focus:", "document:load-complete"] {
        let reg = |body: &dyn Fn() -> zbus::Result<zbus::Message>| body().is_ok();
        let ok = reg(&|| {
            conn.call_method(
                Some("org.a11y.atspi.Registry"),
                "/org/a11y/atspi/registry",
                Some("org.a11y.atspi.Registry"),
                "RegisterEvent",
                &(ev, Vec::<String>::new(), ""),
            )
        }) || reg(&|| conn.call_method(Some("org.a11y.atspi.Registry"), "/org/a11y/atspi/registry", Some("org.a11y.atspi.Registry"), "RegisterEvent", &(ev,)));
        if !ok {
            log::warn!("could not register AT-SPI event {ev}");
        }
    }
}

/// Deserialize the event body; AT-SPI ≥ 2.40 sends `siiva{sv}`, older `siiv(so)`.
fn event_fields(msg: &zbus::Message) -> Option<(String, i32, i32, OwnedValue)> {
    let body = msg.body();
    if let Ok((k, a, b, v, _)) = body.deserialize::<(String, i32, i32, OwnedValue, HashMap<String, OwnedValue>)>() {
        return Some((k, a, b, v));
    }
    body.deserialize::<(String, i32, i32, OwnedValue, (String, OwnedObjectPath))>().ok().map(|(k, a, b, v, _)| (k, a, b, v))
}

pub fn spawn_events(conn: Arc<Connection>, sink: EventSink, last_focus: Arc<Mutex<Option<Node>>>) -> Result<(), String> {
    register_events(&conn);
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .path_namespace("/org/a11y/atspi/accessible")
        .map_err(|e| e.to_string())?
        .build();
    let iter = zbus::blocking::MessageIterator::for_match_rule(rule, &conn, Some(256)).map_err(|e| e.to_string())?;
    std::thread::Builder::new()
        .name("atspi-events".into())
        .spawn(move || {
            for msg in iter {
                let Ok(msg) = msg else { continue };
                let h = msg.header();
                let (Some(iface), Some(member), Some(sender), Some(path)) = (h.interface(), h.member(), h.sender(), h.path()) else { continue };
                let node: Node = AtspiNode::new(conn.clone(), sender.to_string(), path.to_string());
                let Some((kind, d1, _d2, any)) = event_fields(&msg) else { continue };
                let ev = match (iface.as_str(), member.as_str(), kind.as_str()) {
                    ("org.a11y.atspi.Event.Object", "StateChanged", "focused") if d1 == 1 => {
                        *last_focus.lock_ok() = Some(node.clone());
                        AppEvent::Focus(node)
                    }
                    ("org.a11y.atspi.Event.Focus", "Focus", _) => {
                        *last_focus.lock_ok() = Some(node.clone());
                        AppEvent::Focus(node)
                    }
                    ("org.a11y.atspi.Event.Object", "StateChanged", "checked" | "expanded" | "pressed" | "selected" | "indeterminate" | "busy" | "editable" | "read-only") => AppEvent::StateChanged(node),
                    ("org.a11y.atspi.Event.Object", "TextCaretMoved", _) => AppEvent::CaretMoved(node),
                    ("org.a11y.atspi.Event.Object", "TextChanged", _) => AppEvent::ValueChanged(node),
                    ("org.a11y.atspi.Event.Object", "PropertyChange", "accessible-name") => AppEvent::NameChanged(node),
                    ("org.a11y.atspi.Event.Object", "PropertyChange", "accessible-value") => AppEvent::ValueChanged(node),
                    ("org.a11y.atspi.Event.Object", "SelectionChanged", _) => AppEvent::SelectionChanged(node),
                    ("org.a11y.atspi.Event.Object", "Announcement", _) => {
                        let text = String::try_from(any).unwrap_or_default();
                        if text.is_empty() {
                            continue;
                        }
                        AppEvent::Announcement(text, Politeness::Polite)
                    }
                    ("org.a11y.atspi.Event.Document", "LoadComplete", _) => AppEvent::TextChanged(node),
                    ("org.a11y.atspi.Event.Window", "Activate", _) => {
                        let app = node.app_name();
                        AppEvent::Foreground { window: Some(node), app }
                    }
                    _ => continue,
                };
                if sink.send(ev).is_err() {
                    return;
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Desktop root (registry) and its applications, for tests and `--dump-tree`.
pub fn desktop(conn: Arc<Connection>) -> Node {
    AtspiNode::new(conn, "org.a11y.atspi.Registry".into(), "/org/a11y/atspi/accessible/root".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn states_and_roles() {
        // focused(12) + checked(4) + enabled(8) + showing(25)
        let bits = [(1 << 12) | (1 << 4) | (1 << 8) | (1 << 25), 1 << (41 - 32)];
        let s = map_states(&bits);
        assert!(s.contains(States::FOCUSED) && s.contains(States::CHECKED) && s.contains(States::CHECKABLE));
        assert!(!s.contains(States::UNAVAILABLE));
        assert_eq!(map_role(43), Role::Button);
        assert_eq!(map_role(88), Role::Link);
        assert_eq!(map_role(129), Role::MenuButton);
        assert_eq!(map_role(130), Role::Switch);
        assert_ne!(map_role(125), Role::Switch);
    }
}
