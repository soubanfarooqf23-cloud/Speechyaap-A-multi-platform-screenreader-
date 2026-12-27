//! Speech text generation for objects (NVDA's `speech.getObjectSpeech`).

use super::symbols::{process, SymbolLevel};
use crate::model::{NodeInfo, Role, States};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Focus,
    Navigator,
    Query,
    /// Only the parts that changed (value/state change events).
    Change,
    /// Browse-mode line rendering.
    Browse,
}

#[derive(Debug, Clone)]
pub struct SpeechOptions {
    pub symbol_level: SymbolLevel,
    pub report_position: bool,
    pub report_description: bool,
    pub report_shortcut: bool,
}

impl Default for SpeechOptions {
    fn default() -> Self {
        SpeechOptions { symbol_level: SymbolLevel::Some, report_position: true, report_description: true, report_shortcut: true }
    }
}

fn role_text(info: &NodeInfo) -> String {
    let base = if info.role == Role::Unknown { info.role_text.to_lowercase() } else { info.role.label().to_string() };
    match (info.role, info.level) {
        (Role::Heading, Some(l)) => format!("heading level {l}"),
        _ => base,
    }
}

/// States worth announcing for this role. Negative forms ("not checked") are
/// only spoken for checkable controls, as in NVDA.
fn state_words(info: &NodeInfo) -> Vec<&'static str> {
    let s = info.states;
    let mut out = vec![];
    let checkable = matches!(info.role, Role::CheckBox | Role::CheckMenuItem | Role::Switch | Role::RadioButton | Role::RadioMenuItem)
        || (s.contains(States::CHECKABLE) && info.role != Role::ToggleButton);
    // A toggle button is pressed or not pressed, never "checked" as well.
    if checkable {
        if s.contains(States::HALF_CHECKED) {
            out.push("half checked");
        } else if info.role == Role::Switch {
            out.push(if s.contains(States::CHECKED) || s.contains(States::ON) { "on" } else { "off" });
        } else {
            out.push(if s.contains(States::CHECKED) { "checked" } else { "not checked" });
        }
    }
    if info.role == Role::ToggleButton {
        out.push(if s.contains(States::PRESSED) || s.contains(States::CHECKED) { "pressed" } else { "not pressed" });
    }
    for (st, label, _) in s.iter() {
        if label.is_empty() {
            continue;
        }
        let skip = matches!(st, States::FOCUSED | States::CHECKED | States::PRESSED | States::ON | States::HALF_CHECKED | States::EDITABLE)
            // "selected" is implied for focused list/tree items, as in NVDA.
            || (st == States::SELECTED && matches!(info.role, Role::ListItem | Role::TreeItem | Role::Tab | Role::MenuItem | Role::Cell | Role::Row))
            || (st == States::MULTILINE && info.role != Role::Edit)
            || (st == States::READ_ONLY && !info.role.is_editable_text())
            || (st == States::PROTECTED && info.role == Role::PasswordEdit)
            // Validity only means something on fields the user fills in;
            // some platforms report a default "not valid" on every object.
            || (st == States::INVALID && !(info.role.is_editable_text() || matches!(info.role, Role::ComboBox | Role::CheckBox | Role::RadioButton | Role::List | Role::SpinButton | Role::Slider) || info.states.contains(States::REQUIRED)))
            || (st == States::INVALID && info.role == Role::Document)
            // An empty required field is "invalid" before the user typed
            // anything; saying so on every visit is noise.
            || (st == States::INVALID && info.value.is_empty())
            || (st == States::HAS_POPUP && !matches!(info.role, Role::MenuItem | Role::CheckMenuItem | Role::RadioMenuItem))
            || (st == States::UNAVAILABLE && is_static(info.role));
        if !skip {
            out.push(label);
        }
    }
    out
}

fn is_static(r: Role) -> bool {
    matches!(r, Role::StaticText | Role::Label | Role::Paragraph | Role::Heading | Role::Image | Role::Group | Role::Pane | Role::Landmark | Role::List | Role::ListItem | Role::Cell | Role::Row | Role::Table | Role::Unknown)
}

pub fn speak_object(info: &NodeInfo, reason: Reason, opts: &SpeechOptions) -> String {
    let lvl = opts.symbol_level;
    let mut parts: Vec<String> = vec![];
    let push = |parts: &mut Vec<String>, s: String| {
        let t = s.trim().to_string();
        if !t.is_empty() && !parts.contains(&t) {
            parts.push(t);
        }
    };

    if reason == Reason::Change {
        if !info.value.is_empty() && info.role != Role::PasswordEdit {
            push(&mut parts, process(&info.value, lvl));
        }
        for w in state_words(info) {
            push(&mut parts, w.to_string());
        }
        return parts.join(", ");
    }

    let role = role_text(info);
    let is_text_like = matches!(info.role, Role::StaticText | Role::Label | Role::Paragraph);

    if reason == Reason::Browse && info.role == Role::Heading {
        push(&mut parts, role.clone());
        push(&mut parts, process(&info.name, lvl));
        return parts.join(", ");
    }

    if !info.name.is_empty() {
        push(&mut parts, process(&info.name, lvl));
    }
    if !role.is_empty() && !(is_text_like && reason == Reason::Browse) {
        push(&mut parts, role);
    }
    for w in state_words(info) {
        push(&mut parts, w.to_string());
    }
    let value_is_name = info.value == info.name;
    if !info.value.is_empty() && !value_is_name {
        if info.role == Role::PasswordEdit {
            let n = info.value.chars().count();
            push(&mut parts, format!("{n} characters hidden"));
        } else if !matches!(info.role, Role::CheckBox | Role::RadioButton | Role::Switch) {
            push(&mut parts, process(&info.value, lvl));
        }
    } else if info.value.is_empty() && !info.placeholder.is_empty() && info.role.is_editable_text() {
        push(&mut parts, process(&info.placeholder, lvl));
    } else if info.value.is_empty() && reason == Reason::Focus && matches!(info.role, Role::Edit | Role::PasswordEdit | Role::SearchField) {
        // NVDA reads the (empty) current line of a newly focused field.
        push(&mut parts, "blank".to_string());
    }
    if opts.report_description && !info.description.is_empty() && info.description != info.name {
        push(&mut parts, process(&info.description, lvl));
    }
    if opts.report_position {
        if let Some((i, n)) = info.position {
            if n > 0 {
                push(&mut parts, format!("{i} of {n}"));
            }
        }
        if let (Some(l), Role::TreeItem) = (info.level, info.role) {
            push(&mut parts, format!("level {l}"));
        }
    }
    if opts.report_shortcut && !info.shortcut.is_empty() && reason != Reason::Browse {
        push(&mut parts, info.shortcut.clone());
    }
    parts.join(", ")
}

/// `state_change` for an object of `role`: some platforms report a toggle
/// button's state as checked, which is still said as pressed.
pub fn state_change_for(role: Role, old: States, new: States) -> Option<String> {
    if role != Role::ToggleButton {
        return state_change(old, new);
    }
    let norm = |s: States| if s.contains(States::CHECKED) { let mut n = s; n.remove(States::CHECKED); n | States::PRESSED } else { s };
    state_change(norm(old), norm(new))
}

/// Text for a state-change event, e.g. a check box being toggled.
pub fn state_change(old: States, new: States) -> Option<String> {
    let mut out = vec![];
    for flag in [States::CHECKED, States::PRESSED, States::EXPANDED, States::COLLAPSED, States::SELECTED, States::UNAVAILABLE, States::BUSY, States::HALF_CHECKED] {
        let (on, off) = States::label_of(flag);
        let was = old.contains(flag);
        let is = new.contains(flag);
        if was != is {
            if is && !on.is_empty() {
                out.push(on);
            } else if !is && !off.is_empty() {
                out.push(off);
            }
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn o() -> SpeechOptions {
        SpeechOptions::default()
    }

    #[test]
    fn buttons_and_checkboxes() {
        assert_eq!(speak_object(&NodeInfo::new(Role::Button, "Save"), Reason::Focus, &o()), "Save, button");
        let cb = NodeInfo::new(Role::CheckBox, "Remember me");
        assert_eq!(speak_object(&cb, Reason::Focus, &o()), "Remember me, check box, not checked");
        let cb = cb.with_states(States::CHECKED | States::FOCUSED);
        assert_eq!(speak_object(&cb, Reason::Focus, &o()), "Remember me, check box, checked");
    }

    #[test]
    fn toggle_button_is_pressed_not_checked() {
        let off = NodeInfo::new(Role::ToggleButton, "Camera").with_states(States::CHECKABLE);
        let t = speak_object(&off, Reason::Focus, &o());
        assert!(t.contains("not pressed") && !t.contains("checked"), "{t}");
        let on = NodeInfo::new(Role::ToggleButton, "Camera").with_states(States::CHECKABLE | States::PRESSED);
        let t = speak_object(&on, Reason::Focus, &o());
        assert!(t.contains("pressed") && !t.contains("not pressed") && !t.contains("checked"), "{t}");
    }

    #[test]
    fn edits() {
        let mut e = NodeInfo::new(Role::Edit, "Email").with_states(States::REQUIRED);
        e.placeholder = "you@example.com".into();
        assert_eq!(speak_object(&e, Reason::Focus, &o()), "Email, edit, required, you at example.com");
        let p = NodeInfo::new(Role::PasswordEdit, "Password").with_value("hunter2");
        assert_eq!(speak_object(&p, Reason::Focus, &o()), "Password, protected edit, 7 characters hidden");
        let masked = NodeInfo::new(Role::PasswordEdit, "Password").with_value(crate::model::mask_secret("hunter2"));
        assert_eq!(speak_object(&masked, Reason::Focus, &o()), "Password, protected edit, 7 characters hidden");
    }

    #[test]
    fn position_and_headings() {
        let mut li = NodeInfo::new(Role::ListItem, "Apples");
        li.position = Some((2, 5));
        li.states = States::SELECTED;
        assert_eq!(speak_object(&li, Reason::Focus, &o()), "Apples, 2 of 5");
        let mut h = NodeInfo::new(Role::Heading, "Intro");
        h.level = Some(2);
        assert_eq!(speak_object(&h, Reason::Browse, &o()), "heading level 2, Intro");
        assert_eq!(speak_object(&h, Reason::Focus, &o()), "Intro, heading level 2");
    }

    #[test]
    fn unknown_role_uses_platform_text() {
        let mut n = NodeInfo::new(Role::Unknown, "Thing");
        n.role_text = "Disclosure Triangle".into();
        assert_eq!(speak_object(&n, Reason::Focus, &o()), "Thing, disclosure triangle");
    }

    #[test]
    fn invalid_only_on_fields() {
        let b = NodeInfo::new(Role::Button, "Save").with_states(States::INVALID);
        assert_eq!(speak_object(&b, Reason::Focus, &o()), "Save, button");
        let l = NodeInfo::new(Role::Link, "Home").with_states(States::INVALID);
        assert_eq!(speak_object(&l, Reason::Browse, &o()), "Home, link");
        let t = NodeInfo::new(Role::StaticText, "Hello").with_states(States::INVALID | States::UNAVAILABLE);
        assert_eq!(speak_object(&t, Reason::Browse, &o()), "Hello");
        let e = NodeInfo::new(Role::Edit, "Email").with_states(States::INVALID).with_value("x");
        assert_eq!(speak_object(&e, Reason::Focus, &o()), "Email, edit, invalid entry, x");
        let e = NodeInfo::new(Role::Edit, "Email").with_states(States::INVALID | States::REQUIRED);
        assert_eq!(speak_object(&e, Reason::Focus, &o()), "Email, edit, required, blank", "empty required field is not yet invalid");
        let c = NodeInfo::new(Role::ComboBox, "Plan").with_states(States::HAS_POPUP | States::COLLAPSED).with_value("Free");
        assert_eq!(speak_object(&c, Reason::Focus, &o()), "Plan, combo box, collapsed, Free");
        let e = NodeInfo::new(Role::Edit, "Name");
        assert_eq!(speak_object(&e, Reason::Focus, &o()), "Name, edit, blank");
        assert_eq!(speak_object(&e, Reason::Browse, &o()), "Name, edit");
    }

    #[test]
    fn toggle_button_checked_is_pressed() {
        let on = NodeInfo::new(Role::ToggleButton, "Mic").with_states(States::CHECKABLE | States::CHECKED);
        let t = speak_object(&on, Reason::Focus, &o());
        assert!(t.contains("pressed") && !t.contains("not pressed") && !t.contains("checked"), "{t}");
        assert_eq!(state_change_for(Role::ToggleButton, States::empty(), States::CHECKED).as_deref(), Some("pressed"));
        assert_eq!(state_change_for(Role::ToggleButton, States::CHECKED, States::empty()).as_deref(), Some("not pressed"));
        assert_eq!(state_change_for(Role::CheckBox, States::empty(), States::CHECKED).as_deref(), Some("checked"));
    }

    #[test]
    fn state_changes() {
        assert_eq!(state_change(States::empty(), States::CHECKED).as_deref(), Some("checked"));
        assert_eq!(state_change(States::CHECKED, States::empty()).as_deref(), Some("not checked"));
        assert_eq!(state_change(States::COLLAPSED, States::EXPANDED).as_deref(), Some("expanded"));
        assert_eq!(state_change(States::FOCUSED, States::empty()), None);
    }
}
