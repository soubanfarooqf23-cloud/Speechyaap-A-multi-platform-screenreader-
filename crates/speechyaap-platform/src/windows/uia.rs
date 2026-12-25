//! UI Automation backend: [`Accessible`] over `IUIAutomationElement`, plus
//! the COM event handlers that feed Speechyaap's event loop.

use speechyaap_core::LockExt;
use speechyaap_core::events::{AppEvent, EventSink, Politeness};
use speechyaap_core::model::{Accessible, Node, NodeInfo, Rect, Role, States, TextSnapshot};
use std::sync::{Arc, Mutex, OnceLock};
use windows::core::{implement, Interface, Ref, BSTR};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
use windows::Win32::System::Ole::{SafeArrayAccessData, SafeArrayDestroy, SafeArrayGetUBound, SafeArrayUnaccessData};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;

thread_local! {
    static COM: () = unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    };
}

pub fn ensure_com() {
    COM.with(|_| {});
}

pub struct Uia {
    pub auto: IUIAutomation,
    pub cache: IUIAutomationCacheRequest,
    pub walker: IUIAutomationTreeWalker,
}

// UIA objects are free-threaded (agile) in the MTA.
unsafe impl Send for Uia {}
unsafe impl Sync for Uia {}

const CACHED_PROPS: &[UIA_PROPERTY_ID] = &[
    UIA_NamePropertyId,
    UIA_ControlTypePropertyId,
    UIA_LocalizedControlTypePropertyId,
    UIA_IsEnabledPropertyId,
    UIA_HasKeyboardFocusPropertyId,
    UIA_IsPasswordPropertyId,
    UIA_HelpTextPropertyId,
    UIA_FullDescriptionPropertyId,
    UIA_BoundingRectanglePropertyId,
    UIA_AcceleratorKeyPropertyId,
    UIA_IsRequiredForFormPropertyId,
    UIA_ValueValuePropertyId,
    UIA_ValueIsReadOnlyPropertyId,
    UIA_RangeValueValuePropertyId,
    UIA_ToggleToggleStatePropertyId,
    UIA_ExpandCollapseExpandCollapseStatePropertyId,
    UIA_SelectionItemIsSelectedPropertyId,
    UIA_PositionInSetPropertyId,
    UIA_SizeOfSetPropertyId,
    UIA_LevelPropertyId,
    UIA_HeadingLevelPropertyId,
    UIA_LandmarkTypePropertyId,
    UIA_LocalizedLandmarkTypePropertyId,
    UIA_IsOffscreenPropertyId,
    UIA_IsDataValidForFormPropertyId,
    UIA_FrameworkIdPropertyId,
    UIA_AriaRolePropertyId,
    UIA_AriaPropertiesPropertyId,
    UIA_ClassNamePropertyId,
    UIA_IsDialogPropertyId,
    // Pattern availability: UIA hands out a *default* value (0, Off,
    // LeafNode) for pattern properties an element does not support, so a
    // property is only meaningful when its pattern is available. Without
    // these every window, button and list item read as "0".
    UIA_IsValuePatternAvailablePropertyId,
    UIA_IsRangeValuePatternAvailablePropertyId,
    UIA_IsTogglePatternAvailablePropertyId,
    UIA_IsExpandCollapsePatternAvailablePropertyId,
    UIA_IsSelectionItemPatternAvailablePropertyId,
];

pub fn uia() -> Option<&'static Uia> {
    static U: OnceLock<Option<Uia>> = OnceLock::new();
    U.get_or_init(|| unsafe {
        ensure_com();
        let auto: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
            .or_else(|_| CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER))
            .ok()?;
        // Bound cross-process waits on hung apps; ignore errors (older Windows).
        if let Ok(a6) = auto.cast::<IUIAutomation6>() {
            let _ = a6.SetConnectionTimeout(1000);
            let _ = a6.SetTransactionTimeout(2000);
        }
        let cache = auto.CreateCacheRequest().ok()?;
        for p in CACHED_PROPS {
            let _ = cache.AddProperty(*p);
        }
        let walker = auto.ControlViewWalker().ok()?;
        Some(Uia { auto, cache, walker })
    })
    .as_ref()
}

#[derive(Clone)]
pub struct UiaNode {
    pub el: IUIAutomationElement,
    key: u64,
    /// Part of a [`Accessible::snapshot`]: properties and children are read
    /// from the local cache, with no cross-process calls.
    cached: bool,
}

unsafe impl Send for UiaNode {}
unsafe impl Sync for UiaNode {}

impl std::fmt::Debug for UiaNode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "UiaNode({:x})", self.key)
    }
}

fn runtime_key(el: &IUIAutomationElement) -> u64 {
    unsafe {
        let Ok(sa) = el.GetRuntimeId() else { return 0 };
        if sa.is_null() {
            return 0;
        }
        let mut h: u64 = 0xcbf29ce484222325;
        if let Ok(ub) = SafeArrayGetUBound(sa, 1) {
            let mut data: *mut core::ffi::c_void = std::ptr::null_mut();
            if SafeArrayAccessData(sa, &mut data).is_ok() {
                let ints = std::slice::from_raw_parts(data as *const i32, (ub + 1).max(0) as usize);
                for i in ints {
                    h = (h ^ (*i as u32 as u64)).wrapping_mul(0x100000001b3);
                }
                let _ = SafeArrayUnaccessData(sa);
            }
        }
        let _ = SafeArrayDestroy(sa);
        h
    }
}

impl UiaNode {
    pub fn new(el: IUIAutomationElement) -> Arc<UiaNode> {
        let key = runtime_key(&el);
        Arc::new(UiaNode { el, key, cached: false })
    }
    fn cached_node(el: IUIAutomationElement) -> Node {
        let key = runtime_key(&el);
        Arc::new(UiaNode { el, key, cached: true })
    }
    pub fn node(el: IUIAutomationElement) -> Node {
        UiaNode::new(el)
    }
}

fn v_str(v: &VARIANT) -> String {
    BSTR::try_from(v).map(|b| b.to_string()).unwrap_or_default()
}
fn v_i32(v: &VARIANT) -> Option<i32> {
    i32::try_from(v).ok()
}
fn v_bool(v: &VARIANT) -> Option<bool> {
    bool::try_from(v).ok()
}
fn v_f64(v: &VARIANT) -> Option<f64> {
    f64::try_from(v).ok()
}

/// `AriaProperties` is "name=value;name=value" with `\;` escapes.
pub fn parse_aria_properties(s: &str) -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    let mut cur = String::new();
    let mut parts = vec![];
    let mut esc = false;
    for c in s.chars() {
        if esc {
            cur.push(c);
            esc = false;
        } else if c == '\\' {
            esc = true;
        } else if c == ';' {
            parts.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    parts.push(cur);
    for p in parts {
        if let Some((k, v)) = p.split_once('=') {
            out.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    out
}

pub fn map_control_type(ct: i32) -> Role {
    match ct {
        50000 => Role::Button,
        50002 => Role::CheckBox,
        50003 => Role::ComboBox,
        50004 => Role::Edit,
        50005 => Role::Link,
        50006 => Role::Image,
        50007 => Role::ListItem,
        50008 => Role::List,
        50009 => Role::Menu,
        50010 => Role::MenuBar,
        50011 => Role::MenuItem,
        50012 => Role::ProgressBar,
        50013 => Role::RadioButton,
        50014 => Role::ScrollBar,
        50015 => Role::Slider,
        50016 => Role::SpinButton,
        50017 => Role::StatusBar,
        50018 => Role::TabList,
        50019 => Role::Tab,
        50020 => Role::StaticText,
        50021 => Role::Toolbar,
        50022 => Role::Tooltip,
        50023 => Role::Tree,
        50024 => Role::TreeItem,
        50026 => Role::Group,
        50028 => Role::Grid,
        50029 => Role::ListItem,
        50030 => Role::Document,
        50031 => Role::MenuButton,
        50032 => Role::Window,
        50033 => Role::Pane,
        50034 => Role::Row,
        50025 => Role::Unknown,
        50037 => Role::Unknown,
        50035 => Role::ColumnHeader,
        50036 => Role::Table,
        50038 => Role::Separator,
        _ => Role::Unknown,
    }
}

impl Accessible for UiaNode {
    fn key(&self) -> u64 {
        self.key
    }

    // The body reads the attributes (with early returns); tidy runs on every result.
    #[allow(clippy::redundant_closure_call)]
    fn info(&self) -> NodeInfo {
        let mut info = (|| -> NodeInfo {
        ensure_com();
        let Some(u) = uia() else { return NodeInfo::default() };
        let c = if self.cached {
            self.el.clone()
        } else {
            match unsafe { self.el.BuildUpdatedCache(&u.cache) } {
                Ok(c) => c,
                Err(_) => return NodeInfo::default(),
            }
        };
        let get = |p: UIA_PROPERTY_ID| unsafe { c.GetCachedPropertyValue(p).unwrap_or_default() };
        // `ignoreDefault`: providers that never set a property report UIA's
        // default instead, which for validity reads as "invalid" everywhere.
        let get_set = |p: UIA_PROPERTY_ID| unsafe { c.GetCachedPropertyValueEx(p, true).unwrap_or_default() };
        let framework = v_str(&get(UIA_FrameworkIdPropertyId));
        let aria_role = v_str(&get(UIA_AriaRolePropertyId));
        let aria = parse_aria_properties(&v_str(&get(UIA_AriaPropertiesPropertyId)));
        let has = |p: UIA_PROPERTY_ID| v_bool(&get(p)) == Some(true);
        let (has_value, has_range, has_toggle, has_expand, has_select) = (
            has(UIA_IsValuePatternAvailablePropertyId),
            has(UIA_IsRangeValuePatternAvailablePropertyId),
            has(UIA_IsTogglePatternAvailablePropertyId),
            has(UIA_IsExpandCollapsePatternAvailablePropertyId),
            has(UIA_IsSelectionItemPatternAvailablePropertyId),
        );
        let class = v_str(&get(UIA_ClassNamePropertyId));
        let ct = v_i32(&get(UIA_ControlTypePropertyId)).unwrap_or(0);
        let mut role = map_control_type(ct);
        // Win32 dialogs (#32770: Run, Save As, message boxes) and windows that
        // declare IsDialog are dialogs, as NVDA's Dialog overlay class does.
        if role == Role::Window && (class == "#32770" || has(UIA_IsDialogPropertyId)) {
            role = Role::Dialog;
        }
        if v_bool(&get(UIA_IsPasswordPropertyId)) == Some(true) {
            role = Role::PasswordEdit;
        }
        let is_web = matches!(framework.as_str(), "Chrome" | "Gecko" | "MicrosoftEdge");
        if role == Role::Document && is_web {
            role = Role::WebArea;
        }
        if is_web {
            role = match (role, aria_role.as_str()) {
                (_, "application") => Role::Embedded,
                (_, "textbox") => if role == Role::PasswordEdit { role } else { Role::Edit },
                (_, "searchbox") => Role::SearchField,
                (_, "toolbar") => Role::Toolbar,
                (_, "grid" | "treegrid") => Role::Grid,
                (_, "paragraph") => Role::Paragraph,
                (_, "blockquote") => Role::BlockQuote,
                (_, "article") => Role::Article,
                (_, "math") => Role::Math,
                (Role::Group, "list") => Role::List,
                (Role::Group, "listitem") => Role::ListItem,
                (Role::Group, "dialog" | "alertdialog") => Role::Dialog,
                (Role::Group, "alert") => Role::Alert,
                (Role::Button, "switch") => Role::Switch,
                (r, _) => r,
            };
        }
        let heading = v_i32(&get(UIA_HeadingLevelPropertyId)).unwrap_or(80050);
        let mut info = NodeInfo { role, role_text: v_str(&get(UIA_LocalizedControlTypePropertyId)), ..Default::default() };
        if (80051..=80059).contains(&heading) {
            info.role = Role::Heading;
            info.level = Some((heading - 80050) as u32);
        } else if aria_role == "heading" || (is_web && info.role_text.eq_ignore_ascii_case("heading")) {
            info.role = Role::Heading;
            info.level = aria.get("level").and_then(|l| l.parse().ok()).or_else(|| v_i32(&get(UIA_LevelPropertyId)).filter(|l| *l > 0).map(|l| l as u32));
        }
        let landmark = v_i32(&get(UIA_LandmarkTypePropertyId)).unwrap_or(0);
        if landmark != 0 {
            info.role = Role::Landmark;
            info.role_text = v_str(&get(UIA_LocalizedLandmarkTypePropertyId));
        }
        info.name = v_str(&get(UIA_NamePropertyId));
        info.description = {
            let d = v_str(&get(UIA_FullDescriptionPropertyId));
            if d.is_empty() { v_str(&get(UIA_HelpTextPropertyId)) } else { d }
        };
        let value = if has_value { v_str(&get(UIA_ValueValuePropertyId)) } else { String::new() };
        info.value = if value.is_empty() && has_range {
            v_f64(&get(UIA_RangeValueValuePropertyId)).map(|f| if f.fract() == 0.0 { format!("{}", f as i64) } else { format!("{f:.1}") }).unwrap_or_default()
        } else {
            value
        };
        // Containers echo their own name as a value (some Win32 panes); it
        // adds nothing.
        let echoes_name = info.value == info.name && !info.role.is_editable_text();
        let container = matches!(info.role, Role::Window | Role::Dialog | Role::Pane | Role::Group | Role::MenuItem | Role::Tab | Role::TabList | Role::Toolbar | Role::MenuBar | Role::Menu | Role::Button);
        if echoes_name || (container && !has_range) {
            info.value.clear();
        }
        if info.role == Role::StaticText && info.name.is_empty() {
            info.name = std::mem::take(&mut info.value);
        }
        // Icon-only controls: the help text, then the AutomationId made
        // speakable, so no control is just "button".
        if info.name.is_empty() && matches!(info.role, Role::Button | Role::MenuButton | Role::ToggleButton | Role::CheckBox | Role::RadioButton | Role::Link | Role::Tab | Role::MenuItem | Role::Image) {
            info.name = if info.description.is_empty() {
                speechyaap_core::model::humanize_identifier(&unsafe { self.el.CurrentAutomationId() }.map(|b| b.to_string()).unwrap_or_default())
            } else {
                std::mem::take(&mut info.description)
            };
        }
        // Browsers expose a link's address as its Value; it is not content.
        if matches!(info.role, Role::Link | Role::Image) {
            info.url = std::mem::take(&mut info.value);
        }
        let mut s = States::empty();
        s.set(States::UNAVAILABLE, v_bool(&get(UIA_IsEnabledPropertyId)) == Some(false));
        s.set(States::FOCUSED, v_bool(&get(UIA_HasKeyboardFocusPropertyId)) == Some(true));
        s.set(States::REQUIRED, v_bool(&get(UIA_IsRequiredForFormPropertyId)) == Some(true));
        s.set(States::INVALID, v_bool(&get_set(UIA_IsDataValidForFormPropertyId)) == Some(false) || matches!(aria.get("invalid").map(String::as_str), Some("true" | "spelling" | "grammar")));
        s.set(States::VISITED, aria.get("visited").is_some_and(|v| v == "true"));
        s.set(States::CURRENT, aria.get("current").is_some_and(|v| v != "false"));
        s.set(States::HAS_POPUP, info.role == Role::MenuItem && aria.get("haspopup").is_some_and(|v| v != "false"));
        s.set(States::SELECTED, has_select && v_bool(&get(UIA_SelectionItemIsSelectedPropertyId)) == Some(true));
        if has_select {
            s.insert(States::SELECTABLE);
        }
        s.set(States::OFFSCREEN, v_bool(&get(UIA_IsOffscreenPropertyId)) == Some(true));
        if (info.role.is_editable_text() && has_value && v_bool(&get(UIA_ValueIsReadOnlyPropertyId)) == Some(true))
            || aria.get("readonly").is_some_and(|value| value == "true")
        {
            s.insert(States::READ_ONLY);
        }
        if has_toggle {
            if info.role == Role::Button {
                info.role = Role::ToggleButton;
            }
            s.insert(States::CHECKABLE);
            match v_i32(&get(UIA_ToggleToggleStatePropertyId)) {
                Some(1) => s.insert(if info.role == Role::ToggleButton { States::PRESSED } else { States::CHECKED }),
                Some(2) => s.insert(States::HALF_CHECKED),
                _ => {}
            }
        }
        if has_expand {
            match v_i32(&get(UIA_ExpandCollapseExpandCollapseStatePropertyId)) {
                Some(0) => s.insert(States::COLLAPSED),
                Some(1) | Some(2) => s.insert(States::EXPANDED),
                _ => {}
            }
        }
        if info.role == Role::ComboBox && has_value && v_bool(&get(UIA_ValueIsReadOnlyPropertyId)) == Some(false) {
            s.insert(States::EDITABLE);
        }
        info.states = s;
        if info.role == Role::PasswordEdit {
            info.states.insert(States::PROTECTED);
            info.value = speechyaap_core::model::mask_secret(&info.value);
        }
        if let (Some(p), Some(n)) = (v_i32(&get(UIA_PositionInSetPropertyId)), v_i32(&get(UIA_SizeOfSetPropertyId))) {
            if p > 0 && n > 0 {
                info.position = Some((p as u32, n as u32));
            }
        }
        if info.level.is_none() {
            info.level = v_i32(&get(UIA_LevelPropertyId)).filter(|l| *l > 0).map(|l| l as u32);
        }
        info.shortcut = v_str(&get(UIA_AcceleratorKeyPropertyId));
        if let Ok(r) = unsafe { c.CachedBoundingRectangle() } {
            info.bounds = Some(Rect { x: r.left as f64, y: r.top as f64, w: (r.right - r.left) as f64, h: (r.bottom - r.top) as f64 });
        }
        info
        })();
        info.tidy();
        info
    }

    fn parent(&self) -> Option<Node> {
        ensure_com();
        let u = uia()?;
        let p = unsafe { u.walker.GetParentElement(&self.el).ok()? };
        Some(UiaNode::node(p))
    }

    fn children(&self) -> Vec<Node> {
        ensure_com();
        if self.cached {
            let mut out = vec![];
            unsafe {
                if let Ok(arr) = self.el.GetCachedChildren() {
                    for i in 0..arr.Length().unwrap_or(0) {
                        if let Ok(c) = arr.GetElement(i) {
                            out.push(UiaNode::cached_node(c));
                        }
                    }
                }
            }
            return out;
        }
        let Some(u) = uia() else { return vec![] };
        let mut out = vec![];
        unsafe {
            let mut cur = u.walker.GetFirstChildElement(&self.el).ok();
            while let Some(c) = cur {
                let next = u.walker.GetNextSiblingElement(&c).ok();
                out.push(UiaNode::node(c));
                if out.len() > 10_000 {
                    break;
                }
                cur = next;
            }
        }
        out
    }

    fn selected_items(&self) -> Option<Vec<Node>> {
        ensure_com();
        unsafe {
            let pattern = self.el.GetCurrentPatternAs::<IUIAutomationSelectionPattern>(UIA_SelectionPatternId).ok()?;
            let selection = pattern.GetCurrentSelection().ok()?;
            Some((0..selection.Length().ok()?).filter_map(|i| selection.GetElement(i).ok().map(UiaNode::node)).collect())
        }
    }

    fn snapshot(&self) -> Option<Node> {
        ensure_com();
        let u = uia()?;
        unsafe {
            let req = u.auto.CreateCacheRequest().ok()?;
            for p in CACHED_PROPS {
                let _ = req.AddProperty(*p);
            }
            req.SetTreeScope(TreeScope_Subtree).ok()?;
            let el = self.el.BuildUpdatedCache(&req).ok()?;
            Some(UiaNode::cached_node(el))
        }
    }

    fn next_sibling(&self) -> Option<Node> {
        ensure_com();
        unsafe { uia()?.walker.GetNextSiblingElement(&self.el).ok().map(UiaNode::node) }
    }
    fn prev_sibling(&self) -> Option<Node> {
        ensure_com();
        unsafe { uia()?.walker.GetPreviousSiblingElement(&self.el).ok().map(UiaNode::node) }
    }
    fn first_child(&self) -> Option<Node> {
        ensure_com();
        unsafe { uia()?.walker.GetFirstChildElement(&self.el).ok().map(UiaNode::node) }
    }

    fn text(&self) -> Option<TextSnapshot> {
        ensure_com();
        let secret = unsafe { self.el.CurrentIsPassword().map(|b| b.as_bool()).unwrap_or(false) };
        let mask = |t: String| if secret { speechyaap_core::model::mask_secret(&t) } else { t };
        unsafe {
            if let Ok(tp) = self.el.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) {
                let doc = tp.DocumentRange().ok()?;
                let text = doc.GetText(200_000).ok()?.to_string();
                let mut caret = 0;
                let mut sel = (0, 0);
                if let Ok(arr) = tp.GetSelection() {
                    if arr.Length().unwrap_or(0) > 0 {
                        if let Ok(r) = arr.GetElement(0) {
                            let before = doc.Clone().ok()?;
                            let _ = before.MoveEndpointByRange(TextPatternRangeEndpoint_End, &r, TextPatternRangeEndpoint_Start);
                            let start = before.GetText(-1).map(|b| b.to_string().chars().count()).unwrap_or(0);
                            let len = r.GetText(-1).map(|b| b.to_string().chars().count()).unwrap_or(0);
                            sel = (start, start + len);
                            caret = start + len;
                        }
                    }
                }
                return Some(TextSnapshot { text: mask(text), caret, selection: sel });
            }
            if let Ok(vp) = self.el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) {
                let text = vp.CurrentValue().ok()?.to_string();
                let n = text.chars().count();
                return Some(TextSnapshot { text: mask(text), caret: n, selection: (n, n) });
            }
        }
        None
    }

    fn set_caret(&self, offset: usize) -> bool {
        ensure_com();
        unsafe {
            let Ok(tp) = self.el.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) else { return false };
            let Ok(r) = tp.DocumentRange() else { return false };
            // Collapse to the start, then move by characters.
            if r.MoveEndpointByRange(TextPatternRangeEndpoint_End, &r, TextPatternRangeEndpoint_Start).is_err() {
                return false;
            }
            let _ = r.Move(TextUnit_Character, offset as i32);
            r.Select().is_ok()
        }
    }

    fn grid_location(&self) -> Option<(usize, usize, Node)> {
        ensure_com();
        unsafe {
            let gi = self.el.GetCurrentPatternAs::<IUIAutomationGridItemPattern>(UIA_GridItemPatternId).ok()?;
            let row = gi.CurrentRow().ok()?;
            let col = gi.CurrentColumn().ok()?;
            let table = gi.CurrentContainingGrid().ok()?;
            Some((row.max(0) as usize, col.max(0) as usize, UiaNode::node(table)))
        }
    }

    fn grid_cell(&self, row: usize, col: usize) -> Option<Node> {
        ensure_com();
        unsafe {
            let g = self.el.GetCurrentPatternAs::<IUIAutomationGridPattern>(UIA_GridPatternId).ok()?;
            g.GetItem(row as i32, col as i32).ok().map(UiaNode::node)
        }
    }

    fn grid_size(&self) -> Option<(usize, usize)> {
        ensure_com();
        unsafe {
            let g = self.el.GetCurrentPatternAs::<IUIAutomationGridPattern>(UIA_GridPatternId).ok()?;
            Some((g.CurrentRowCount().ok()?.max(0) as usize, g.CurrentColumnCount().ok()?.max(0) as usize))
        }
    }

    fn activate(&self) -> bool {
        ensure_com();
        unsafe {
            if let Ok(p) = self.el.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
                return p.Invoke().is_ok();
            }
            if let Ok(p) = self.el.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId) {
                return p.Toggle().is_ok();
            }
            if let Ok(p) = self.el.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId) {
                return p.Select().is_ok();
            }
            if let Ok(p) = self.el.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId) {
                let st = p.CurrentExpandCollapseState().unwrap_or_default();
                return if st == ExpandCollapseState_Collapsed { p.Expand().is_ok() } else { p.Collapse().is_ok() };
            }
            if let Ok(p) = self.el.GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(UIA_LegacyIAccessiblePatternId) {
                return p.DoDefaultAction().is_ok();
            }
        }
        false
    }

    fn actions(&self) -> Vec<(String, String)> {
        ensure_com();
        let mut v = vec![];
        unsafe {
            if self.el.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId).is_ok() {
                v.push(("invoke".to_string(), "press".to_string()));
            }
            if self.el.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId).is_ok() {
                v.push(("toggle".into(), "toggle".into()));
            }
            if let Ok(p) = self.el.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId) {
                let collapsed = p.CurrentExpandCollapseState().unwrap_or_default() == ExpandCollapseState_Collapsed;
                v.push(if collapsed { ("expand".into(), "expand".into()) } else { ("collapse".into(), "collapse".into()) });
            }
            if self.el.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId).is_ok() {
                v.push(("select".into(), "select".into()));
            }
            if let Ok(p) = self.el.GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(UIA_LegacyIAccessiblePatternId) {
                let d = p.CurrentDefaultAction().map(|b| b.to_string()).unwrap_or_default();
                if !d.is_empty() && !v.iter().any(|(_, l)| l.eq_ignore_ascii_case(&d)) {
                    v.push(("default".into(), d));
                }
            }
        }
        v
    }

    fn do_action(&self, id: &str) -> bool {
        ensure_com();
        unsafe {
            match id {
                "invoke" => self.el.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId).and_then(|p| p.Invoke()).is_ok(),
                "toggle" => self.el.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId).and_then(|p| p.Toggle()).is_ok(),
                "expand" => self.el.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId).and_then(|p| p.Expand()).is_ok(),
                "collapse" => self.el.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId).and_then(|p| p.Collapse()).is_ok(),
                "select" => self.select(),
                "default" => self.el.GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(UIA_LegacyIAccessiblePatternId).and_then(|p| p.DoDefaultAction()).is_ok(),
                _ => false,
            }
        }
    }

    fn select(&self) -> bool {
        ensure_com();
        unsafe { self.el.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId).and_then(|p| p.Select()).is_ok() }
    }

    fn scroll_page(&self, down: bool) -> bool {
        ensure_com();
        unsafe {
            let Ok(p) = self.el.GetCurrentPatternAs::<IUIAutomationScrollPattern>(UIA_ScrollPatternId) else { return false };
            let amount = if down { ScrollAmount_LargeIncrement } else { ScrollAmount_LargeDecrement };
            p.Scroll(ScrollAmount_NoAmount, amount).is_ok()
        }
    }

    fn set_focus(&self) -> bool {
        ensure_com();
        unsafe { self.el.SetFocus().is_ok() }
    }

    fn scroll_into_view(&self) -> bool {
        ensure_com();
        unsafe {
            self.el
                .GetCurrentPatternAs::<IUIAutomationScrollItemPattern>(UIA_ScrollItemPatternId)
                .and_then(|p| p.ScrollIntoView())
                .is_ok()
        }
    }

    fn app_name(&self) -> String {
        ensure_com();
        let pid = unsafe { self.el.CurrentProcessId().unwrap_or(0) } as u32;
        super::system::process_name(pid)
    }

    fn dev_info(&self) -> String {
        ensure_com();
        unsafe {
            format!(
                "UIA class: {}\nautomationId: {}\nframework: {}\npid: {}\n{:#?}",
                self.el.CurrentClassName().map(|b| b.to_string()).unwrap_or_default(),
                self.el.CurrentAutomationId().map(|b| b.to_string()).unwrap_or_default(),
                self.el.CurrentFrameworkId().map(|b| b.to_string()).unwrap_or_default(),
                self.el.CurrentProcessId().unwrap_or(0),
                self.info()
            )
        }
    }
}

// --- COM event handlers ---------------------------------------------------

#[implement(IUIAutomationFocusChangedEventHandler)]
struct FocusHandler {
    sink: Mutex<EventSink>,
    last: Arc<Mutex<Option<Node>>>,
}

impl IUIAutomationFocusChangedEventHandler_Impl for FocusHandler_Impl {
    fn HandleFocusChangedEvent(&self, sender: Ref<IUIAutomationElement>) -> windows::core::Result<()> {
        if let Some(el) = sender.as_ref() {
            let n = UiaNode::node(el.clone());
            *self.last.lock_ok() = Some(n.clone());
            let _ = self.sink.lock_ok().send(AppEvent::Focus(n));
        }
        Ok(())
    }
}

#[implement(IUIAutomationPropertyChangedEventHandler)]
struct PropertyHandler {
    sink: Mutex<EventSink>,
}

impl IUIAutomationPropertyChangedEventHandler_Impl for PropertyHandler_Impl {
    fn HandlePropertyChangedEvent(&self, sender: Ref<IUIAutomationElement>, propertyid: UIA_PROPERTY_ID, _new: &VARIANT) -> windows::core::Result<()> {
        if let Some(el) = sender.as_ref() {
            let n = UiaNode::node(el.clone());
            let ev = if propertyid == UIA_NamePropertyId {
                AppEvent::NameChanged(n)
            } else if propertyid == UIA_ValueValuePropertyId || propertyid == UIA_RangeValueValuePropertyId {
                AppEvent::ValueChanged(n)
            } else {
                AppEvent::StateChanged(n)
            };
            let _ = self.sink.lock_ok().send(ev);
        }
        Ok(())
    }
}

#[implement(IUIAutomationEventHandler)]
struct AutomationHandler {
    sink: Mutex<EventSink>,
}

impl IUIAutomationEventHandler_Impl for AutomationHandler_Impl {
    fn HandleAutomationEvent(&self, sender: Ref<IUIAutomationElement>, eventid: UIA_EVENT_ID) -> windows::core::Result<()> {
        if let Some(el) = sender.as_ref() {
            let n = UiaNode::node(el.clone());
            let ev = if eventid == UIA_Text_TextSelectionChangedEventId {
                AppEvent::CaretMoved(n)
            } else if eventid == UIA_AsyncContentLoadedEventId {
                AppEvent::TextChanged(n)
            } else if eventid == UIA_Text_TextChangedEventId {
                // Terminals (Windows Terminal, conhost) and editors.
                AppEvent::ValueChanged(n)
            } else if eventid == UIA_LiveRegionChangedEventId || eventid == UIA_SystemAlertEventId {
                let i = n.info();
                let t = if i.name.is_empty() { i.value } else { i.name };
                if t.is_empty() {
                    return Ok(());
                }
                AppEvent::Announcement(t, if eventid == UIA_SystemAlertEventId { Politeness::Assertive } else { Politeness::Polite })
            } else if eventid == UIA_SelectionItem_ElementSelectedEventId {
                AppEvent::SelectionChanged(n)
            } else if eventid == UIA_MenuOpenedEventId {
                AppEvent::MenuOpened(n)
            } else if eventid == UIA_MenuClosedEventId {
                AppEvent::MenuClosed
            } else {
                return Ok(());
            };
            let _ = self.sink.lock_ok().send(ev);
        }
        Ok(())
    }
}

#[implement(IUIAutomationNotificationEventHandler)]
struct NotificationHandler {
    sink: Mutex<EventSink>,
}

impl IUIAutomationNotificationEventHandler_Impl for NotificationHandler_Impl {
    fn HandleNotificationEvent(
        &self,
        _sender: Ref<IUIAutomationElement>,
        _kind: NotificationKind,
        processing: NotificationProcessing,
        display: &BSTR,
        _activity: &BSTR,
    ) -> windows::core::Result<()> {
        let text = display.to_string();
        if !text.is_empty() {
            let pol = if processing == NotificationProcessing_ImportantAll || processing == NotificationProcessing_ImportantMostRecent {
                Politeness::Assertive
            } else {
                Politeness::Polite
            };
            let _ = self.sink.lock_ok().send(AppEvent::Announcement(text, pol));
        }
        Ok(())
    }
}

/// Register all handlers. Handlers are called on UIA's MTA worker threads.
pub fn register(sink: EventSink, last_focus: Arc<Mutex<Option<Node>>>) -> Result<(), String> {
    ensure_com();
    let u = uia().ok_or("UI Automation is not available")?;
    unsafe {
        let focus: IUIAutomationFocusChangedEventHandler = FocusHandler { sink: Mutex::new(sink.clone()), last: last_focus }.into();
        u.auto.AddFocusChangedEventHandler(None, &focus).map_err(|e| e.to_string())?;
        let root = u.auto.GetRootElement().map_err(|e| e.to_string())?;
        let props: IUIAutomationPropertyChangedEventHandler = PropertyHandler { sink: Mutex::new(sink.clone()) }.into();
        let ids = [
            UIA_NamePropertyId,
            UIA_ValueValuePropertyId,
            UIA_RangeValueValuePropertyId,
            UIA_ToggleToggleStatePropertyId,
            UIA_ExpandCollapseExpandCollapseStatePropertyId,
            UIA_ValueIsReadOnlyPropertyId,
        ];
        let _ = u.auto.AddPropertyChangedEventHandlerNativeArray(&root, TreeScope_Subtree, None, &props, &ids);
        let auto_h: IUIAutomationEventHandler = AutomationHandler { sink: Mutex::new(sink.clone()) }.into();
        for ev in [
            UIA_AsyncContentLoadedEventId,
            UIA_Text_TextSelectionChangedEventId,
            UIA_Text_TextChangedEventId,
            UIA_LiveRegionChangedEventId,
            UIA_SystemAlertEventId,
            UIA_SelectionItem_ElementSelectedEventId,
            UIA_MenuOpenedEventId,
            UIA_MenuClosedEventId,
        ] {
            let _ = u.auto.AddAutomationEventHandler(ev, &root, TreeScope_Subtree, None, &auto_h);
        }
        if let Ok(a5) = u.auto.cast::<IUIAutomation5>() {
            let nh: IUIAutomationNotificationEventHandler = NotificationHandler { sink: Mutex::new(sink) }.into();
            let _ = a5.AddNotificationEventHandler(&root, TreeScope_Subtree, None, &nh);
        }
    }
    Ok(())
}
