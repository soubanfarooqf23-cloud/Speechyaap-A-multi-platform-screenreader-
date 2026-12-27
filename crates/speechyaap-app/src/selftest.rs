//! `speechyaap --selftest`: drives the real App (event loop, commands, speech
//! manager, browse mode) against a simulated desktop, and checks every
//! utterance. Needs no OS permissions, so it runs on every platform and in CI.

use crate::app::App;
use speechyaap_core::config::Config;
use speechyaap_core::events::{AppEvent, Politeness};
use speechyaap_core::keymap::KeyMap;
use speechyaap_core::keys::{Gesture, Key, KeyEvent, Mods};
use speechyaap_core::model::{Accessible, Node, NodeInfo, Rect, Role, States, TextSnapshot};
use speechyaap_core::platform::{Battery, Earcon, Platform, SyntheticInput};
use speechyaap_core::router::{InputRouter, RouterConfig};
use speechyaap_core::speech::{SpeechManager, Synth};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

/// A mutable in-memory accessible object.
#[derive(Debug)]
pub struct TNode {
    id: u64,
    info: Mutex<NodeInfo>,
    text: Mutex<Option<TextSnapshot>>,
    kids: Mutex<Vec<Arc<TNode>>>,
    parent: Mutex<Weak<TNode>>,
    activated: Mutex<u32>,
    app: Mutex<String>,
}

impl TNode {
    fn new(id: u64, info: NodeInfo) -> Arc<TNode> {
        Arc::new(TNode { id, info: Mutex::new(info), text: Mutex::new(None), kids: Default::default(), parent: Default::default(), activated: Mutex::new(0), app: Default::default() })
    }
    fn add(self: &Arc<Self>, c: Arc<TNode>) -> Arc<TNode> {
        *c.parent.lock().unwrap() = Arc::downgrade(self);
        self.kids.lock().unwrap().push(c.clone());
        c
    }
    fn set_text(&self, text: &str, caret: usize) {
        *self.text.lock().unwrap() = Some(TextSnapshot { text: text.into(), caret, selection: (caret, caret) });
        self.info.lock().unwrap().value = text.into();
    }
    fn set_caret(&self, caret: usize, sel: (usize, usize)) {
        if let Some(t) = self.text.lock().unwrap().as_mut() {
            t.caret = caret;
            t.selection = sel;
        }
    }
}

impl Accessible for TNode {
    fn key(&self) -> u64 {
        self.id
    }
    fn info(&self) -> NodeInfo {
        self.info.lock().unwrap().clone()
    }
    fn parent(&self) -> Option<Node> {
        self.parent.lock().unwrap().upgrade().map(|p| p as Node)
    }
    fn children(&self) -> Vec<Node> {
        self.kids.lock().unwrap().iter().map(|c| c.clone() as Node).collect()
    }
    fn text(&self) -> Option<TextSnapshot> {
        self.text.lock().unwrap().clone()
    }
    fn activate(&self) -> bool {
        *self.activated.lock().unwrap() += 1;
        true
    }
    fn app_name(&self) -> String {
        self.app.lock().unwrap().clone()
    }
    fn set_focus(&self) -> bool {
        !self.info.lock().unwrap().states.contains(States::UNAVAILABLE)
    }
    fn set_caret(&self, offset: usize) -> bool {
        self.set_caret(offset, (offset, offset));
        true
    }
    fn selected_items(&self) -> Option<Vec<Node>> {
        let kids = self.kids.lock().unwrap();
        (self.info.lock().unwrap().role == Role::Tree || self.info.lock().unwrap().role == Role::List)
            .then(|| kids.iter().filter(|k| k.info.lock().unwrap().states.contains(States::SELECTED)).map(|k| k.clone() as Node).collect())
    }
}

struct FakePlatform {
    window: Mutex<Node>,
    next_window_on_key: Mutex<Option<(SyntheticInput, Node)>>,
    focus: Mutex<Option<Node>>,
    clipboard: Mutex<String>,
    injected: Mutex<Vec<SyntheticInput>>,
    sounds: Mutex<Vec<Earcon>>,
    magnified: Mutex<f64>,
}

impl Platform for FakePlatform {
    fn name(&self) -> &'static str {
        "simulated"
    }
    fn check_permissions(&self, _: bool) -> Result<(), String> {
        Ok(())
    }
    fn start_events(&self, _: speechyaap_core::events::EventSink) -> Result<(), String> {
        Ok(())
    }
    fn start_input(&self, _: Arc<InputRouter>) -> Result<(), String> {
        Ok(())
    }
    fn focused(&self) -> Option<Node> {
        self.focus.lock().unwrap().clone()
    }
    fn foreground_window(&self) -> Option<Node> {
        Some(self.window.lock().unwrap().clone())
    }
    fn foreground_app(&self) -> String {
        "Notes".into()
    }
    fn mouse_position(&self) -> Option<(f64, f64)> {
        Some((10.0, 10.0))
    }
    fn clipboard_text(&self) -> Option<String> {
        Some(self.clipboard.lock().unwrap().clone())
    }
    fn set_clipboard_text(&self, t: &str) -> bool {
        *self.clipboard.lock().unwrap() = t.into();
        true
    }
    fn battery(&self) -> Option<Battery> {
        Some(Battery { percent: Some(76), charging: false, on_ac: false, minutes_left: Some(185) })
    }
    fn inject(&self, i: &SyntheticInput) -> Result<(), String> {
        self.injected.lock().unwrap().push(i.clone());
        let mut next = self.next_window_on_key.lock().unwrap();
        if next.as_ref().is_some_and(|(key, _)| key == i) {
            *self.window.lock().unwrap() = next.take().unwrap().1;
        }
        Ok(())
    }
    fn screenshot_png(&self, _: Option<Rect>) -> Result<(Vec<u8>, Rect), String> {
        Err("no screen in the simulation".into())
    }
    fn ocr(&self, _: &[u8], _: Rect) -> Result<Vec<(String, Rect)>, String> {
        Ok(vec![])
    }
    fn screen_size(&self) -> Option<(f64, f64)> {
        Some((1600.0, 1000.0))
    }
    fn magnify(&self, level: f64, _c: (f64, f64), _f: speechyaap_core::platform::ColorFilter) -> Result<(), String> {
        *self.magnified.lock().unwrap() = level;
        Ok(())
    }
    fn play(&self, e: Earcon) {
        self.sounds.lock().unwrap().push(e);
    }
    fn current_folder(&self) -> Option<std::path::PathBuf> {
        let d = std::env::temp_dir().join(format!("speechyaap-selftest-folder-{}", std::process::id()));
        std::fs::create_dir_all(&d).ok()?;
        Some(d)
    }
}

/// Records every utterance and forwards it to a real synth when `audible`.
struct Tee {
    log: Arc<Mutex<Vec<String>>>,
    inner: Option<Box<dyn Synth>>,
}

impl Synth for Tee {
    fn name(&self) -> &str {
        "tee"
    }
    fn speak(&mut self, t: &str) {
        self.log.lock().unwrap().push(t.to_string());
        if let Some(s) = self.inner.as_mut() {
            s.speak(t)
        }
    }
    fn cancel(&mut self) {
        if let Some(s) = self.inner.as_mut() {
            s.cancel()
        }
    }
    fn is_speaking(&self) -> bool {
        self.inner.as_ref().is_some_and(|s| s.is_speaking())
    }
    fn voices(&self) -> Vec<speechyaap_core::speech::VoiceInfo> {
        self.inner.as_ref().map(|s| s.voices()).unwrap_or_default()
    }
    fn set_voice(&mut self, id: &str) -> bool {
        self.inner.as_mut().is_some_and(|s| s.set_voice(id))
    }
    fn voice(&self) -> String {
        self.inner.as_ref().map(|s| s.voice()).unwrap_or_else(|| "test".into())
    }
    fn set_rate(&mut self, r: u8) {
        if let Some(s) = self.inner.as_mut() {
            s.set_rate(r)
        }
    }
}

pub struct Report {
    pub passed: usize,
    pub failed: Vec<String>,
}

fn g(s: &str) -> Gesture {
    s.parse().unwrap()
}

pub fn run(audible: Option<Box<dyn Synth>>) -> Report {
    use speechyaap_core::commands::Command as C;
    let mut id = 0;
    let mut node = |role: Role, name: &str| {
        id += 1;
        TNode::new(id, NodeInfo::new(role, name))
    };
    // Simulated desktop: a notes window with a form and a web view.
    let window = node(Role::Window, "Shopping list");
    let form = window.add(node(Role::Group, "Account"));
    let edit = form.add(node(Role::Edit, "Notes"));
    edit.set_text("Milk and eggs\nBread, butter\nCoffee", 0);
    edit.info.lock().unwrap().states = States::MULTILINE | States::FOCUSED;
    let check = form.add(node(Role::CheckBox, "Remember me"));
    let button = form.add(node(Role::Button, "Save"));
    let status = window.add(node(Role::StatusBar, ""));
    status.add(node(Role::StaticText, "3 items saved"));
    let web = window.add(node(Role::WebArea, "Help page"));
    let mut h1 = NodeInfo::new(Role::Heading, "Getting started");
    h1.level = Some(1);
    web.add(TNode::new(900, h1));
    web.add(node(Role::StaticText, "Welcome to the shop."));
    let link = web.add(node(Role::Link, "Pricing"));
    link.info.lock().unwrap().url = "https://example.com/pricing".into();
    let mut h2 = NodeInfo::new(Role::Heading, "Contact");
    h2.level = Some(2);
    web.add(TNode::new(901, h2));
    web.add(node(Role::Button, "Send message"));
    let nav = web.add(node(Role::List, ""));
    for name in ["Home", "Shop", "Blog"] {
        let li = nav.add(node(Role::ListItem, ""));
        li.add(node(Role::Link, name));
    }
    let table = web.add(node(Role::Table, "Opening hours"));
    for cells in [["Day", "Hours"], ["Monday", "9 to 5"], ["Sunday", "closed"]] {
        let row = table.add(node(Role::Row, ""));
        for c in cells {
            let cell = row.add(node(Role::Cell, ""));
            cell.add(node(Role::StaticText, c));
        }
    }
    let email = web.add(node(Role::Edit, "Your email"));
    email.info.lock().unwrap().states = States::REQUIRED;
    // Some platforms flag everything "invalid" by default; must stay silent.
    let bogus = web.add(node(Role::Button, "Subscribe"));
    bogus.info.lock().unwrap().states = States::INVALID;
    web.add(node(Role::StaticText, "Thanks for visiting."));

    let platform = Arc::new(FakePlatform { window: Mutex::new(window.clone()), next_window_on_key: Mutex::new(None), focus: Mutex::new(None), clipboard: Mutex::new("copied text".into()), injected: Default::default(), sounds: Default::default(), magnified: Mutex::new(1.0) });
    let log = Arc::new(Mutex::new(vec![]));
    let speech = Arc::new(SpeechManager::new(Box::new(Tee { log: log.clone(), inner: audible })));
    let (tx, rx) = mpsc::channel();
    let router = Arc::new(InputRouter::new(KeyMap::defaults(), RouterConfig::default(), tx.clone()));
    let mut cfg = Config::default();
    cfg.speech.rate = 70;
    // The classic, manual modes first; automatic navigation is tested later.
    cfg.general.auto_explore = false;
    let tmp_cfg = std::env::temp_dir().join(format!("speechyaap-selftest-{}.toml", std::process::id()));
    let mut app = App::new(cfg, tmp_cfg.clone(), speech.clone(), platform.clone(), router.clone(), tx);

    let mut passed = 0;
    let mut failed = vec![];
    // Feed one event, drain follow-up events (browse builds etc.), then
    // return what was spoken.
    let step = |app: &mut App, ev: AppEvent| -> Vec<String> {
        log.lock().unwrap().clear();
        app.handle(ev);
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_millis(250) {
            match rx.recv_timeout(Duration::from_millis(40)) {
                Ok(AppEvent::KeyActivity) => {}
                Ok(e) => app.handle(e),
                Err(_) => {
                    if speech.is_idle() {
                        break;
                    }
                }
            }
        }
        speech.wait_idle(Duration::from_secs(20));
        log.lock().unwrap().clone()
    };
    // Like step, then runs the timers the event scheduled.
    let tstep = |app: &mut App, ev: AppEvent| -> Vec<String> {
        log.lock().unwrap().clear();
        app.handle(ev);
        // Then whatever the event scheduled (terminal settle timers).
        app.fire_timers();
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_millis(250) {
            match rx.recv_timeout(Duration::from_millis(40)) {
                Ok(AppEvent::KeyActivity) => {}
                Ok(e) => app.handle(e),
                Err(_) => {
                    if speech.is_idle() {
                        break;
                    }
                }
            }
        }
        speech.wait_idle(Duration::from_secs(20));
        log.lock().unwrap().clone()
    };
    let mut expect = |name: &str, said: Vec<String>, want: &dyn Fn(&str) -> bool| {
        let all = said.join(" | ");
        if said.iter().any(|s| want(s)) {
            println!("PASS  {name:<44} \"{all}\"");
            passed += 1;
        } else {
            println!("FAIL  {name:<44} \"{all}\"");
            failed.push(name.to_string());
        }
    };
    let cmd = |c: C, r: u32| AppEvent::Command { cmd: c, repeat: r };

    let s = step(&mut app, AppEvent::Foreground { window: Some(window.clone()), app: "Notes".into() });
    expect("app switch announces window and app", s, &|t| t == "Shopping list, Notes");

    *platform.focus.lock().unwrap() = Some(edit.clone());
    let s = step(&mut app, AppEvent::Focus(edit.clone()));
    expect("focus speaks container then field", s, &|t| t.starts_with("Account, grouping, Notes, edit, multi line"));

    let s = step(&mut app, AppEvent::TypedChar('M'));
    expect("typed character echo", s, &|t| t == "cap m");

    step(&mut app, AppEvent::KeyPassed(g("downArrow")));
    edit.set_caret(14, (14, 14));
    let s = step(&mut app, AppEvent::CaretMoved(edit.clone()));
    expect("down arrow reads the new line", s, &|t| t == "Bread, butter");

    step(&mut app, AppEvent::KeyPassed(g("rightArrow")));
    edit.set_caret(15, (15, 15));
    let s = step(&mut app, AppEvent::CaretMoved(edit.clone()));
    expect("right arrow reads the character", s, &|t| t == "r");

    step(&mut app, AppEvent::KeyPassed(g("alt+rightArrow")));
    edit.set_caret(21, (21, 21));
    let s = step(&mut app, AppEvent::CaretMoved(edit.clone()));
    expect("option+right reads the word", s, &|t| t == "butter");

    // macOS stops at the end of the word: read that word, not the space after it.
    step(&mut app, AppEvent::KeyPassed(g("alt+leftArrow")));
    edit.set_caret(14, (14, 14));
    step(&mut app, AppEvent::CaretMoved(edit.clone()));
    step(&mut app, AppEvent::KeyPassed(g("alt+rightArrow")));
    edit.set_caret(19, (19, 19));
    let s = step(&mut app, AppEvent::CaretMoved(edit.clone()));
    expect("option+right to a word end reads the word passed", s, &|t| t == "Bread");

    // Protected fields never leak their contents through caret or review paths.
    let secret = form.add(node(Role::PasswordEdit, "Password"));
    secret.info.lock().unwrap().states = States::PROTECTED | States::FOCUSED;
    secret.set_text("hunter2", 0);
    *platform.focus.lock().unwrap() = Some(secret.clone());
    let mut spoken = step(&mut app, AppEvent::Focus(secret.clone()));
    for (k, caret, sel) in [("rightArrow", 1, (1, 1)), ("leftArrow", 0, (0, 0)), ("shift+rightArrow", 1, (0, 1)), ("alt+rightArrow", 7, (7, 7)), ("downArrow", 7, (7, 7))] {
        step(&mut app, AppEvent::KeyPassed(g(k)));
        secret.set_caret(caret, sel);
        spoken.extend(step(&mut app, AppEvent::CaretMoved(secret.clone())));
    }
    spoken.extend(step(&mut app, AppEvent::ValueChanged(secret.clone())));
    spoken.extend(step(&mut app, cmd(C::CurrentLine, 0)));
    spoken.extend(step(&mut app, cmd(C::CurrentSelection, 0)));
    spoken.extend(step(&mut app, cmd(C::DevInfo, 0)));
    let clip = std::mem::replace(&mut *platform.clipboard.lock().unwrap(), "copied text".into());
    let all = format!("{} {clip}", spoken.join(" ")).to_lowercase();
    let leaked = all.contains("hunter2") || ["h", "u", "n", "t", "e", "r", "2"].iter().any(|c| spoken.iter().any(|u| u.to_lowercase() == *c || u.to_lowercase() == format!("{c} selected")));
    expect("password field: caret, selection, review and dev info never reveal the contents", vec![(!leaked).to_string()], &|t| t == "true");
    *platform.focus.lock().unwrap() = Some(edit.clone());
    step(&mut app, AppEvent::Focus(edit.clone()));
    edit.set_caret(21, (21, 21));
    step(&mut app, AppEvent::CaretMoved(edit.clone()));

    step(&mut app, AppEvent::KeyPassed(g("shift+rightArrow")));
    edit.set_caret(22, (21, 22));
    let s = step(&mut app, AppEvent::CaretMoved(edit.clone()));
    expect("shift+arrow announces selection", s, &|t| t == "comma selected" || t == "space selected" || t.ends_with("selected"));

    edit.set_caret(14, (14, 14));
    step(&mut app, AppEvent::KeyPassed(g("backspace")));
    edit.set_text("Milk and eggs\nread, butter\nCoffee", 14);
    let s = step(&mut app, AppEvent::ValueChanged(edit.clone()));
    expect("backspace speaks the deleted character", s, &|t| t == "cap b");

    let s = step(&mut app, cmd(C::CurrentLine, 0));
    expect("speechyaap+L reads current line", s, &|t| t == "read, butter");
    let s = step(&mut app, cmd(C::CurrentLine, 1));
    expect("speechyaap+L twice spells it", s, &|t| t.starts_with("r, e, a, d, comma"));
    let s = step(&mut app, cmd(C::CaretLocation, 0));
    expect("caret location", s, &|t| t == "line 2, column 1");

    let s = step(&mut app, cmd(C::DateTime, 0));
    expect("speechyaap+F12 time", s, &|t| t.ends_with("AM") || t.ends_with("PM"));
    let s = step(&mut app, cmd(C::DateTime, 1));
    expect("speechyaap+F12 twice date", s, &|t| t.contains(", 20"));
    let s = step(&mut app, cmd(C::Title, 0));
    expect("speechyaap+T title", s, &|t| t == "Shopping list");
    let s = step(&mut app, cmd(C::Battery, 0));
    expect("battery status", s, &|t| t == "76 percent, on battery, 3 hours 5 minutes remaining");
    let s = step(&mut app, cmd(C::Clipboard, 0));
    expect("clipboard text", s, &|t| t == "copied text");
    let s = step(&mut app, cmd(C::StatusBar, 0));
    expect("status bar", s, &|t| t == "3 items saved");

    *platform.focus.lock().unwrap() = Some(check.clone());
    let s = step(&mut app, AppEvent::Focus(check.clone()));
    expect("check box focus", s, &|t| t == "Remember me, check box, not checked");
    check.info.lock().unwrap().states = States::CHECKED | States::FOCUSED;
    let s = step(&mut app, AppEvent::StateChanged(check.clone()));
    expect("check box toggled", s, &|t| t == "checked");

    let s = step(&mut app, cmd(C::NavNext, 0));
    expect("object nav: next", s, &|t| t == "Save, button");
    let s = step(&mut app, cmd(C::Activate, 0));
    let pressed = *button.activated.lock().unwrap() == 1;
    expect("object nav: activate presses button", if pressed { vec!["pressed".into()] } else { s }, &|t| t == "pressed");
    let s = step(&mut app, cmd(C::NavParent, 0));
    expect("object nav: parent", s, &|t| t == "Account, grouping");
    let s = step(&mut app, cmd(C::NavFirstChild, 0));
    expect("object nav: first child", s, &|t| t.starts_with("Notes, edit"));
    // Flattened view (NVDA's speechyaap+shift+] / [): every control in reading
    // order, across containers, as on a macOS window with no Tab stops.
    let s = step(&mut app, cmd(C::NavNextInFlow, 0));
    expect("flattened nav: next object", s, &|t| t == "Remember me, check box, checked");
    let s = step(&mut app, cmd(C::NavNextInFlow, 0));
    expect("flattened nav: next again", s, &|t| t == "Save, button");
    let s = step(&mut app, cmd(C::NavPrevInFlow, 0));
    expect("flattened nav: previous", s, &|t| t == "Remember me, check box, checked");
    // Enter activates what Speechyaap just moved to (the app's focus is elsewhere).
    step(&mut app, cmd(C::NavNextInFlow, 0));
    let before = *button.activated.lock().unwrap();
    let swallowed = router.simulate(&g("enter")) == speechyaap_core::router::Decision::Swallow;
    step(&mut app, AppEvent::KeyActivity);
    let pressed = *button.activated.lock().unwrap() > before;
    expect("enter activates the object Speechyaap moved to", vec![(swallowed && pressed).to_string()], &|t| t == "true");
    let passes = router.simulate(&g("enter")) == speechyaap_core::router::Decision::Pass;
    expect("a second enter goes to the app again", vec![passes.to_string()], &|t| t == "true");
    step(&mut app, AppEvent::KeyActivity);
    step(&mut app, cmd(C::NavPrevInFlow, 0));
    let s = step(&mut app, AppEvent::FindText("saved".into()));
    expect("find outside browse mode moves the navigator", s, &|t| t == "3 items saved");
    let s = step(&mut app, cmd(C::FindNext, 0));
    expect("find next at the end says not found", s, &|t| t == "text \"saved\" not found");
    let s = step(&mut app, cmd(C::RepeatLast, 0));
    expect("repeat last spoken", s, &|t| t == "text \"saved\" not found");
    *platform.focus.lock().unwrap() = Some(edit.clone());
    let s = step(&mut app, cmd(C::NavToFocus, 0));
    expect("navigator back to focus", s, &|t| t.starts_with("Notes, edit"));
    *platform.focus.lock().unwrap() = Some(check.clone());

    let s = step(&mut app, cmd(C::ReviewCurrentLine, 0));
    expect("review cursor starts at the caret", s, &|t| t == "read, butter");
    let s = step(&mut app, cmd(C::ReviewTop, 0));
    expect("review cursor: top", s, &|t| t == "Milk and eggs");
    let s = step(&mut app, cmd(C::ReviewNextLine, 0));
    expect("review cursor: next line", s, &|t| t == "read, butter");
    let s = step(&mut app, cmd(C::ReviewNextWord, 0));
    expect("review cursor: next word", s, &|t| t == "comma");
    let s = step(&mut app, cmd(C::ReviewBottom, 0));
    expect("review cursor: bottom", s, &|t| t == "Coffee");
    let s = step(&mut app, cmd(C::ReviewCurrentChar, 1));
    expect("review char twice is phonetic", s, &|t| t == "cap charlie");

    // Use the same keyboard hook as the desktop backends. Deliver focus to
    // the field before draining BrowseReady to reproduce an autofocus race.
    use speechyaap_core::router::Decision;
    let routes = |key: &str, decision| router.simulate(&g(key)) == decision;
    *platform.focus.lock().unwrap() = Some(email.clone());
    app.handle(AppEvent::Focus(link.clone()));
    app.handle(AppEvent::TextChanged(web.clone()));
    step(&mut app, AppEvent::Focus(email.clone()));
    expect("autofocus keeps typed H after page load", vec![routes("h", Decision::Pass).to_string()], &|t| t == "true");
    step(&mut app, AppEvent::Focus(bogus.clone()));
    expect("page button restores reading shortcuts in a web view", vec![routes("h", Decision::Swallow).to_string()], &|t| t == "true");
    let toolbar = web.add(node(Role::Toolbar, "Actions"));
    let tool = toolbar.add(node(Role::Button, "Bold"));
    step(&mut app, AppEvent::Focus(tool.clone()));
    expect("toolbar button keeps reading mode (browse stays on)", vec![routes("rightArrow", Decision::Swallow).to_string()], &|t| t == "true");
    // Meet-style toggle in a toolbar: focus on it must not switch to focus mode.
    let mic = toolbar.add(node(Role::ToggleButton, "Turn off microphone"));
    mic.info.lock().unwrap().states = States::CHECKABLE | States::PRESSED;
    step(&mut app, AppEvent::Focus(mic.clone()));
    expect("toggle button in a toolbar keeps browse mode", vec![routes("h", Decision::Swallow).to_string()], &|t| t == "true");
    step(&mut app, AppEvent::Focus(bogus.clone()));
    step(&mut app, AppEvent::TextChanged(web.clone()));
    step(&mut app, cmd(C::BrowseTop, 0));
    for _ in 0..6 {
        let s = step(&mut app, cmd(C::NextButton, 0));
        if s.iter().any(|t| t.contains("microphone")) {
            break;
        }
    }
    // Its press is ignored: Speechyaap sends a real space key.
    *platform.focus.lock().unwrap() = Some(mic.clone());
    platform.injected.lock().unwrap().clear();
    step(&mut app, cmd(C::BrowseActivate, 0));
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_millis(2500) {
        if let Ok(e) = rx.recv_timeout(Duration::from_millis(50)) {
            let check = matches!(&e, AppEvent::ActivateCheck(n, _, _, 1) if n.key() == mic.key());
            app.handle(e);
            if check {
                break;
            }
        }
    }
    let sent = platform.injected.lock().unwrap().contains(&SyntheticInput::Key("space".into()));
    expect("activating an ignored toggle sends a real space key", vec![sent.to_string()], &|t| t == "true");
    // The page flips label and state together while focus is elsewhere: one utterance.
    step(&mut app, AppEvent::Focus(bogus.clone()));
    {
        let mut i = mic.info.lock().unwrap();
        i.name = "Turn on microphone".into();
        i.states.remove(States::PRESSED);
    }
    let s = step(&mut app, AppEvent::NameChanged(mic.clone()));
    expect("watched toggle: label and state in one utterance", s, &|t| t == "Turn on microphone, not pressed");
    let s = step(&mut app, AppEvent::StateChanged(mic.clone()));
    expect("watched toggle: second event stays silent", vec![s.len().to_string()], &|t| t == "0");
    // Double activation, flooding and per-node before-state.
    let cam = web.add(node(Role::ToggleButton, "Turn off camera"));
    cam.info.lock().unwrap().states = States::CHECKABLE | States::PRESSED;
    let send = web.add(node(Role::Button, "Submit form"));
    let vol = web.add(node(Role::Slider, "Volume"));
    vol.info.lock().unwrap().value = "10".into();
    step(&mut app, AppEvent::Focus(bogus.clone()));
    step(&mut app, AppEvent::TextChanged(web.clone()));
    let go_to = |app: &mut App, name: &str, c: C| {
        step(app, cmd(C::BrowseTop, 0));
        for _ in 0..12 {
            if step(app, cmd(c, 0)).iter().any(|t| t.contains(name)) {
                return true;
            }
        }
        false
    };
    // 1c: a pressed button that shows no change is never pressed twice.
    let found = go_to(&mut app, "Submit form", C::NextButton);
    platform.injected.lock().unwrap().clear();
    *platform.focus.lock().unwrap() = Some(send.clone());
    step(&mut app, cmd(C::BrowseActivate, 0));
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_millis(1200) {
        if let Ok(e) = rx.recv_timeout(Duration::from_millis(50)) {
            app.handle(e);
        }
    }
    let inj = platform.injected.lock().unwrap().len();
    expect("pressed button with no visible change gets no key or click", vec![format!("{} {} {}", found, *send.activated.lock().unwrap(), inj)], &|t| t == "true 1 0");
    // 1a: two quick toggle presses each keep their own before-state.
    let f1 = go_to(&mut app, "camera", C::NextButton);
    *platform.focus.lock().unwrap() = Some(cam.clone());
    step(&mut app, cmd(C::BrowseActivate, 0));
    mic.info.lock().unwrap().states.insert(States::PRESSED);
    let f2 = go_to(&mut app, "microphone", C::NextButton);
    platform.injected.lock().unwrap().clear();
    *platform.focus.lock().unwrap() = Some(mic.clone());
    step(&mut app, cmd(C::BrowseActivate, 0));
    cam.info.lock().unwrap().states.remove(States::PRESSED);
    mic.info.lock().unwrap().states.remove(States::PRESSED);
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_millis(1500) {
        if let Ok(e) = rx.recv_timeout(Duration::from_millis(50)) {
            app.handle(e);
        }
    }
    let inj = platform.injected.lock().unwrap().len();
    expect("two quick toggle presses keep their own before-state", vec![format!("{} {} {}", f1, f2, inj)], &|t| t == "true true 0");
    // 2: a watched slider ticking within a second is spoken once; a state change always.
    let fv = go_to(&mut app, "Volume", C::NextFormField);
    let mut spoken = 0;
    for v in ["11", "12", "13", "14", "15"] {
        vol.info.lock().unwrap().value = v.into();
        vol.info.lock().unwrap().name = format!("Volume {v}");
        spoken += step(&mut app, AppEvent::ValueChanged(vol.clone())).len();
    }
    expect("ticking watched slider is spoken once a second", vec![format!("{} {}", fv, spoken)], &|t| t == "true 1");
    vol.info.lock().unwrap().states.insert(States::UNAVAILABLE);
    let s = step(&mut app, AppEvent::StateChanged(vol.clone()));
    expect("state change on a watched slider is spoken at once", vec![s.len().to_string()], &|t| t == "1");
    for n in [&cam, &send, &vol] {
        web.kids.lock().unwrap().retain(|k| k.id != n.id);
    }
    step(&mut app, AppEvent::Focus(bogus.clone()));
    step(&mut app, AppEvent::TextChanged(web.clone()));
    // A progress bar of the foreground app, nobody's focus.
    let pb = web.add(node(Role::ProgressBar, "Download"));
    *pb.app.lock().unwrap() = "Notes".into();
    pb.info.lock().unwrap().value = "40".into();
    let s = step(&mut app, AppEvent::ValueChanged(pb.clone()));
    expect("background progress bar announced", s, &|t| t == "Download 40 percent");
    pb.info.lock().unwrap().value = "100".into();
    let s = step(&mut app, AppEvent::ValueChanged(pb.clone()));
    expect("background progress bar completion announced", s, &|t| t == "Download complete");
    web.kids.lock().unwrap().retain(|n| n.id != pb.id);
    let shell = window.add(node(Role::WebArea, "Settings"));
    let apply = shell.add(node(Role::Button, "Apply"));
    step(&mut app, AppEvent::Focus(apply.clone()));
    expect("controls-only web app gets letters, arrows and Escape",
        vec![(routes("h", Decision::Pass) && routes("rightArrow", Decision::Pass) && routes("escape", Decision::Pass)).to_string()],
        &|t| t == "true");
    step(&mut app, AppEvent::TextChanged(web.clone()));
    expect("background page load leaves application keys alone", vec![routes("h", Decision::Pass).to_string()], &|t| t == "true");
    shell.add(node(Role::StaticText, "Instructions for this setting"));
    step(&mut app, AppEvent::TextChanged(shell.clone()));
    expect("new document text enables browsing on refresh", vec![routes("h", Decision::Swallow).to_string()], &|t| t == "true");
    step(&mut app, AppEvent::Focus(email.clone()));
    email.info.lock().unwrap().states.insert(States::READ_ONLY);
    step(&mut app, AppEvent::StateChanged(email.clone()));
    expect("a field becoming read-only restores reading", vec![routes("h", Decision::Swallow).to_string()], &|t| t == "true");
    email.info.lock().unwrap().states.remove(States::READ_ONLY);
    step(&mut app, AppEvent::StateChanged(email.clone()));
    expect("a field becoming writable accepts typing", vec![routes("h", Decision::Pass).to_string()], &|t| t == "true");
    let document = window.add(node(Role::Document, "Letter"));
    document.info.lock().unwrap().states.insert(States::READ_ONLY);
    document.set_text("First line\nSecond line", 0);
    step(&mut app, AppEvent::Focus(document.clone()));
    let said = step(&mut app, cmd(C::BrowseNextLine, 0));
    expect("read-only native document exposes its text lines", said, &|t| t == "Second line");
    window.kids.lock().unwrap().retain(|n| n.id != document.id);
    step(&mut app, AppEvent::Focus(apply.clone()));
    app.cfg.general.browse_mode_auto = false;
    step(&mut app, AppEvent::TextChanged(shell.clone()));
    expect("auto browse disabled survives a buffer rebuild", vec![routes("h", Decision::Pass).to_string()], &|t| t == "true");
    app.cfg.general.browse_mode_auto = true;
    web.kids.lock().unwrap().retain(|n| n.id != toolbar.id);
    window.kids.lock().unwrap().retain(|n| n.id != shell.id);
    // Browse mode on a real browser page.
    step(&mut app, AppEvent::Foreground { window: Some(window.clone()), app: "Safari".into() });
    *platform.focus.lock().unwrap() = Some(button.clone());
    step(&mut app, AppEvent::Focus(button.clone()));
    *platform.focus.lock().unwrap() = Some(link.clone());
    let s = step(&mut app, AppEvent::Focus(link.clone()));
    expect("focus into page + buffer summary", s, &|t| t.contains("2 headings, 1 links") || t == "Pricing, link");
    let b = router.browse_mode.load(std::sync::atomic::Ordering::Relaxed);
    expect("browse mode switched on automatically", vec![b.to_string()], &|t| t == "true");
    let s = step(&mut app, cmd(C::NextHeading, 0));
    expect("quick nav H: next heading", s, &|t| t == "heading level 2, Contact");
    let s = step(&mut app, cmd(C::NextHeading, 0));
    expect("quick nav H at end", s, &|t| t == "no next heading");
    let s = step(&mut app, cmd(C::PrevHeading1, 0));
    expect("quick nav shift+1", s, &|t| t == "heading level 1, Getting started");
    let s = step(&mut app, cmd(C::BrowseNextLine, 0));
    expect("browse down arrow", s, &|t| t == "Welcome to the shop.");
    let s = step(&mut app, cmd(C::NextLink, 0));
    expect("quick nav K", s, &|t| t == "Pricing, link");
    let s = step(&mut app, cmd(C::LinkDestination, 0));
    expect("link destination", s, &|t| t == "https://example.com/pricing");
    let before = *link.activated.lock().unwrap();
    platform.injected.lock().unwrap().clear();
    step(&mut app, cmd(C::PrevLink, 0));
    step(&mut app, cmd(C::BrowseActivate, 0));
    // The link takes real focus and gets a real Enter key (what browsers
    // handle best); objects that cannot take focus are pressed instead.
    let entered = platform.injected.lock().unwrap().iter().any(|i| *i == SyntheticInput::Key("enter".into()));
    expect("enter on a link opens it", vec![(entered || *link.activated.lock().unwrap() > before).to_string()], &|t| t == "true");
    let duplicate = node(Role::Link, "Pricing");
    *platform.focus.lock().unwrap() = Some(duplicate);
    platform.injected.lock().unwrap().clear();
    let before = *link.activated.lock().unwrap();
    step(&mut app, cmd(C::BrowseActivate, 0));
    let correct_target = *link.activated.lock().unwrap() > before
        && !platform.injected.lock().unwrap().contains(&SyntheticInput::Key("enter".into()));
    expect("same-name links activate the selected object", vec![correct_target.to_string()], &|t| t == "true");
    // Text inside a link activates the link, not the text.
    let card = web.add(node(Role::Link, ""));
    card.add(node(Role::StaticText, "Card title"));
    *platform.focus.lock().unwrap() = None;
    let card_before = *card.activated.lock().unwrap();
    step(&mut app, cmd(C::BrowseRefresh, 0));
    let s = step(&mut app, cmd(C::BrowseBottom, 0));
    step(&mut app, cmd(C::BrowseActivate, 0));
    expect("text inside a link presses the link", if *card.activated.lock().unwrap() > card_before { s } else { vec![] }, &|t| t.contains("Card title"));
    web.kids.lock().unwrap().retain(|k| k.id != card.id);
    step(&mut app, cmd(C::BrowseRefresh, 0));
    *platform.focus.lock().unwrap() = Some(link.clone());
    let s = step(&mut app, cmd(C::NextButton, 0));
    expect("quick nav B", s, &|t| t == "Send message, button");
    // Pressing a button from browse mode: the focus it gets is not read again.
    platform.injected.lock().unwrap().clear();
    step(&mut app, cmd(C::BrowseActivate, 0));
    std::thread::sleep(Duration::from_millis(650));
    step(&mut app, AppEvent::KeyActivity);
    let sendbtn = web.kids.lock().unwrap().iter().find(|n| n.info().name == "Send message").cloned().unwrap();
    *platform.focus.lock().unwrap() = Some(sendbtn.clone());
    let s = step(&mut app, AppEvent::Focus(sendbtn.clone()));
    expect("browse activate: its own focus is not read again", vec![format!("[{}]", s.join(" "))], &|t| t == "[]");
    // A control in the buffer that is neither focus nor watched: its new name is read.
    let mute = web.add(node(Role::Button, "Mute"));
    step(&mut app, cmd(C::BrowseRefresh, 0));
    mute.info.lock().unwrap().name = "Unmute".into();
    step(&mut app, AppEvent::NameChanged(mute.clone()));
    let s = step(&mut app, cmd(C::BrowseBottom, 0));
    expect("browse buffer item picks up a new name", s, &|t| t.contains("Unmute"));
    web.kids.lock().unwrap().retain(|k| k.id != mute.id);
    step(&mut app, cmd(C::BrowseRefresh, 0));
    let s = step(&mut app, cmd(C::ToggleBrowseMode, 0));
    expect("speechyaap+space to focus mode", s, &|t| t == "focus mode");
    expect("explicit focus mode passes Escape to the app", vec![routes("escape", Decision::Pass).to_string()], &|t| t == "true");
    step(&mut app, AppEvent::KeyActivity);
    // Returning to browse mode resumes automatic switching on the next Tab.
    let s = step(&mut app, cmd(C::ToggleBrowseMode, 0));
    expect("speechyaap+space back to browse mode", s, &|t| t == "browse mode");
    step(&mut app, AppEvent::Focus(email.clone()));
    let on = router.browse_mode.load(std::sync::atomic::Ordering::Relaxed);
    expect("manual return to browsing lets the next field accept typing", vec![on.to_string()], &|t| t == "false");
    step(&mut app, AppEvent::Focus(bogus.clone()));
    step(&mut app, AppEvent::Focus(window.clone()));
    let on = router.browse_mode.load(std::sync::atomic::Ordering::Relaxed);
    expect("browse mode stays on when focus bounces to the window", vec![on.to_string()], &|t| t == "true");
    let s = step(&mut app, cmd(C::ToggleBrowseMode, 0));
    expect("speechyaap+space to focus mode again", s, &|t| t == "focus mode");

    let s = step(&mut app, AppEvent::Announcement("Download complete".into(), Politeness::Polite));
    expect("live region / notification", s, &|t| t == "Download complete");

    let s = step(&mut app, cmd(C::HistoryPrev, 0));
    expect("speech history: last message", s, &|t| t == "Download complete");
    let s = step(&mut app, cmd(C::HistoryPrev, 0));
    expect("speech history: earlier message", s, &|t| t == "focus mode");

    let s = step(&mut app, cmd(C::CycleSymbolLevel, 0));
    expect("punctuation level cycle", s, &|t| t == "symbol level most");
    let s = step(&mut app, cmd(C::SynthSettingInc, 0));
    expect("synth ring: rate up", s, &|t| t == "75");
    let s = step(&mut app, cmd(C::SynthSettingNext, 0));
    expect("synth ring: next setting", s, &|t| t == "pitch 50");
    let s = step(&mut app, cmd(C::InputHelp, 0));
    expect("input help toggle", s, &|t| t == "input help on");
    let s = step(&mut app, AppEvent::InputHelp { gesture: g("speechyaap+f12"), cmd: Some(C::DateTime) });
    expect("input help describes a key", s, &|t| t.starts_with("speechyaap f12: Reports the current time"));
    let s = step(&mut app, cmd(C::InputHelp, 0));
    expect("input help off", s, &|t| t == "input help off");
    let s = step(&mut app, cmd(C::SaveConfig, 0));
    expect("save configuration", s, &|t| t == "Configuration saved");
    let s = step(&mut app, cmd(C::AgentNextElement, 0));
    expect("agent without scene explains", s, &|t| t.starts_with("no scene"));

    // ---- Real keys through the keyboard router (as the OS hook sends them).
    let press = |r: &InputRouter, gs: &str| {
        let gest = g(gs);
        if gest.mods.has(Mods::SPEECHYAAP) {
            r.handle(KeyEvent { key: Key::CapsLock, down: true, mods: Mods::NONE, text: None, repeat: false });
        }
        let mods = gest.mods.without(Mods::SPEECHYAAP);
        let text = match gest.key {
            Key::Char(c) => Some(if mods.has(Mods::SHIFT) { c.to_ascii_uppercase() } else { c }),
            _ => None,
        };
        let d = r.handle(KeyEvent { key: gest.key, down: true, mods, text, repeat: false });
        r.handle(KeyEvent { key: gest.key, down: false, mods, text: None, repeat: false });
        if gest.mods.has(Mods::SPEECHYAAP) {
            r.handle(KeyEvent { key: Key::CapsLock, down: false, mods: Mods::NONE, text: None, repeat: false });
        }
        d
    };
    // Back to the page in browse mode.
    *platform.focus.lock().unwrap() = Some(link.clone());
    step(&mut app, cmd(C::ToggleBrowseMode, 0));
    step(&mut app, cmd(C::BrowseTop, 0));
    let swallowed = press(&router, "h") == speechyaap_core::router::Decision::Swallow;
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("key H is swallowed and jumps to a heading", if swallowed { s } else { vec![] }, &|t| t.starts_with("heading level"));
    let blocked = press(&router, "shift+w") == speechyaap_core::router::Decision::Swallow;
    expect("unbound letters never type into the page", vec![blocked.to_string()], &|t| t == "true");
    step(&mut app, cmd(C::BrowseTop, 0));
    press(&router, "l");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("L: list announced with its size", s, &|t| t == "list with 3 items, Home, link");
    press(&router, "downArrow");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("down arrow inside a list", s, &|t| t == "Shop, link");
    press(&router, ",");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("comma jumps past the list", s, &|t| t.starts_with("out of list, Opening hours, table with 3 rows and 2 columns"));
    press(&router, "control+alt+downArrow");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("table navigation: cell below", s, &|t| t == "row 2, column 1, Monday");
    press(&router, "control+alt+rightArrow");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("table navigation: next column", s, &|t| t == "column 2, 9 to 5");
    platform.sounds.lock().unwrap().clear();
    press(&router, "e");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("E: edit field, required", s, &|t| t == "out of table, Your email, edit, required");
    let tf = platform.sounds.lock().unwrap().contains(&Earcon::TextField);
    expect("text field sound on reaching an edit", vec![tf.to_string()], &|t| t == "true");
    email.info.lock().unwrap().states.insert(States::UNAVAILABLE);
    press(&router, "enter");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("a rejected focus request keeps the reader in browse mode", s, &|t| t.contains("did not accept focus"));
    email.info.lock().unwrap().states.remove(States::UNAVAILABLE);
    press(&router, "b");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("no bogus 'invalid entry' on a button", s, &|t| t == "Subscribe, button");
    press(&router, "rightArrow");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("right arrow reads by character in browse mode", s, &|t| t == "u");
    press(&router, "control+rightArrow");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("control+right reads the next word", s, &|t| t == "Thanks");

    press(&router, "speechyaap+shift+space");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("allow web application character shortcuts", s, &|t| t.starts_with("Letter navigation off"));
    let forwarded = router.simulate(&g("h")) == speechyaap_core::router::Decision::Pass;
    expect("web application receives H", vec![forwarded.to_string()], &|t| t == "true");
    let caught = router.simulate(&g("rightArrow")) == speechyaap_core::router::Decision::Swallow;
    expect("browse arrows still work with letter navigation off", vec![caught.to_string()], &|t| t == "true");
    step(&mut app, AppEvent::KeyActivity);
    press(&router, "speechyaap+shift+space");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("restore letter navigation", s, &|t| t == "Letter navigation on");

    // Elements list (speechyaap+F7), fully keyboard driven.
    press(&router, "speechyaap+f7");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("elements list opens on links", s, &|t| t.contains("Links, 4 items. Pricing, link, 1 of 4"));
    press(&router, "rightArrow");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("elements list: right arrow shows headings", s, &|t| t == "Headings, 2 items. Getting started, level 1, 1 of 2");
    press(&router, "c");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("elements list: type to find", s, &|t| t == "Contact, level 2, 2 of 2");
    press(&router, "enter");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("elements list: enter moves there", s, &|t| t == "heading level 2, Contact");
    expect("keyboard released after the list closes", vec![router.capture.load(std::sync::atomic::Ordering::SeqCst).to_string()], &|t| t == "false");

    // Escape leaves an automatically focused field.
    step(&mut app, AppEvent::Focus(email.clone()));
    press(&router, "escape");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("escape returns to browse mode", s, &|t| t == "reading");

    let native_menu = node(Role::Menu, "View");
    let s = step(&mut app, AppEvent::MenuOpened(native_menu));
    expect("native menu is announced over a page", s, &|t| t == "View menu");
    expect("native menu receives arrows Return and Escape",
        vec![(routes("downArrow", Decision::Pass) && routes("enter", Decision::Pass) && routes("escape", Decision::Pass)).to_string()], &|t| t == "true");
    step(&mut app, AppEvent::MenuClosed);

    // The Speechyaap menu (speechyaap+N).
    platform.sounds.lock().unwrap().clear();
    press(&router, "speechyaap+n");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("menu opens", s, &|t| t == "Speechyaap menu, Settings, submenu, 1 of 8");
    expect("menu open sound", vec![platform.sounds.lock().unwrap().contains(&Earcon::MenuOpen).to_string()], &|t| t == "true");
    let typed = press(&router, "downArrow") == speechyaap_core::router::Decision::Swallow;
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("menu: down arrow", if typed { s } else { vec![] }, &|t| t == "Tools, submenu, 2 of 8");
    press(&router, "upArrow");
    step(&mut app, AppEvent::KeyActivity);
    press(&router, "enter");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("menu: open Settings", s, &|t| t == "Settings, Speech, submenu, 1 of 9");
    press(&router, "rightArrow");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("menu: open Speech", s, &|t| t.starts_with("Speech, Synthesizer, combo box"));
    press(&router, "r");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("menu: first letter jumps", s, &|t| t == "Rate, slider, 75, 3 of 11");
    press(&router, "rightArrow");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("menu: slider up", s, &|t| t == "80");
    expect("menu: rate applied live", vec![app.cfg.speech.rate.to_string()], &|t| t == "80");
    press(&router, "escape");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("menu: escape goes back a level", s, &|t| t == "Speech, submenu, 1 of 9");
    press(&router, "k");
    press(&router, "enter");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("menu: Keyboard submenu", s, &|t| t == "Keyboard, Speak typed characters, check box, checked, 1 of 6");
    press(&router, "space");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("menu: toggle a setting", s, &|t| t == "not checked");
    expect("menu: setting applied", vec![app.cfg.keyboard.speak_typed_chars.to_string()], &|t| t == "false");
    press(&router, "space");
    step(&mut app, AppEvent::KeyActivity);
    press(&router, "escape");
    press(&router, "escape");
    press(&router, "h");
    press(&router, "enter");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("menu: Help submenu", s, &|t| t == "Help, Commands quick reference, 1 of 3");
    press(&router, "enter");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("quick reference opens as a document", s, &|t| t.starts_with("Speechyaap commands quick reference, document"));
    press(&router, "h");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("quick reference: H moves by section", s, &|t| t.starts_with("heading level 2,"));
    press(&router, "escape");
    step(&mut app, AppEvent::KeyActivity);
    let restored = app_browse_title(&app);
    expect("closing the document restores the page", vec![restored], &|t| t == "Help page");
    expect("keyboard released after the menu", vec![router.capture.load(std::sync::atomic::Ordering::SeqCst).to_string()], &|t| t == "false");

    // ---- Explore mode: any app window read like a page (speechyaap+space).
    step(&mut app, AppEvent::Foreground { window: Some(window.clone()), app: "Notes".into() });
    *platform.focus.lock().unwrap() = Some(check.clone());
    step(&mut app, AppEvent::Focus(check.clone()));
    press(&router, "speechyaap+space");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("speechyaap+space explores any app window", s.clone(), &|t| t == "explore mode, Shopping list");
    expect("explore mode reads the window's first item", s, &|t| t.contains(" items. "));
    press(&router, "b");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("explore: B finds buttons in any app", s, &|t| t.contains("Save, button"));
    // Apps like WhatsApp keep their own focus in a message box: explore mode
    // must stay in browse mode, so keys keep exploring instead of typing.
    step(&mut app, AppEvent::Focus(edit.clone()));
    let still = router.browse_mode.load(std::sync::atomic::Ordering::Relaxed);
    let typed = press(&router, "d") == speechyaap_core::router::Decision::Pass;
    step(&mut app, AppEvent::KeyActivity);
    expect("explore: app focus in a text box does not leave browse mode", vec![(still && !typed).to_string()], &|t| t == "true");
    let s = { press(&router, "tab"); step(&mut app, AppEvent::KeyActivity) };
    expect("explore: tab moves to the next control", s, &|t| t.contains("check box") || t.contains("button") || t.contains("edit") || t.contains("link"));
    step(&mut app, cmd(C::BrowseTop, 0));
    step(&mut app, cmd(C::NextButton, 0));
    let before = *button.activated.lock().unwrap();
    press(&router, "enter");
    step(&mut app, AppEvent::KeyActivity);
    expect("explore: enter presses it", vec![(*button.activated.lock().unwrap() > before).to_string()], &|t| t == "true");
    press(&router, "speechyaap+space");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("speechyaap+space leaves explore mode", s, &|t| t == "explore mode off");

    // ---- Automatic navigation (the default): no modes to manage.
    use std::sync::atomic::Ordering as O;
    app.cfg.general.auto_explore = true;
    let notes = node(Role::Window, "Chat");
    let chats = notes.add(node(Role::StaticText, "Ann: see you at 5"));
    let field = notes.add(node(Role::Edit, "Type a message"));
    field.set_text("", 0);
    let mic = notes.add(node(Role::Button, "Voice message"));
    mic.info.lock().unwrap().bounds = Some(speechyaap_core::model::Rect { x: 100.0, y: 200.0, w: 20.0, h: 20.0 });
    let history = notes.add(node(Role::List, "Messages"));
    for text in ["hello", "are you coming", "see you at 5"] {
        history.add(node(Role::ListItem, "")).add(node(Role::StaticText, text));
    }
    let _ = chats;
    *platform.window.lock().unwrap() = notes.clone();
    *platform.focus.lock().unwrap() = None;
    step(&mut app, AppEvent::Foreground { window: Some(notes.clone()), app: "WhatsApp".into() });
    expect("auto: a window with nothing focused reads with arrows", vec![(router.browse_mode.load(O::Relaxed) && router.exploring.load(O::Relaxed)).to_string()], &|t| t == "true");
    step(&mut app, cmd(C::BrowseTop, 0));
    let s = { press(&router, "downArrow"); step(&mut app, AppEvent::KeyActivity) };
    expect("auto: down arrow reaches the message box", s, &|t| t.contains("Type a message"));
    expect("auto: arrows only read the box (no focus, no popups)", vec![router.browse_mode.load(O::Relaxed).to_string()], &|t| t == "true");
    platform.injected.lock().unwrap().clear();
    let swallowed = press(&router, "h") == Decision::Swallow;
    step(&mut app, AppEvent::KeyActivity);
    let typed = platform.injected.lock().unwrap().iter().any(|i| *i == SyntheticInput::Type("h".into()));
    expect("auto: typing on the box types into it, no mode switch", vec![(swallowed && typed && !router.browse_mode.load(O::Relaxed)).to_string()], &|t| t == "true");
    let passes = press(&router, "i") == Decision::Pass;
    expect("auto: the rest of the typing goes straight to the app", vec![passes.to_string()], &|t| t == "true");
    step(&mut app, AppEvent::Focus(field.clone()));
    // Typing then deleting: the deleted character is spoken.
    field.set_text("hi", 2);
    step(&mut app, AppEvent::CaretMoved(field.clone()));
    press(&router, "backspace");
    step(&mut app, AppEvent::KeyActivity);
    field.set_text("h", 1);
    let s = step(&mut app, AppEvent::CaretMoved(field.clone()));
    expect("backspace speaks the deleted character (caret event)", s, &|t| t == "i");
    press(&router, "backspace");
    field.set_text("", 0);
    let s = step(&mut app, AppEvent::ValueChanged(field.clone()));
    expect("backspace speaks the deleted character (value event)", s, &|t| t == "h");
    field.set_text("hello world", 11);
    step(&mut app, AppEvent::CaretMoved(field.clone()));
    press(&router, "alt+backspace");
    field.set_text("hello ", 6);
    log.lock().unwrap().clear();
    app.fire_timers();
    speech.wait_idle(Duration::from_secs(5));
    let s = log.lock().unwrap().clone();
    expect("word delete with no app event is still spoken", s, &|t| t == "world");
    // Down where the caret cannot move leaves the box and keeps reading.
    field.set_text("", 0);
    step(&mut app, AppEvent::CaretMoved(field.clone()));
    let went = press(&router, "downArrow") == Decision::Pass;
    step(&mut app, AppEvent::KeyActivity);
    log.lock().unwrap().clear();
    app.fire_timers();
    speech.wait_idle(Duration::from_secs(5));
    let s = log.lock().unwrap().clone();
    expect("auto: down at the end of the box moves on", if went { s } else { vec![] }, &|t| t.contains("Voice message"));
    expect("auto: arrows read again after leaving", vec![router.browse_mode.load(O::Relaxed).to_string()], &|t| t == "true");
    // Enter on a button that ignores the accessibility press: Speechyaap clicks it.
    platform.injected.lock().unwrap().clear();
    press(&router, "enter");
    step(&mut app, AppEvent::KeyActivity);
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_millis(2500) {
        if let Ok(e) = rx.recv_timeout(Duration::from_millis(50)) {
            let check = matches!(&e, AppEvent::ActivateCheck(n, ..) if n.key() == mic.key());
            app.handle(e);
            if check {
                break;
            }
        }
    }
    let clicked = platform.injected.lock().unwrap().iter().any(|i| matches!(i, SyntheticInput::Click { .. }));
    expect("auto: enter on an ignored button clicks it", vec![format!("{} {}", *mic.activated.lock().unwrap() >= 1, clicked)], &|t| t == "true true");
    // Z: the newest message; shift+Z: the oldest.
    router.browse_mode.store(true, O::Relaxed);
    let s = { press(&router, "z"); step(&mut app, AppEvent::KeyActivity) };
    expect("Z reads the newest message", s, &|t| t.contains("see you at 5"));
    let s = { press(&router, "shift+z"); step(&mut app, AppEvent::KeyActivity) };
    expect("shift+Z reads the oldest message", s, &|t| t.contains("hello"));
    // CapsLock+W from anywhere: straight to the message box, ready to type.
    step(&mut app, cmd(C::BrowseTop, 0));
    let s = { press(&router, "speechyaap+w"); step(&mut app, AppEvent::KeyActivity) };
    expect("speechyaap+w goes to the message box to type", if router.browse_mode.load(O::Relaxed) { vec![] } else { s }, &|t| t.contains("Type a message"));
    router.browse_mode.store(true, O::Relaxed);
    // The app moving focus into the box itself (opening a chat) hands it the keys.
    step(&mut app, AppEvent::Focus(mic.clone()));
    step(&mut app, AppEvent::Focus(field.clone()));
    expect("auto: app focus in a text box takes typing", vec![(press(&router, "k") == Decision::Pass).to_string()], &|t| t == "true");
    app.cfg.general.auto_explore = false;
    *platform.window.lock().unwrap() = window.clone();

    // ---- A file manager (Finder / File Explorer / Files): universal keys.
    let finder = node(Role::Window, "Documents");
    *platform.window.lock().unwrap() = finder.clone();
    let sidebar = finder.add(node(Role::Tree, "Sidebar"));
    let tool = finder.add(node(Role::Toolbar, "Toolbar")).add(node(Role::Button, "Share"));
    let files = finder.add(node(Role::Tree, "Files"));
    for name in ["Budget.xlsx", "Photos", "Report.pdf"] {
        let row = files.add(node(Role::TreeItem, ""));
        row.add(node(Role::Cell, name));
    }
    let rows: Vec<Arc<TNode>> = files.kids.lock().unwrap().clone();
    // Finder on macOS 26+ names rows by their other columns, not the file name.
    rows[0].info.lock().unwrap().name = "Today at 9:41 AM, 2 KB, Spreadsheet".into();
    step(&mut app, AppEvent::Foreground { window: Some(finder.clone()), app: "Finder".into() });
    *platform.focus.lock().unwrap() = Some(tool.clone());
    step(&mut app, AppEvent::Focus(tool));
    expect("Finder toolbar keeps Return", vec![routes("enter", Decision::Pass).to_string()], &|t| t == "true");
    step(&mut app, AppEvent::Focus(sidebar));
    expect("Finder sidebar keeps Backspace", vec![routes("backspace", Decision::Pass).to_string()], &|t| t == "true");
    *platform.focus.lock().unwrap() = Some(files.clone());
    press(&router, "speechyaap+f6");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("jump from sidebar to files excludes the sidebar", s, &|t| t.ends_with("3 items"));
    rows[0].info.lock().unwrap().states = States::SELECTED;
    let s = step(&mut app, AppEvent::SelectionChanged(files.clone()));
    expect("file list: moving reads the file name and position", s, &|t| t == "Budget.xlsx, 1 of 3");
    // Bind first: a guard inside the call would stay locked while focus walks the row.
    let cell = rows[0].kids.lock().unwrap()[0].clone();
    step(&mut app, AppEvent::Focus(cell));
    rows[2].info.lock().unwrap().states = States::SELECTED;
    let s = step(&mut app, AppEvent::SelectionChanged(rows[2].clone()));
    expect("file list: shift+arrow extends and counts the selection", s, &|t| t == "Report.pdf, 2 items selected");
    platform.injected.lock().unwrap().clear();
    let sw = press(&router, "control+c") == speechyaap_core::router::Decision::Swallow;
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("file list: control+c copies and says what", if sw { s } else { vec![] }, &|t| t == "2 items copied");
    let sent = format!("{:?}", platform.injected.lock().unwrap());
    let want = speechyaap_app_native(C::FileCopy);
    expect("file list: the system's own copy shortcut is sent", vec![sent.clone()], &|t| t.contains(&want));
    press(&router, "delete");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("file list: delete moves to the trash", s, &|t| t == "2 items moved to the trash");
    rows[2].info.lock().unwrap().states = States::empty();
    platform.injected.lock().unwrap().clear();
    press(&router, "enter");
    step(&mut app, AppEvent::KeyActivity);
    let sent = format!("{:?}", platform.injected.lock().unwrap());
    let want = speechyaap_app_native(C::FileOpen);
    expect("file list: enter opens (system shortcut sent)", vec![sent], &|t| t.contains(&want));
    press(&router, "speechyaap+alt+w");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("file list: where am I", s, &|t| t.ends_with("3 items, Budget.xlsx selected"));
    press(&router, "speechyaap+alt+n");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("file list: new text file", s, &|t| t.starts_with("created untitled"));
    press(&router, "control+shift+n");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("file list: new folder", s, &|t| t.starts_with("new folder"));
    // Typing a letter still goes to the file manager (type-ahead search).
    let passes = press(&router, "p") == speechyaap_core::router::Decision::Pass;
    expect("file list: letters pass through for type-ahead", vec![passes.to_string()], &|t| t == "true");
    // Some AX views omit selection notifications. The native key changes the
    // selected row first, then the delayed check reads the resulting selection.
    rows[0].info.lock().unwrap().states = States::empty();
    rows[1].info.lock().unwrap().states = States::SELECTED;
    step(&mut app, AppEvent::KeyPassed(g("downArrow")));
    log.lock().unwrap().clear();
    app.check_keyboard_selection();
    speech.wait_idle(Duration::from_secs(5));
    expect("arrow reads a folder without a selection notification", log.lock().unwrap().clone(), &|t| t.contains("Photos") && t.contains("2 of 3"));
    let subfolder = node(Role::Window, "Photos");
    let contents = subfolder.add(node(Role::Tree, "Files"));
    let photo = contents.add(node(Role::TreeItem, ""));
    photo.add(node(Role::Cell, "June, family.jpg"));
    photo.info.lock().unwrap().states = States::SELECTED;
    *platform.next_window_on_key.lock().unwrap() = Some((SyntheticInput::Key(speechyaap_app_native(C::FileOpen)), subfolder.clone()));
    press(&router, "enter");
    step(&mut app, AppEvent::KeyActivity);
    step(&mut app, AppEvent::Foreground { window: Some(subfolder.clone()), app: "Finder".into() });
    *platform.focus.lock().unwrap() = Some(contents.clone());
    // The delayed check can fire while focus is still settling: accept either step.
    let mut s = step(&mut app, AppEvent::Focus(contents.clone()));
    s.extend(step(&mut app, cmd(C::FileWhere, 1000)));
    expect("immediate folder change announces destination and selection", s, &|t| t == "Photos, 1 item, June, family.jpg selected");
    *platform.next_window_on_key.lock().unwrap() = Some((SyntheticInput::Key(speechyaap_app_native(C::FileParent)), finder.clone()));
    press(&router, "backspace");
    step(&mut app, AppEvent::KeyActivity);
    step(&mut app, AppEvent::Foreground { window: Some(finder.clone()), app: "Finder".into() });
    *platform.focus.lock().unwrap() = Some(files.clone());
    // As above: the automatic announcement may come with the focus step.
    let mut s = step(&mut app, AppEvent::Focus(files.clone()));
    s.extend(step(&mut app, cmd(C::FileWhere, 1000)));
    expect("parent folder announces the folder just left", s, &|t| t.ends_with("3 items, Photos selected"));
    let rename = rows[1].add(node(Role::Edit, "Name"));
    step(&mut app, AppEvent::Focus(rename));
    expect("Return confirms an inline rename", vec![routes("enter", Decision::Pass).to_string()], &|t| t == "true");
    *platform.window.lock().unwrap() = window.clone();
    // Back to the notes app: the file keys are not active there.
    step(&mut app, AppEvent::Foreground { window: Some(window.clone()), app: "Notes".into() });
    *platform.focus.lock().unwrap() = Some(edit.clone());
    step(&mut app, AppEvent::Focus(edit.clone()));
    let passes = press(&router, "enter") == speechyaap_core::router::Decision::Pass;
    expect("outside file managers enter goes to the app", vec![passes.to_string()], &|t| t == "true");
    edit.set_text("Milk and eggs", 0);
    edit.set_caret(4, (0, 4));
    step(&mut app, AppEvent::CaretMoved(edit.clone()));
    let primary = if cfg!(target_os = "macos") { "command+c" } else { "control+c" };
    let s = step(&mut app, AppEvent::KeyPassed(g(primary)));
    expect("text: copy announces the copied text", s, &|t| t == "copied, Milk");
    let s = step(&mut app, AppEvent::KeyPassed(g(if cfg!(target_os = "macos") { "command+z" } else { "control+z" })));
    expect("text: undo is announced", s, &|t| t == "undo");
    let _ = std::fs::remove_dir_all(platform.current_folder().unwrap());

    // Dialogs read their prompt (NVDA's getDialogText): Windows Run dialog.
    let run = node(Role::Dialog, "Run");
    run.add(node(Role::StaticText, "Type the name of a program, folder, document, or Internet resource, and Windows will open it for you."));
    run.add(node(Role::StaticText, "Open:"));
    let open = run.add(node(Role::ComboBox, "Open:"));
    open.info.lock().unwrap().value = "notepad".into();
    run.add(node(Role::Button, "OK"));
    let s = step(&mut app, AppEvent::Foreground { window: Some(run.clone()), app: "explorer".into() });
    expect("dialog title and prompt text", s, &|t| t.starts_with("Run dialog, Type the name of a program") && !t.contains("Open:"));
    *platform.focus.lock().unwrap() = Some(open.clone());
    let s = step(&mut app, AppEvent::Focus(open.clone()));
    expect("dialog field: no repeated dialog, no bogus 0", s, &|t| t.starts_with("Open") && t.ends_with("combo box, notepad") && !t.contains("dialog") && !t.contains(" 0"));

    // Sleep mode: silent for this app, keys pass, the toggle still works.
    let s = step(&mut app, cmd(C::SleepMode, 0));
    expect("sleep mode on", s, &|t| t == "sleep mode on");
    let s = step(&mut app, AppEvent::Focus(button.clone()));
    expect("sleep mode is silent", vec![s.is_empty().to_string()], &|t| t == "true");
    let passes = press(&router, "speechyaap+t") == speechyaap_core::router::Decision::Swallow && press(&router, "h") == speechyaap_core::router::Decision::Pass;
    expect("sleep mode passes keys", vec![passes.to_string()], &|t| t == "true");
    let s = step(&mut app, cmd(C::SleepMode, 0));
    expect("sleep mode off", s, &|t| t == "sleep mode off");

    // ---- Tables under the focus (Excel, file lists, data grids).
    step(&mut app, AppEvent::Foreground { window: Some(window.clone()), app: "Numbers".into() });
    let sheet = window.add(node(Role::Table, "Sales"));
    let mut cells = vec![];
    for (ri, row) in [["Month", "Total"], ["Jan", "10"], ["Feb", "20"]].iter().enumerate() {
        let r = sheet.add(node(Role::Row, ""));
        for v in row {
            cells.push(r.add(node(if ri == 0 { Role::ColumnHeader } else { Role::Cell }, v)));
        }
    }
    *platform.focus.lock().unwrap() = Some(cells[2].clone());
    step(&mut app, AppEvent::Focus(cells[2].clone()));
    let mapped = press(&router, "control+alt+rightArrow") == speechyaap_core::router::Decision::Swallow;
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("table: control+option+right moves to the next cell", if mapped { s } else { vec![] }, &|t| t == "Total, column 2, 10");
    let s = step(&mut app, cmd(C::CellDown, 0));
    expect("table: next row", s, &|t| t == "row 3, 20");
    let s = step(&mut app, cmd(C::CellDown, 0));
    expect("table: edge of table", s, &|t| t == "edge of table");
    let s = step(&mut app, cmd(C::SetRowHeaders, 0));
    expect("table: set row headers", s, &|t| t == "column 2 set as the start of row headers");
    step(&mut app, cmd(C::SetRowHeaders, 1));
    let s = step(&mut app, cmd(C::CellLeft, 0));
    expect("table: column header announced", s, &|t| t == "Month, column 1, Feb");
    let s = step(&mut app, cmd(C::ReadRow, 0));
    expect("table: read row", s, &|t| t == "20");
    let s = step(&mut app, cmd(C::AppKeysHelp, 0));
    expect("per-app help: spreadsheet", s, &|t| t.starts_with("spreadsheet commands"));

    // ---- Sentences in a document (TextEdit, Word, Notepad).
    let doc = window.add(node(Role::Edit, "Letter"));
    doc.set_text("Dear Ann. Thanks for the books! See you soon?", 0);
    doc.info.lock().unwrap().states = States::MULTILINE | States::FOCUSED;
    *platform.focus.lock().unwrap() = Some(doc.clone());
    step(&mut app, AppEvent::Foreground { window: Some(window.clone()), app: "TextEdit".into() });
    step(&mut app, AppEvent::Focus(doc.clone()));
    let s = step(&mut app, cmd(C::NextSentence, 0));
    expect("next sentence moves the caret and reads it", s, &|t| t == "Thanks for the books!");
    let caret_ok = doc.text.lock().unwrap().as_ref().is_some_and(|t| t.caret == 10);
    expect("sentence: caret really moved", vec![caret_ok.to_string()], &|t| t == "true");
    let s = step(&mut app, cmd(C::PrevSentence, 0));
    expect("previous sentence", s, &|t| t == "Dear Ann.");
    let s = step(&mut app, cmd(C::AppDocStats, 0));
    expect("document statistics", s, &|t| t == "line 1 of 1, column 1, 9 words, 45 characters");

    // ---- Terminals and nano.
    let term = window.add(node(Role::Terminal, "shell"));
    term.set_text("$ ", 2);
    *platform.focus.lock().unwrap() = Some(term.clone());
    step(&mut app, AppEvent::Foreground { window: Some(window.clone()), app: "Terminal".into() });
    step(&mut app, AppEvent::Focus(term.clone()));
    step(&mut app, AppEvent::KeyPassed(g("enter")));
    term.set_text("$ ls\nnotes.txt  todo.txt\n$ ", 30);
    let s = tstep(&mut app, AppEvent::ValueChanged(term.clone()));
    expect("terminal: new output is read, not the command", s, &|t| t.starts_with("notes.txt") && !t.starts_with("ls"));
    // A spinner redrawing its line ("Working 3s", "Working 4s") is read once.
    std::thread::sleep(Duration::from_millis(300));
    term.set_text("$ ls\nnotes.txt  todo.txt\nWorking 3s", 30);
    let s1 = tstep(&mut app, AppEvent::ValueChanged(term.clone()));
    std::thread::sleep(Duration::from_millis(1100));
    term.set_text("$ ls\nnotes.txt  todo.txt\nWorking 4s", 30);
    let s2 = tstep(&mut app, AppEvent::ValueChanged(term.clone()));
    expect("terminal: spinner and timer redraws are not repeated", vec![format!("{}|{}", s1.join(" "), s2.len())], &|t| t == "Working 3s|0");
    term.set_text("  GNU nano 7.2   notes.txt\nhello\n[ Wrote 1 line ]\n^G Help  ^O Write Out\n^X Exit  M-U Undo\n", 0);
    let s = step(&mut app, cmd(C::AppStatusLine, 0));
    expect("nano: status line", s, &|t| t == "[ Wrote 1 line ]");
    let s = step(&mut app, cmd(C::AppHelpLines, 0));
    expect("nano: shortcut help spoken as keys", s, &|t| t.starts_with("control G Help, control O Write Out. control X Exit, alt U Undo"));
    let s = step(&mut app, cmd(C::RecentMessage1, 0));
    expect("recent message 1 is the last output", s, &|t| t.starts_with("notes.txt"));
    step(&mut app, AppEvent::Announcement("New message from Ann".into(), Politeness::Polite));
    let s = step(&mut app, cmd(C::RecentMessage1, 0));
    expect("recent message: chat notification", s, &|t| t == "New message from Ann");
    let s = step(&mut app, cmd(C::RecentMessage2, 0));
    expect("recent message 2", s, &|t| t.starts_with("notes.txt"));
    let s = step(&mut app, cmd(C::AppKeysHelp, 0));
    expect("per-app help: terminal", s, &|t| t.starts_with("terminal commands"));
    // A burst of redraws (a command printing line by line) is one utterance.
    std::thread::sleep(Duration::from_millis(300));
    let mut buf = String::from("$ make\n");
    term.set_text(&buf, buf.len());
    tstep(&mut app, AppEvent::ValueChanged(term.clone()));
    log.lock().unwrap().clear();
    for l in ["compiling alpha", "compiling beta", "build finished"] {
        buf.push_str(l);
        buf.push('\n');
        term.set_text(&buf, buf.len());
        app.handle(AppEvent::ValueChanged(term.clone()));
    }
    let s = tstep(&mut app, AppEvent::KeyActivity);
    expect("terminal: a burst of output is read once, as one piece", vec![format!("{}|{}", s.len(), s.join(" "))], &|t| t.starts_with("1|compiling alpha") && t.contains("build finished"));
    // Up arrow recalls history: the recalled command is read.
    buf.push_str("$ ");
    term.set_text(&buf, buf.len());
    tstep(&mut app, AppEvent::ValueChanged(term.clone()));
    app.handle(AppEvent::KeyPassed(g("upArrow")));
    buf.push_str("git status");
    term.set_text(&buf, buf.len());
    let s = tstep(&mut app, AppEvent::CaretMoved(term.clone()));
    expect("terminal: Up arrow reads the recalled command", s, &|t| t.contains("git status"));
    // Tab completion: only what was added.
    app.handle(AppEvent::KeyPassed(g("tab")));
    buf.push_str(" --short");
    term.set_text(&buf, buf.len());
    let s = tstep(&mut app, AppEvent::ValueChanged(term.clone()));
    expect("terminal: Tab completion reads what it added", s, &|t| t.contains("short") && !t.contains("git status"));
    // Speechyaap's own console window: its output is never read back.
    let console = node(Role::Window, "C:\\Tools\\speechyaap.exe");
    let cterm = console.add(node(Role::Terminal, "shell"));
    cterm.set_text("SPEAK: hello\n", 13);
    *platform.focus.lock().unwrap() = Some(cterm.clone());
    step(&mut app, AppEvent::Foreground { window: Some(console.clone()), app: "WindowsTerminal".into() });
    step(&mut app, AppEvent::Focus(cterm.clone()));
    std::thread::sleep(Duration::from_millis(300));
    cterm.set_text("SPEAK: hello\nSPEAK: hello again\n", 33);
    let s = tstep(&mut app, AppEvent::ValueChanged(cterm.clone()));
    expect("terminal: Speechyaap's own console is not read back", vec![format!("[{}]", s.join(" "))], &|t| t == "[]");
    *platform.focus.lock().unwrap() = Some(term.clone());
    step(&mut app, AppEvent::Foreground { window: Some(window.clone()), app: "Terminal".into() });
    // Focus on a terminal with a long scrollback: just the current line.
    let mut big = String::new();
    for i in 0..400 {
        big.push_str(&format!("old output line {i}\n"));
    }
    big.push_str("$ ");
    term.set_text(&big, big.len());
    let other = window.add(node(Role::Button, "Other"));
    step(&mut app, AppEvent::Focus(other));
    let s = step(&mut app, AppEvent::Focus(term.clone()));
    expect("terminal: focus reads the current line, not the whole buffer", s, &|t| t.contains("terminal") && !t.contains("old output line 1") && t.len() < 120);

    // ---- Mouse.
    let s = step(&mut app, cmd(C::MouseLeftLock, 0));
    let down = platform.injected.lock().unwrap().contains(&SyntheticInput::MouseButton { button: speechyaap_core::platform::MouseButton::Left, down: true });
    expect("mouse: left button lock", if down { s } else { vec![] }, &|t| t == "left mouse button locked");
    let s = step(&mut app, cmd(C::MouseLeftLock, 0));
    expect("mouse: left button unlock", s, &|t| t == "left mouse button unlocked");
    step(&mut app, cmd(C::ScrollDown, 0));
    let scrolled = platform.injected.lock().unwrap().contains(&SyntheticInput::Scroll { dx: 0, dy: 3 });
    expect("mouse: scroll down", vec![scrolled.to_string()], &|t| t == "true");

    // ---- Magnifier.
    let s = step(&mut app, cmd(C::MagnifierToggle, 0));
    expect("magnifier on", s, &|t| t == "magnifier on, 2 times");
    let s = step(&mut app, cmd(C::MagnifierZoomIn, 0));
    let lvl = *platform.magnified.lock().unwrap();
    expect("magnifier zoom in", if lvl == 2.5 { s } else { vec![format!("level {lvl}")] }, &|t| t == "2.5 times");
    let pans = press(&router, "speechyaap+alt+rightArrow") == speechyaap_core::router::Decision::Swallow;
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("magnifier keys pan while it is on", vec![pans.to_string(), s.is_empty().to_string()], &|t| t == "true");
    let s = step(&mut app, cmd(C::MagnifierFilter, 0));
    expect("magnifier color filter", s, &|t| t == "grayscale");
    step(&mut app, cmd(C::MagnifierFilter, 0));
    step(&mut app, cmd(C::MagnifierFilter, 0));
    let s = step(&mut app, cmd(C::MagnifierToggle, 0));
    expect("magnifier off", if *platform.magnified.lock().unwrap() == 1.0 { s } else { vec![] }, &|t| t == "magnifier off");

    // ---- Audio, braille, math, add-ons.
    let s = step(&mut app, cmd(C::SoundSplit, 0));
    expect("sound split", s, &|t| t.starts_with("Speechyaap on the left, applications on the right"));
    step(&mut app, cmd(C::SoundSplit, 0));
    let s = step(&mut app, cmd(C::SoundSplit, 0));
    expect("sound split off", s, &|t| t == "sound split off");
    let s = step(&mut app, cmd(C::BrailleGrade, 0));
    expect("braille table cycles", s, &|t| t == "English grade 1");
    step(&mut app, cmd(C::BrailleGrade, 0));
    step(&mut app, cmd(C::BrailleGrade, 0));
    let math = window.add(node(Role::Math, ""));
    let frac = math.add(node(Role::Group, ""));
    frac.info.lock().unwrap().role_text = "fraction".into();
    frac.add(node(Role::StaticText, "1"));
    frac.add(node(Role::StaticText, "2"));
    *platform.focus.lock().unwrap() = Some(frac.clone());
    step(&mut app, cmd(C::NavToFocus, 0));
    let s = step(&mut app, cmd(C::MathInteract, 0));
    expect("math: fraction read linearly", s, &|t| t.starts_with("math, start fraction, 1 over 2, end fraction"));
    let addon_dir = speechyaap_core::addons::addons_dir(&tmp_cfg).join(format!("selftest-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&addon_dir);
    let _ = std::fs::write(addon_dir.join("addon.toml"), "name = \"Greeter\"\n[[command]]\ngesture = \"speechyaap+alt+y\"\ndescription = \"Greets\"\nsay = \"hello from an add-on\"\n");
    let s = step(&mut app, cmd(C::AddonsReload, 0));
    expect("add-ons load", s, &|t| t == "1 add-on loaded");
    press(&router, "speechyaap+alt+y");
    let s = step(&mut app, AppEvent::KeyActivity);
    expect("add-on key runs its command", s, &|t| t == "hello from an add-on");
    let _ = std::fs::remove_dir_all(&addon_dir);
    step(&mut app, cmd(C::AddonsReload, 0));

    // ---- App without windows, command-key menu flash, announcement dedupe.
    step(&mut app, AppEvent::Foreground { window: Some(window.clone()), app: "Calendar".into() });
    let s = step(&mut app, AppEvent::Foreground { window: None, app: "Calendar".into() });
    expect("last window closed: app, no windows", s, &|t| t == "Calendar, no windows");
    let s = step(&mut app, AppEvent::Foreground { window: None, app: "Mail".into() });
    expect("app without windows: just its name", vec![s.join(" | ")], &|t| t == "Mail");
    step(&mut app, AppEvent::Foreground { window: Some(window.clone()), app: "Notes".into() });
    let m1 = node(Role::MenuItem, "Close Window");
    let m2 = node(Role::MenuItem, "Save");
    step(&mut app, AppEvent::KeyPassed(g("meta+w")));
    let s = step(&mut app, AppEvent::Focus(m1.clone()));
    expect("command key menu flash is not read", vec![format!("[{}]", s.join(" "))], &|t| t == "[]");
    std::thread::sleep(Duration::from_millis(450));
    let s = step(&mut app, AppEvent::Focus(m2.clone()));
    expect("menu focus without a command key is read", s, &|t| t.contains("Save"));
    let s = step(&mut app, AppEvent::Announcement("Camera is off".into(), Politeness::Polite));
    expect("announcement is spoken", s, &|t| t.contains("Camera is off"));
    let s = step(&mut app, AppEvent::Announcement("Camera is off".into(), Politeness::Polite));
    expect("same announcement twice is spoken once", vec![format!("[{}]", s.join(" "))], &|t| t == "[]");
    let s = step(&mut app, AppEvent::Announcement("Microphone is on".into(), Politeness::Polite));
    expect("a different announcement is spoken", s, &|t| t.contains("Microphone is on"));
    step(&mut app, AppEvent::Announcement("Call ended".into(), Politeness::Assertive));
    let s = step(&mut app, AppEvent::Announcement("Call ended".into(), Politeness::Assertive));
    expect("assertive announcement is never deduped", s, &|t| t.contains("Call ended"));
    step(&mut app, AppEvent::Foreground { window: Some(window.clone()), app: "Terminal".into() });

    let s = step(&mut app, cmd(C::CycleSpeechMode, 0));
    expect("speech mode beeps", s, &|t| t == "speech mode beeps");
    step(&mut app, cmd(C::CycleSpeechMode, 0));
    step(&mut app, cmd(C::CycleSpeechMode, 0));
    let s = step(&mut app, AppEvent::Focus(button.clone()));
    expect("speech mode off is silent", vec![s.is_empty().to_string()], &|t| t == "true");

    let _ = std::fs::remove_file(tmp_cfg);
    let _ = Key::Enter;
    speech.shutdown();
    Report { passed, failed }
}

fn speechyaap_app_native(c: speechyaap_core::commands::Command) -> String {
    crate::app::native_file_key(c, false).unwrap_or_default().to_string()
}

fn app_browse_title(app: &App) -> String {
    app.browse_title()
}

#[cfg(test)]
mod tests {
    #[test]
    fn object_navigation_crosses_layout_groups_in_both_directions() {
        use super::*;
        use crate::app::object_step;
        use speechyaap_core::commands::Command::*;
        let window = TNode::new(1, NodeInfo::new(Role::Window, "Form"));
        window.add(TNode::new(2, NodeInfo::new(Role::Group, "")));
        let group = window.add(TNode::new(3, NodeInfo::new(Role::Group, "")));
        let a: Node = group.add(TNode::new(4, NodeInfo::new(Role::Button, "Save")));
        let b: Node = window.add(TNode::new(5, NodeInfo::new(Role::Button, "Cancel")));
        let root: Node = window;
        let step = |n: &Node, cmd, simple| object_step(n, cmd, simple).map(|x| x.key());
        assert_eq!(step(&root, NavFirstChild, true), Some(a.key()));
        assert_eq!(step(&a, NavNext, true), Some(b.key()));
        assert_eq!(step(&b, NavPrev, true), Some(a.key()));
        assert_eq!(step(&a, NavPrev, true), None);
        assert_eq!(step(&a, NavParent, true), Some(root.key()));
        assert_eq!(step(&root, NavFirstChild, false), Some(2));
    }

    #[test]
    fn selftest_passes() {
        let r = super::run(None);
        assert!(r.failed.is_empty(), "failed: {:?}", r.failed);
        assert!(r.passed >= 80, "only {} checks passed", r.passed);
    }
}
