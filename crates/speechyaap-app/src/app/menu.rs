//! Speechyaap's own menu, elements list and help documents.
//!
//! NVDA draws these with wxPython dialogs. Speechyaap draws nothing: they are
//! spoken, keyboard-driven lists that capture the keyboard while open, so
//! they behave identically on macOS, Windows and Linux and never depend on a
//! native dialog being accessible.
//!
//! Keys in the menu: up/down move, right or enter opens a submenu, left or
//! escape goes back, enter or space activates or toggles, left/right change
//! a choice or a slider, a letter jumps to the next item starting with it.

use super::App;
use speechyaap_core::browse::BrowseBuffer;
use speechyaap_core::commands::Command;
use speechyaap_core::config::Config;
use speechyaap_core::keys::{Gesture, Key, Mods};
use speechyaap_core::model::{Node, NodeInfo, Role, StaticNode};
use speechyaap_core::platform::Earcon;
use speechyaap_core::speech::symbols::SymbolLevel;
use speechyaap_core::speech::SpeechMode;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuId {
    Root,
    Settings,
    Speech,
    Keyboard,
    Browse,
    Objects,
    Sounds,
    Mouse,
    Braille,
    Agent,
    General,
    Tools,
    Help,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Save,
    Revert,
    Reset,
    Restart,
    Exit,
    Elements,
    SpeechViewer,
    ViewLog,
    Ocr,
    Describe,
    Goal,
    Subtitles,
    Curtain,
    DevInfo,
    QuickRef,
    InputHelp,
    About,
    PreviewSounds,
    AgentInfo,
    OpenConfig,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tg {
    TypedChars,
    TypedWords,
    CmdKeys,
    Interrupt,
    UseCaps,
    UseInsert,
    UseCtrlOpt,
    BrowseAuto,
    AutoExplore,
    ModeSounds,
    ProgressBars,
    AutoSayAll,
    Desc,
    Pos,
    Shortcut,
    SimpleReview,
    Sounds,
    TextFieldSound,
    MouseTracking,
    Tether,
    AgentEnabled,
    Confirm,
    AnnounceStartup,
    CapPitch,
    RateBoost,
    SayCap,
    MacKeyboardNav,
    AutoLanguage,
    DownloadVoices,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ch {
    Synth,
    Voice,
    Symbols,
    SpeechMode,
    Braille,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nm {
    Rate,
    Pitch,
    Volume,
    Inflection,
    HeadSize,
    Roughness,
    Breathiness,
}

#[derive(Debug, Clone)]
pub enum Mk {
    Sub(MenuId),
    Act(Act),
    Toggle(Tg, bool),
    /// Options shown to the user, option ids, current index.
    Choice(Ch, Vec<String>, Vec<String>, usize),
    Num(Nm, u8),
}

#[derive(Debug, Clone)]
pub struct Mi {
    pub label: String,
    pub kind: Mk,
}

fn mi(label: &str, kind: Mk) -> Mi {
    Mi { label: label.to_string(), kind }
}

pub enum Ui {
    Menu { stack: Vec<(MenuId, usize)> },
    Elements { cats: Vec<(&'static str, Vec<(usize, String)>)>, cat: usize, idx: usize, typed: String, typed_at: Instant },
    /// A read-only document (help) shown in browse mode; the page's own
    /// browse buffer is put back when it closes.
    Doc { saved: Option<BrowseBuffer>, saved_mode: bool },
    /// A pop-up list: actions, Dock, status menus, the items of a list.
    Picker { items: Vec<(String, super::picker::Pick)>, idx: usize, typed: String, typed_at: Instant },
}

pub const SYNTHS: &[(&str, &str)] = &[("eloquence", "Eloquence"), ("neural", "Natural voice"), ("native", "System voice"), ("espeak", "eSpeak NG")];
const SPEECH_MODES: &[SpeechMode] = &[SpeechMode::Talk, SpeechMode::Beeps, SpeechMode::OnDemand, SpeechMode::Off];

fn title(id: MenuId) -> &'static str {
    match id {
        MenuId::Root => "Speechyaap menu",
        MenuId::Settings => "Settings",
        MenuId::Speech => "Speech",
        MenuId::Keyboard => "Keyboard",
        MenuId::Browse => "Browse mode",
        MenuId::Objects => "Object presentation",
        MenuId::Sounds => "Sounds",
        MenuId::Mouse => "Mouse",
        MenuId::Braille => "Braille",
        MenuId::Agent => "AI agent",
        MenuId::General => "General",
        MenuId::Tools => "Tools",
        MenuId::Help => "Help",
    }
}

impl App {
    // --- menu model ------------------------------------------------------

    pub(super) fn menu_items(&self, id: MenuId) -> Vec<Mi> {
        let c = &self.cfg;
        let t = |tg: Tg, label: &str, v: bool| mi(label, Mk::Toggle(tg, v));
        match id {
            MenuId::Root => vec![
                mi("Settings", Mk::Sub(MenuId::Settings)),
                mi("Tools", Mk::Sub(MenuId::Tools)),
                mi("Help", Mk::Sub(MenuId::Help)),
                mi("Save configuration", Mk::Act(Act::Save)),
                mi("Revert to saved configuration", Mk::Act(Act::Revert)),
                mi("Reset configuration to factory defaults", Mk::Act(Act::Reset)),
                mi("Restart Speechyaap", Mk::Act(Act::Restart)),
                mi("Exit Speechyaap", Mk::Act(Act::Exit)),
            ],
            MenuId::Settings => vec![
                mi("Speech", Mk::Sub(MenuId::Speech)),
                mi("Keyboard", Mk::Sub(MenuId::Keyboard)),
                mi("Browse mode", Mk::Sub(MenuId::Browse)),
                mi("Object presentation", Mk::Sub(MenuId::Objects)),
                mi("Sounds", Mk::Sub(MenuId::Sounds)),
                mi("Mouse", Mk::Sub(MenuId::Mouse)),
                mi("Braille", Mk::Sub(MenuId::Braille)),
                mi("AI agent", Mk::Sub(MenuId::Agent)),
                mi("General", Mk::Sub(MenuId::General)),
            ],
            MenuId::Speech => {
                let cur_synth = self.speech.with_synth(|s| s.name().to_string()).unwrap_or_default();
                let synth_idx = SYNTHS.iter().position(|(id, _)| cur_synth == *id || (*id == "native" && matches!(cur_synth.as_str(), "avspeech" | "sapi5" | "speechd"))).unwrap_or(0);
                let (voices, cur) = self.voice_pool();
                let vi = voices.iter().position(|(id, _)| *id == cur).unwrap_or(0);
                let (vids, vnames): (Vec<String>, Vec<String>) = voices.into_iter().unzip();
                let sym = [SymbolLevel::None, SymbolLevel::Some, SymbolLevel::Most, SymbolLevel::All];
                let si = sym.iter().position(|l| *l == c.speech.symbol_level).unwrap_or(1);
                let mode = self.speech.mode();
                let shaping = self.speech.with_synth(|s| s.has_param("inflection")).unwrap_or(false);
                let mut v = vec![
                    mi("Synthesizer", Mk::Choice(Ch::Synth, SYNTHS.iter().map(|(_, n)| n.to_string()).collect(), SYNTHS.iter().map(|(i, _)| i.to_string()).collect(), synth_idx)),
                    mi("Voice", Mk::Choice(Ch::Voice, vnames, vids, vi)),
                    mi("Rate", Mk::Num(Nm::Rate, c.speech.rate)),
                    mi("Pitch", Mk::Num(Nm::Pitch, c.speech.pitch)),
                    mi("Volume", Mk::Num(Nm::Volume, c.speech.volume)),
                    mi("Punctuation and symbol level", Mk::Choice(Ch::Symbols, sym.iter().map(|l| l.label().to_string()).collect(), sym.iter().map(|l| l.label().to_string()).collect(), si)),
                    mi(
                        "Speech mode",
                        Mk::Choice(
                            Ch::SpeechMode,
                            SPEECH_MODES.iter().map(|m| m.label().to_string()).collect(),
                            SPEECH_MODES.iter().map(|m| m.label().to_string()).collect(),
                            SPEECH_MODES.iter().position(|m| *m == mode).unwrap_or(0),
                        ),
                    ),
                    t(Tg::CapPitch, "Raise pitch for capitals", c.speech.cap_pitch_change),
                    t(Tg::SayCap, "Say cap before capitals", c.speech.say_cap_before_capitals),
                    t(Tg::AutoLanguage, "Switch language automatically (French, Urdu, Arabic and others)", c.speech.auto_language),
                    t(Tg::DownloadVoices, "Download natural voices for new languages", c.speech.download_voices),
                ];
                if shaping {
                    // Eloquence's own voice controls, after volume.
                    v.splice(5..5, [
                        mi("Inflection", Mk::Num(Nm::Inflection, c.speech.inflection)),
                        mi("Head size", Mk::Num(Nm::HeadSize, c.speech.head_size)),
                        mi("Roughness", Mk::Num(Nm::Roughness, c.speech.roughness)),
                        mi("Breathiness", Mk::Num(Nm::Breathiness, c.speech.breathiness)),
                        t(Tg::RateBoost, "Rate boost (faster top speed)", c.speech.rate_boost),
                    ]);
                }
                v
            }
            MenuId::Keyboard => {
                let mut v = vec![
                    t(Tg::TypedChars, "Speak typed characters", c.keyboard.speak_typed_chars),
                    t(Tg::TypedWords, "Speak typed words", c.keyboard.speak_typed_words),
                    t(Tg::CmdKeys, "Speak command keys", c.keyboard.speak_command_keys),
                    t(Tg::Interrupt, "Interrupt speech when a key is pressed", c.keyboard.interrupt_on_keypress),
                    t(Tg::UseCaps, "Use Caps Lock as the Speechyaap key", c.keyboard.use_capslock),
                ];
                if cfg!(target_os = "macos") {
                    v.push(t(Tg::UseCtrlOpt, "Use Control plus Option as the Speechyaap key", c.keyboard.use_ctrl_option));
                } else {
                    v.push(t(Tg::UseInsert, "Use Insert as the Speechyaap key", c.keyboard.use_insert));
                }
                v
            }
            MenuId::Browse => vec![
                t(Tg::BrowseAuto, "Use browse mode automatically in readable documents", c.general.browse_mode_auto),
                t(Tg::AutoExplore, "Move through every application with the arrow keys", c.general.auto_explore),
                t(Tg::ModeSounds, "Play a sound when switching between reading and typing", c.general.mode_sounds),
                t(Tg::ProgressBars, "Announce progress bars", c.general.announce_progress_bars),
                t(Tg::AutoSayAll, "Read the page automatically when it loads", c.general.auto_say_all),
            ],
            MenuId::Objects => vec![
                t(Tg::Desc, "Report object descriptions", c.speech.report_description),
                t(Tg::Pos, "Report position information", c.speech.report_position),
                t(Tg::Shortcut, "Report shortcut keys", c.speech.report_shortcut),
                t(Tg::SimpleReview, "Simple review mode", c.general.simple_review),
                t(Tg::MacKeyboardNav, "macOS: Tab moves to every control (keyboard navigation)", c.general.mac_keyboard_navigation),
            ],
            MenuId::Sounds => vec![
                t(Tg::Sounds, "Play sounds", c.general.sounds),
                t(Tg::TextFieldSound, "Play a sound in text fields", c.general.text_field_sound),
                mi("Preview all sounds", Mk::Act(Act::PreviewSounds)),
            ],
            MenuId::Mouse => vec![t(Tg::MouseTracking, "Mouse tracking", c.general.follow_mouse)],
            MenuId::Braille => {
                let opts = ["none", "viewer", "brlapi"];
                let i = opts.iter().position(|o| *o == c.braille.display).unwrap_or(0);
                vec![
                    mi("Braille display", Mk::Choice(Ch::Braille, vec!["No braille".into(), "Braille viewer".into(), "BRLTTY".into()], opts.iter().map(|s| s.to_string()).collect(), i)),
                    t(Tg::Tether, "Braille follows focus", c.braille.tether_to_focus),
                ]
            }
            MenuId::Agent => vec![
                t(Tg::AgentEnabled, "AI agent enabled", c.agent.enabled),
                t(Tg::Confirm, "Ask before every agent action", c.agent.confirm_actions),
                mi("Which AI is in use", Mk::Act(Act::AgentInfo)),
            ],
            MenuId::General => vec![
                t(Tg::AnnounceStartup, "Announce when Speechyaap starts", c.general.announce_startup),
                mi("Open configuration file", Mk::Act(Act::OpenConfig)),
            ],
            MenuId::Tools => vec![
                mi("Elements list", Mk::Act(Act::Elements)),
                mi("Recognize screen text", Mk::Act(Act::Ocr)),
                mi("Describe the screen with AI", Mk::Act(Act::Describe)),
                mi("Give the AI agent a goal", Mk::Act(Act::Goal)),
                mi("Subtitle reader", Mk::Act(Act::Subtitles)),
                mi("Screen curtain", Mk::Act(Act::Curtain)),
                mi("Speech viewer", Mk::Act(Act::SpeechViewer)),
                mi("View log", Mk::Act(Act::ViewLog)),
                mi("Developer info for navigator object", Mk::Act(Act::DevInfo)),
            ],
            MenuId::Help => vec![
                mi("Commands quick reference", Mk::Act(Act::QuickRef)),
                mi("Input help mode", Mk::Act(Act::InputHelp)),
                mi("About Speechyaap", Mk::Act(Act::About)),
            ],
        }
    }

    /// Voices of the current synthesizer, current language first.
    fn voice_pool(&self) -> (Vec<(String, String)>, String) {
        let (voices, cur) = self.speech.with_synth(|s| (s.voices(), s.voice())).unwrap_or_default();
        let lang = voices.iter().find(|v| v.id == cur).map(|v| v.language.clone()).unwrap_or_default();
        let mut pool: Vec<_> = voices.into_iter().filter(|v| lang.is_empty() || v.language == lang).collect();
        pool.sort_by_key(|v| (!v.id.contains("eloquence"), v.name.clone()));
        let mut out: Vec<(String, String)> = pool.into_iter().map(|v| (v.id, v.name)).collect();
        if out.is_empty() {
            out.push((cur.clone(), if cur.is_empty() { "default".into() } else { cur.clone() }));
        }
        (out, cur)
    }

    fn item_text(it: &Mi, i: usize, n: usize) -> String {
        let pos = format!("{} of {n}", i + 1);
        match &it.kind {
            Mk::Sub(_) => format!("{}, submenu, {pos}", it.label),
            Mk::Act(_) => format!("{}, {pos}", it.label),
            Mk::Toggle(_, v) => format!("{}, check box, {}, {pos}", it.label, if *v { "checked" } else { "not checked" }),
            Mk::Choice(_, names, _, cur) => format!("{}, combo box, {}, {pos}", it.label, names.get(*cur).cloned().unwrap_or_default()),
            Mk::Num(_, v) => format!("{}, slider, {v}, {pos}", it.label),
        }
    }

    // --- open / close ----------------------------------------------------

    pub(super) fn open_menu(&mut self) {
        if self.ui.is_some() {
            return self.close_ui(true);
        }
        self.ui = Some(Ui::Menu { stack: vec![(MenuId::Root, 0)] });
        self.router.capture.store(true, Ordering::SeqCst);
        self.sound(Earcon::MenuOpen);
        let items = self.menu_items(MenuId::Root);
        let t = format!("{}, {}", title(MenuId::Root), Self::item_text(&items[0], 0, items.len()));
        self.say_now(t);
    }

    pub(super) fn close_ui(&mut self, announce_focus: bool) {
        let Some(ui) = self.ui.take() else { return };
        self.router.capture.store(false, Ordering::SeqCst);
        match ui {
            Ui::Doc { saved, saved_mode } => {
                self.browse = saved;
                self.router.browse_mode.store(saved_mode, Ordering::Relaxed);
            }
            Ui::Menu { .. } => {
                if self.cfg_dirty {
                    self.cfg_dirty = false;
                    let _ = self.cfg.save(&self.cfg_path);
                    if self.browse_root.is_some() && !self.explore {
                        self.update_document_mode();
                    }
                }
            }
            Ui::Elements { .. } | Ui::Picker { .. } => {}
        }
        self.sound(Earcon::MenuClose);
        if announce_focus && self.router.browse_mode.load(Ordering::Relaxed) && self.browse.is_some() {
            // Back on the page: read the line the browse cursor is on.
            self.speech.cancel();
            let opts = self.opts();
            let t = self.browse.as_ref().map(|b| b.line_text(b.pos, &opts)).unwrap_or_default();
            self.say_now(t);
        } else if announce_focus {
            self.speech.cancel();
            // Back where we were: re-announce the focus, as NVDA does.
            if let Some(f) = self.platform.focused().or_else(|| self.focus.clone()) {
                self.focus_info = NodeInfo::default();
                self.on_focus(f);
            }
        }
    }

    pub(super) fn ui_key(&mut self, g: Gesture) {
        match &self.ui {
            Some(Ui::Menu { .. }) => self.menu_key(g),
            Some(Ui::Elements { .. }) => self.elements_key(g),
            Some(Ui::Doc { .. }) => self.doc_key(g),
            Some(Ui::Picker { .. }) => self.picker_key(g),
            None => {}
        }
    }

    // --- menu keys -------------------------------------------------------

    fn menu_key(&mut self, g: Gesture) {
        let Some(Ui::Menu { stack }) = &self.ui else { return };
        let (id, idx) = *stack.last().unwrap();
        let depth = stack.len();
        let items = self.menu_items(id);
        let n = items.len();
        let plain = g.mods.without(Mods::SHIFT) == Mods::NONE;
        if g.mods.has(Mods::SPEECHYAAP) && g.key == Key::Char('n') {
            return self.close_ui(true);
        }
        let cur = items[idx.min(n - 1)].clone();
        let set_idx = |app: &mut App, i: usize| {
            if let Some(Ui::Menu { stack }) = &mut app.ui {
                stack.last_mut().unwrap().1 = i;
            }
        };
        match g.key {
            Key::Down | Key::Tab if !g.mods.has(Mods::SHIFT) => {
                let i = (idx + 1) % n;
                set_idx(self, i);
                self.say_now(Self::item_text(&items[i], i, n));
            }
            Key::Up | Key::Tab => {
                let i = (idx + n - 1) % n;
                set_idx(self, i);
                self.say_now(Self::item_text(&items[i], i, n));
            }
            Key::Home | Key::PageUp => {
                set_idx(self, 0);
                self.say_now(Self::item_text(&items[0], 0, n));
            }
            Key::End | Key::PageDown => {
                set_idx(self, n - 1);
                self.say_now(Self::item_text(&items[n - 1], n - 1, n));
            }
            Key::Escape => self.menu_back(depth),
            Key::Left => match cur.kind {
                Mk::Choice(..) | Mk::Num(..) => self.menu_change(&cur, idx, n, -1),
                _ => {
                    if depth > 1 {
                        self.menu_back(depth)
                    }
                }
            },
            Key::Right => match cur.kind {
                Mk::Sub(sub) => self.menu_open_sub(sub),
                Mk::Choice(..) | Mk::Num(..) => self.menu_change(&cur, idx, n, 1),
                _ => {}
            },
            Key::Enter | Key::NumpadEnter | Key::Space => match cur.kind {
                Mk::Sub(sub) => self.menu_open_sub(sub),
                Mk::Act(a) => {
                    self.close_ui(false);
                    self.menu_action(a);
                }
                Mk::Toggle(..) | Mk::Choice(..) => self.menu_change(&cur, idx, n, 1),
                Mk::Num(..) => {}
            },
            Key::Char(c) if plain => {
                let c = c.to_ascii_lowercase();
                let found = (1..=n).map(|k| (idx + k) % n).find(|&i| items[i].label.to_ascii_lowercase().starts_with(c));
                match found {
                    Some(i) => {
                        set_idx(self, i);
                        self.say_now(Self::item_text(&items[i], i, n));
                    }
                    None => self.sound(Earcon::Error),
                }
            }
            _ => {}
        }
    }

    fn menu_open_sub(&mut self, sub: MenuId) {
        let items = self.menu_items(sub);
        if let Some(Ui::Menu { stack }) = &mut self.ui {
            stack.push((sub, 0));
        }
        self.say_now(format!("{}, {}", title(sub), Self::item_text(&items[0], 0, items.len())));
    }

    fn menu_back(&mut self, depth: usize) {
        if depth <= 1 {
            return self.close_ui(true);
        }
        let (id, idx) = match &mut self.ui {
            Some(Ui::Menu { stack }) => {
                stack.pop();
                *stack.last().unwrap()
            }
            _ => return,
        };
        let items = self.menu_items(id);
        self.say_now(Self::item_text(&items[idx], idx, items.len()));
    }

    /// Toggle, cycle a choice, or step a slider; applied immediately.
    fn menu_change(&mut self, it: &Mi, idx: usize, n: usize, dir: i32) {
        self.cfg_dirty = true;
        let spoken = match &it.kind {
            Mk::Toggle(tg, v) => {
                let nv = !*v;
                self.apply_toggle(*tg, nv);
                let restart = matches!(tg, Tg::UseCaps | Tg::UseInsert | Tg::UseCtrlOpt);
                format!("{}{}", if nv { "checked" } else { "not checked" }, if restart { ", takes effect after restart" } else { "" })
            }
            Mk::Choice(ch, names, ids, cur) => {
                let k = names.len().max(1);
                let ni = ((*cur as i32 + dir).rem_euclid(k as i32)) as usize;
                self.apply_choice(*ch, &ids[ni]);
                names[ni].clone()
            }
            Mk::Num(nm, v) => {
                let nv = (*v as i32 + dir * 5).clamp(0, 100) as u8;
                self.apply_number(*nm, nv);
                nv.to_string()
            }
            _ => return,
        };
        let _ = (idx, n);
        self.say_now(spoken);
    }

    fn apply_toggle(&mut self, tg: Tg, v: bool) {
        let c = &mut self.cfg;
        match tg {
            Tg::TypedChars => c.keyboard.speak_typed_chars = v,
            Tg::TypedWords => c.keyboard.speak_typed_words = v,
            Tg::CmdKeys => c.keyboard.speak_command_keys = v,
            Tg::Interrupt => c.keyboard.interrupt_on_keypress = v,
            Tg::UseCaps => c.keyboard.use_capslock = v,
            Tg::UseInsert => c.keyboard.use_insert = v,
            Tg::UseCtrlOpt => c.keyboard.use_ctrl_option = v,
            Tg::BrowseAuto => c.general.browse_mode_auto = v,
            Tg::AutoExplore => c.general.auto_explore = v,
            Tg::ModeSounds => c.general.mode_sounds = v,
            Tg::ProgressBars => c.general.announce_progress_bars = v,
            Tg::AutoSayAll => c.general.auto_say_all = v,
            Tg::Desc => c.speech.report_description = v,
            Tg::Pos => c.speech.report_position = v,
            Tg::Shortcut => c.speech.report_shortcut = v,
            Tg::SimpleReview => c.general.simple_review = v,
            Tg::MacKeyboardNav => c.general.mac_keyboard_navigation = v,
            Tg::AutoLanguage => {
                c.speech.auto_language = v;
                self.speech.set_auto_language(v.then(|| c.speech.language.clone()));
            }
            Tg::DownloadVoices => c.speech.download_voices = v,
            Tg::Sounds => c.general.sounds = v,
            Tg::TextFieldSound => c.general.text_field_sound = v,
            Tg::MouseTracking => {
                c.general.follow_mouse = v;
                self.platform.set_follow_mouse(v);
            }
            Tg::Tether => c.braille.tether_to_focus = v,
            Tg::AgentEnabled => c.agent.enabled = v,
            Tg::Confirm => c.agent.confirm_actions = v,
            Tg::AnnounceStartup => c.general.announce_startup = v,
            Tg::CapPitch => c.speech.cap_pitch_change = v,
            Tg::RateBoost => {
                c.speech.rate_boost = v;
                self.speech.set_param("rate_boost", v as u8);
            }
            Tg::SayCap => c.speech.say_cap_before_capitals = v,
        }
    }

    fn apply_choice(&mut self, ch: Ch, id: &str) {
        match ch {
            Ch::Synth => {
                self.cfg.speech.synth = id.to_string();
                self.cfg.speech.voice.clear();
                let mut sc = self.cfg.speech.clone();
                sc.synth = id.to_string();
                // Engines take a moment to load; never block the menu.
                let speech = self.speech.clone();
                let _ = std::thread::spawn(move || speech.replace_synth(speechyaap_speech::create(&sc)));
            }
            Ch::Voice => {
                self.cfg.speech.voice = id.to_string();
                self.speech.set_voice(id.to_string());
            }
            Ch::Symbols => {
                self.cfg.speech.symbol_level = match id {
                    "none" => SymbolLevel::None,
                    "most" => SymbolLevel::Most,
                    "all" => SymbolLevel::All,
                    _ => SymbolLevel::Some,
                }
            }
            Ch::SpeechMode => {
                if let Some(m) = SPEECH_MODES.iter().find(|m| m.label() == id) {
                    // "off" would silence the menu itself; apply it on close.
                    if *m != SpeechMode::Off {
                        self.speech.set_mode(*m);
                    } else {
                        self.pending_mode = Some(*m);
                    }
                }
            }
            Ch::Braille => self.cfg.braille.display = id.to_string(),
        }
    }

    fn apply_number(&mut self, nm: Nm, v: u8) {
        match nm {
            Nm::Rate => {
                self.cfg.speech.rate = v;
                self.speech.set_rate(v);
            }
            Nm::Pitch => {
                self.cfg.speech.pitch = v;
                self.speech.set_pitch(v);
            }
            Nm::Volume => {
                self.cfg.speech.volume = v;
                self.speech.set_volume(v);
            }
            Nm::Inflection => {
                self.cfg.speech.inflection = v;
                self.speech.set_param("inflection", v);
            }
            Nm::HeadSize => {
                self.cfg.speech.head_size = v;
                self.speech.set_param("head_size", v);
            }
            Nm::Roughness => {
                self.cfg.speech.roughness = v;
                self.speech.set_param("roughness", v);
            }
            Nm::Breathiness => {
                self.cfg.speech.breathiness = v;
                self.speech.set_param("breathiness", v);
            }
        }
    }

    fn menu_action(&mut self, a: Act) {
        if let Some(m) = self.pending_mode.take() {
            self.speech.set_mode(m);
        }
        let cmd = match a {
            Act::Save => Command::SaveConfig,
            Act::Revert => Command::RevertConfig,
            Act::Reset => {
                self.cfg = Config::default();
                self.apply_speech_settings();
                let _ = self.cfg.save(&self.cfg_path);
                return self.answer("Configuration reset to factory defaults and saved");
            }
            Act::Restart => Command::Restart,
            Act::Exit => Command::Quit,
            Act::Elements => Command::ElementsList,
            Act::SpeechViewer => Command::SpeechViewer,
            Act::ViewLog => {
                super::open_path(&crate::logger::log_dir().join("speechyaap.log"));
                return self.answer("opening the log");
            }
            Act::Ocr => Command::OcrNavigator,
            Act::Describe => Command::AgentDescribe,
            Act::Goal => Command::AgentGoal,
            Act::Subtitles => Command::SubtitlesToggle,
            Act::Curtain => Command::ScreenCurtain,
            Act::DevInfo => Command::DevInfo,
            Act::QuickRef => return self.open_quick_reference(),
            Act::InputHelp => Command::InputHelp,
            Act::About => {
                let synth = self.speech.with_synth(|s| format!("{}, {}", s.name(), s.voice())).unwrap_or_default();
                return self.answer(format!(
                    "Speechyaap {}, a free screen reader for macOS, Windows and Linux, modelled on NVDA. Running on {}. Speech: {synth}. Licensed under the GNU General Public License version 2 or later.",
                    env!("CARGO_PKG_VERSION"),
                    self.platform.name()
                ));
            }
            Act::PreviewSounds => {
                let p = self.platform.clone();
                let _ = std::thread::spawn(move || {
                    for e in Earcon::ALL {
                        p.play(*e);
                        std::thread::sleep(Duration::from_millis(450));
                    }
                });
                return;
            }
            Act::AgentInfo => {
                let t = match &self.model {
                    Some(m) => format!("The agent uses {}", m.name()),
                    None => "No AI service is configured. Set OPENAI_API_KEY, GEMINI_API_KEY or ANTHROPIC_API_KEY, or run a local Ollama model. On-device text recognition still works.".into(),
                };
                return self.answer(t);
            }
            Act::OpenConfig => {
                if !self.cfg_path.exists() {
                    let _ = self.cfg.save(&self.cfg_path);
                }
                super::open_path(&self.cfg_path);
                return self.answer("opening the configuration file");
            }
        };
        self.run_command(cmd, 0);
    }

    // --- elements list ---------------------------------------------------

    pub(super) fn open_elements_list(&mut self) {
        let Some(b) = &self.browse else { return self.answer("not in a document") };
        let cats: Vec<(&'static str, Vec<(usize, String)>)> = vec![
            ("Links", b.elements(|i| i.info.role == Role::Link || i.link.is_some())),
            ("Headings", b.elements(|i| i.info.role == Role::Heading || i.heading.is_some())),
            ("Form fields", b.elements(|i| !i.marker && i.info.role.is_form_field() && !matches!(i.info.role, Role::Button | Role::ToggleButton | Role::MenuButton))),
            ("Buttons", b.elements(|i| matches!(i.info.role, Role::Button | Role::ToggleButton | Role::MenuButton))),
            ("Landmarks", b.elements(|i| i.marker && i.info.role == Role::Landmark)),
            ("Tables", b.elements(|i| matches!(i.info.role, Role::Table | Role::Grid))),
            ("Frames", b.elements(|i| i.info.role == Role::Frame)),
        ];
        let cat = cats.iter().position(|(_, v)| !v.is_empty()).unwrap_or(0);
        self.ui = Some(Ui::Elements { cats, cat, idx: 0, typed: String::new(), typed_at: Instant::now() });
        self.router.capture.store(true, Ordering::SeqCst);
        self.sound(Earcon::MenuOpen);
        let t = self.elements_describe(true);
        self.say_now(format!("Elements list. Left and right arrows change the type, enter moves to an element, space activates it. {t}"));
    }

    fn elements_describe(&self, with_cat: bool) -> String {
        let Some(Ui::Elements { cats, cat, idx, .. }) = &self.ui else { return String::new() };
        let (name, items) = &cats[*cat];
        let item = match items.get(*idx) {
            Some((_, l)) => format!("{l}, {} of {}", idx + 1, items.len()),
            None => "no items".to_string(),
        };
        if with_cat {
            format!("{name}, {} items. {item}", items.len())
        } else {
            item
        }
    }

    fn elements_key(&mut self, g: Gesture) {
        let Some(Ui::Elements { cats, cat, idx, typed, typed_at }) = &mut self.ui else { return };
        let n = cats[*cat].1.len();
        let ncat = cats.len();
        let mut with_cat = false;
        match g.key {
            Key::Escape => return self.close_ui(true),
            Key::Char('n') if g.mods.has(Mods::SPEECHYAAP) => return self.close_ui(true),
            Key::Down if n > 0 => *idx = (*idx + 1).min(n - 1),
            Key::Up => *idx = idx.saturating_sub(1),
            Key::Home => *idx = 0,
            Key::End => *idx = n.saturating_sub(1),
            Key::Right | Key::Tab if !g.mods.has(Mods::SHIFT) || g.key == Key::Right => {
                *cat = (*cat + 1) % ncat;
                *idx = 0;
                with_cat = true;
            }
            Key::Left | Key::Tab => {
                *cat = (*cat + ncat - 1) % ncat;
                *idx = 0;
                with_cat = true;
            }
            Key::Enter | Key::NumpadEnter | Key::Space => {
                let target = cats[*cat].1.get(*idx).map(|(i, _)| *i);
                let activate = g.key == Key::Space || g.mods.has(Mods::SHIFT);
                self.close_ui(false);
                if let Some(t) = target {
                    self.browse_jump(t, activate);
                }
                return;
            }
            Key::Char(c) if g.mods.without(Mods::SHIFT) == Mods::NONE => {
                if typed_at.elapsed() > Duration::from_millis(900) {
                    typed.clear();
                }
                typed.push(c.to_ascii_lowercase());
                *typed_at = Instant::now();
                let pref = typed.clone();
                let items = &cats[*cat].1;
                let found = items
                    .iter()
                    .position(|(_, l)| l.to_lowercase().starts_with(&pref))
                    .or_else(|| items.iter().position(|(_, l)| l.to_lowercase().contains(&pref)));
                match found {
                    Some(i) => *idx = i,
                    None => {
                        self.sound(Earcon::Error);
                        return;
                    }
                }
            }
            _ => return,
        }
        let t = self.elements_describe(with_cat);
        self.say_now(t);
    }

    // --- help documents --------------------------------------------------

    /// Shows text in browse mode (headings for sections, a line per entry);
    /// all browse keys work and escape closes it.
    pub(super) fn open_document(&mut self, root: Node) {
        if self.ui.is_some() {
            self.close_ui(false);
        }
        let buf = BrowseBuffer::build(&root);
        let saved_mode = self.router.browse_mode.load(Ordering::Relaxed);
        let saved = self.browse.replace(buf);
        self.ui = Some(Ui::Doc { saved, saved_mode });
        self.router.capture.store(true, Ordering::SeqCst);
        self.router.browse_mode.store(true, Ordering::Relaxed);
        self.sound(Earcon::BrowseMode);
        let opts = self.opts();
        let title = root.info().name;
        let first = self.browse.as_ref().map(|b| b.line_text(b.pos, &opts)).unwrap_or_default();
        self.say_now(format!("{title}, document. Use the arrow keys and quick navigation keys. Press escape to close. {first}"));
    }

    fn open_quick_reference(&mut self) {
        let km = speechyaap_core::keymap::KeyMap::defaults();
        let mut id = 1u64;
        let mut next = || {
            id += 1;
            id
        };
        let root = StaticNode::new(next(), NodeInfo::new(Role::WebArea, "Speechyaap commands quick reference"));
        let mut h1 = NodeInfo::new(Role::Heading, "Speechyaap commands quick reference");
        h1.level = Some(1);
        root.add(StaticNode::new(next(), h1));
        root.add(StaticNode::new(
            next(),
            NodeInfo::new(Role::StaticText, "The Speechyaap key is Caps Lock on every system. Insert also works on Windows and Linux, and Control plus Option on macOS. Press Caps Lock twice quickly to switch Caps Lock itself."),
        ));
        let mut cat = "";
        let mut list: Option<std::sync::Arc<StaticNode>> = None;
        for (g, c, browse) in km.all() {
            if c.category() != cat {
                cat = c.category();
                let mut h = NodeInfo::new(Role::Heading, category_title(cat));
                h.level = Some(2);
                root.add(StaticNode::new(next(), h));
                list = Some(root.add(StaticNode::new(next(), NodeInfo::new(Role::List, ""))));
            }
            let text = format!("{}: {}{}", g.spoken(), c.description(), if browse { ", in browse mode" } else { "" });
            if let Some(l) = &list {
                let li = l.add(StaticNode::new(next(), NodeInfo::new(Role::ListItem, "")));
                li.add(StaticNode::new(next(), NodeInfo::new(Role::StaticText, text)));
            }
        }
        self.open_document(root);
    }

    fn doc_key(&mut self, g: Gesture) {
        if g.key == Key::Escape || (g.mods.has(Mods::SPEECHYAAP) && g.key == Key::Char('n')) {
            return self.close_ui(true);
        }
        let cmd = self.router.keymap.lock().unwrap().lookup(&g, true);
        match cmd {
            Some(Command::ShowMenu | Command::ToggleBrowseMode | Command::BrowseActivate | Command::ElementsList) | None => {}
            Some(c) => self.run_command(c, 0),
        }
    }
}

fn category_title(cat: &str) -> String {
    match cat {
        "system" => "System".into(),
        "input" => "Input".into(),
        "focus" => "Focus".into(),
        "systemCaret" => "System caret".into(),
        "speech" => "Speech".into(),
        "tools" => "Tools".into(),
        "objectNavigation" => "Object navigation".into(),
        "textReview" => "Text review".into(),
        "browseMode" => "Browse mode".into(),
        "mouse" => "Mouse".into(),
        "vision" => "Vision".into(),
        "braille" => "Braille".into(),
        "agent" => "AI agent".into(),
        o => o.to_string(),
    }
}
