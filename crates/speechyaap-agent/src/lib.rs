//! Speechyaap's AI layer for UIs with no accessibility tree (games, video
//! players, remote desktops, canvas apps).
//!
//! * [`describe`]: screenshot → on-device OCR → (optional) vision model →
//!   a navigable list of elements with screen coordinates.
//! * [`run_goal`]: the model as orchestrator; Speechyaap as the hands. Every step
//!   is spoken, and input actions need the user's approval unless disabled.
//! * [`SubtitleReader`]: continuous on-device OCR of a screen band; speaks
//!   only new text. No network, no API key.

pub mod providers;

use speechyaap_core::config::AgentConfig;
use speechyaap_core::model::Rect;
use speechyaap_core::platform::{MouseButton, Platform, SyntheticInput};
use speechyaap_platform::png_util;
use providers::{extract_json, VisionModel};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub struct Element {
    pub label: String,
    pub kind: String,
    pub rect: Rect,
}

#[derive(Debug, Clone, Default)]
pub struct Scene {
    pub summary: String,
    pub elements: Vec<Element>,
    pub source: String,
}

const DESCRIBE_SYSTEM: &str = "You are the eyes of a blind screen reader user. You receive a screenshot of one application window \
(often a game or an app with no accessibility support) plus text already found by on-device OCR with positions. \
Respond ONLY with a JSON object: {\"summary\": string, \"elements\": [{\"label\": string, \"kind\": string, \"box\": [x1, y1, x2, y2]}]}. \
summary: 1-3 short sentences: what screen this is, what is selected or highlighted, and anything urgent (health, timers, dialogs). \
elements: every interactive control (buttons, menu items, tabs, inputs, sliders, links) and important visual objects \
(player character, enemies, items, doors, cursor), ordered top-to-bottom then left-to-right. kind is one word such as \
button, menu item, tab, input, slider, link, text, character, enemy, item, icon. box uses 0-1000 normalised coordinates of the image. \
Use the OCR text verbatim for labels when it matches. Do not invent elements.";

const GOAL_SYSTEM: &str = "You operate a computer for a blind user who has given you a goal. Each turn you see a screenshot of the \
active window, on-device OCR text with 0-1000 normalised boxes, and the actions taken so far. Choose ONE next action. \
Respond ONLY with JSON: {\"say\": string (one short sentence to speak to the user about what you see or do), \
\"action\": {\"type\": \"click\", \"box\": [x1,y1,x2,y2], \"label\": string} | {\"type\": \"key\", \"keys\": string} | \
{\"type\": \"hold\", \"keys\": string, \"ms\": number} | {\"type\": \"type\", \"text\": string} | {\"type\": \"wait\", \"ms\": number} | \
{\"type\": \"done\", \"summary\": string} | {\"type\": \"ask\", \"question\": string}}. \
keys uses names like enter, escape, tab, space, upArrow, w, control+s, command+q. Prefer keyboard navigation in games and menus. \
Never make purchases, send messages, delete data, change account or security settings, or enter passwords unless the goal \
explicitly asks for exactly that; use ask instead. If the goal is complete, return done.";

fn norm_box(r: &Rect, origin: &Rect) -> [i64; 4] {
    let f = |v: f64, o: f64, s: f64| (((v - o) / s.max(1.0)) * 1000.0).round() as i64;
    [f(r.x, origin.x, origin.w), f(r.y, origin.y, origin.h), f(r.x + r.w, origin.x, origin.w), f(r.y + r.h, origin.y, origin.h)]
}

fn denorm_box(b: &Value, origin: &Rect) -> Option<Rect> {
    let a = b.as_array()?;
    let n: Vec<f64> = a.iter().filter_map(Value::as_f64).collect();
    if n.len() != 4 {
        return None;
    }
    let (x1, y1, x2, y2) = (n[0].min(n[2]), n[1].min(n[3]), n[0].max(n[2]), n[1].max(n[3]));
    if !(0.0..=1000.0).contains(&x1) || !(0.0..=1000.0).contains(&y2) {
        return None;
    }
    Some(Rect {
        x: origin.x + x1 / 1000.0 * origin.w,
        y: origin.y + y1 / 1000.0 * origin.h,
        w: (x2 - x1) / 1000.0 * origin.w,
        h: (y2 - y1) / 1000.0 * origin.h,
    })
}

fn ocr_listing(lines: &[(String, Rect)], origin: &Rect) -> String {
    let mut s = String::new();
    for (t, r) in lines.iter().take(150) {
        let b = norm_box(r, origin);
        s.push_str(&format!("- \"{}\" [{},{},{},{}]\n", t.replace('"', "'"), b[0], b[1], b[2], b[3]));
    }
    if s.is_empty() {
        s.push_str("(no text found)\n");
    }
    s
}

/// Downscale for the model: 1280px is plenty for UI and cuts upload time ~4x on Retina screens.
fn model_png(png: &[u8]) -> Vec<u8> {
    png_util::decode(png).and_then(|img| png_util::encode(&png_util::downscale(&img, 1280))).unwrap_or_else(|_| png.to_vec())
}

pub fn parse_scene(v: &Value, origin: &Rect) -> Scene {
    let summary = v["summary"].as_str().unwrap_or("").to_string();
    let elements = v["elements"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|e| {
                    let label = e["label"].as_str()?.trim().to_string();
                    let rect = denorm_box(&e["box"], origin)?;
                    (!label.is_empty()).then(|| Element { label, kind: e["kind"].as_str().unwrap_or("item").to_string(), rect })
                })
                .collect()
        })
        .unwrap_or_default();
    Scene { summary, elements, source: String::new() }
}

pub fn describe(platform: &dyn Platform, model: Option<&dyn VisionModel>) -> Result<Scene, String> {
    let (png, rect) = platform.screenshot_png(None)?;
    let ocr = platform.ocr(&png, rect).unwrap_or_else(|e| {
        log::warn!("ocr: {e}");
        vec![]
    });
    let Some(model) = model else {
        let elements: Vec<Element> = ocr.iter().map(|(t, r)| Element { label: t.clone(), kind: "text".into(), rect: *r }).collect();
        let summary = if elements.is_empty() {
            "No text found. Set an AI provider key to describe graphics.".to_string()
        } else {
            format!("{} text items found by on-device recognition.", elements.len())
        };
        return Ok(Scene { summary, elements, source: "on-device OCR".into() });
    };
    let prompt = format!("OCR text found in the window:\n{}\nDescribe the screen.", ocr_listing(&ocr, &rect));
    let reply = model.ask(DESCRIBE_SYSTEM, &prompt, Some(&model_png(&png)))?;
    let v = extract_json(&reply).ok_or_else(|| format!("{} returned no JSON", model.name()))?;
    let mut scene = parse_scene(&v, &rect);
    scene.source = model.name();
    Ok(scene)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Input { input: SyntheticInput, describe: String },
    Wait(u64),
    Done(String),
    Ask(String),
}

pub fn parse_step(v: &Value, origin: &Rect) -> Result<(String, Step), String> {
    let say = v["say"].as_str().unwrap_or("").to_string();
    let a = &v["action"];
    let step = match a["type"].as_str().unwrap_or("") {
        "click" => {
            let r = denorm_box(&a["box"], origin).ok_or("click without a valid box")?;
            let (x, y) = r.center();
            let label = a["label"].as_str().unwrap_or("target").to_string();
            Step::Input { input: SyntheticInput::Click { x, y, button: MouseButton::Left }, describe: format!("click {label}") }
        }
        "key" => {
            let k = a["keys"].as_str().ok_or("key without keys")?.to_string();
            Step::Input { describe: format!("press {k}"), input: SyntheticInput::Key(k) }
        }
        "hold" => {
            let k = a["keys"].as_str().ok_or("hold without keys")?.to_string();
            let ms = a["ms"].as_u64().unwrap_or(400).min(5000);
            Step::Input { describe: format!("hold {k} for {ms} milliseconds"), input: SyntheticInput::HoldKey { key: k, millis: ms } }
        }
        "type" => {
            let t = a["text"].as_str().ok_or("type without text")?.to_string();
            Step::Input { describe: format!("type {t}"), input: SyntheticInput::Type(t) }
        }
        "wait" => Step::Wait(a["ms"].as_u64().unwrap_or(1000).min(10_000)),
        "done" => Step::Done(a["summary"].as_str().unwrap_or("Done.").to_string()),
        "ask" => Step::Ask(a["question"].as_str().unwrap_or("I need more information.").to_string()),
        other => return Err(format!("unknown action '{other}'")),
    };
    Ok((say, step))
}

/// How the agent talks to the user. `approve` blocks until the user answers.
pub struct AgentIo {
    pub say: Box<dyn Fn(String) + Send + Sync>,
    pub approve: Box<dyn Fn(&str) -> bool + Send + Sync>,
    pub cancelled: Arc<AtomicBool>,
}

pub fn run_goal(goal: &str, platform: &dyn Platform, model: &dyn VisionModel, cfg: &AgentConfig, io: &AgentIo) -> Result<String, String> {
    let mut history: Vec<String> = vec![];
    for step_no in 1..=cfg.max_steps {
        if io.cancelled.load(Ordering::SeqCst) {
            return Ok("Agent stopped.".into());
        }
        let (png, rect) = platform.screenshot_png(None)?;
        let ocr = platform.ocr(&png, rect).unwrap_or_default();
        let prompt = format!(
            "Goal: {goal}\nStep {step_no} of at most {}.\nActions so far:\n{}\nOCR text:\n{}",
            cfg.max_steps,
            if history.is_empty() { "(none)".to_string() } else { history.join("\n") },
            ocr_listing(&ocr, &rect)
        );
        let reply = model.ask(GOAL_SYSTEM, &prompt, Some(&model_png(&png)))?;
        let v = extract_json(&reply).ok_or("the model returned no JSON")?;
        let (say, step) = parse_step(&v, &rect)?;
        if io.cancelled.load(Ordering::SeqCst) {
            return Ok("Agent stopped.".into());
        }
        if !say.is_empty() {
            (io.say)(say);
        }
        match step {
            Step::Done(s) => return Ok(s),
            Step::Ask(q) => return Ok(q),
            Step::Wait(ms) => {
                history.push(format!("{step_no}. waited {ms} ms"));
                std::thread::sleep(Duration::from_millis(ms));
            }
            Step::Input { input, describe } => {
                if cfg.confirm_actions && !(io.approve)(&describe) {
                    return Ok(format!("Stopped: you declined to {describe}."));
                }
                platform.inject(&input)?;
                history.push(format!("{step_no}. {describe}"));
                std::thread::sleep(Duration::from_millis(700));
            }
        }
    }
    Ok("Reached the step limit without finishing.".into())
}

// ---------------------------------------------------------------------------

/// Which part of the window to watch for subtitles / changing text.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Band {
    BottomThird,
    BottomQuarter,
    Full,
}

impl Band {
    pub fn next(self) -> Band {
        match self {
            Band::BottomThird => Band::BottomQuarter,
            Band::BottomQuarter => Band::Full,
            Band::Full => Band::BottomThird,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Band::BottomThird => "bottom third",
            Band::BottomQuarter => "bottom quarter",
            Band::Full => "whole window",
        }
    }
    fn range(self) -> (f64, f64) {
        match self {
            Band::BottomThird => (0.66, 1.0),
            Band::BottomQuarter => (0.75, 1.0),
            Band::Full => (0.0, 1.0),
        }
    }
}

fn normalise(s: &str) -> Vec<char> {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Similarity in 0..=1 from edit distance, over alphanumerics only.
fn similarity(a: &[char], b: &[char]) -> f64 {
    let longest = a.len().max(b.len());
    if longest == 0 {
        return 1.0;
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1; b.len() + 1];
        for (j, cb) in b.iter().enumerate() {
            cur[j + 1] = (prev[j] + usize::from(ca != cb)).min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        prev = cur;
    }
    1.0 - prev[b.len()] as f64 / longest as f64
}

/// Of the newly recognised lines, return only those not already spoken.
/// Tolerates OCR jitter: lines at least 80% similar count as the same.
pub fn new_lines(prev: &[String], now: &[String]) -> Vec<String> {
    now.iter()
        .filter(|line| {
            let n = normalise(line);
            !n.is_empty() && !prev.iter().any(|p| similarity(&n, &normalise(p)) >= 0.8)
        })
        .cloned()
        .collect()
}

pub struct SubtitleReader {
    stop: Arc<AtomicBool>,
    pub band: Arc<Mutex<Band>>,
}

impl SubtitleReader {
    pub fn start(platform: Arc<dyn Platform>, interval_ms: u64, band: Band, say: Box<dyn Fn(String) + Send>) -> SubtitleReader {
        let stop = Arc::new(AtomicBool::new(false));
        let band = Arc::new(Mutex::new(band));
        let (s2, b2) = (stop.clone(), band.clone());
        let _ = std::thread::Builder::new().name("subtitles".into()).spawn(move || {
            let mut last_hash = 0u64;
            let mut last_lines: Vec<String> = vec![];
            let mut errors = 0;
            while !s2.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(interval_ms.max(200)));
                let res = (|| -> Result<(), String> {
                    let (png, rect) = platform.screenshot_png(None)?;
                    let img = png_util::decode(&png)?;
                    let (top, bottom) = b2.lock().unwrap().range();
                    let band_img = png_util::crop_band(&img, top, bottom);
                    let h = png_util::ahash(&band_img);
                    if h == last_hash {
                        return Ok(());
                    }
                    last_hash = h;
                    let band_png = png_util::encode(&band_img)?;
                    let band_rect = Rect { x: rect.x, y: rect.y + rect.h * top, w: rect.w, h: rect.h * (bottom - top) };
                    let lines: Vec<String> = platform.ocr(&band_png, band_rect)?.into_iter().map(|(t, _)| t).collect();
                    let fresh = new_lines(&last_lines, &lines);
                    if !fresh.is_empty() {
                        say(fresh.join(". "));
                    }
                    if !lines.is_empty() {
                        last_lines = lines;
                    }
                    Ok(())
                })();
                match res {
                    Ok(()) => errors = 0,
                    Err(e) => {
                        errors += 1;
                        if errors == 1 {
                            say(format!("Subtitle reader: {e}"));
                        }
                        if errors > 20 {
                            say("Subtitle reader stopped after repeated errors".into());
                            break;
                        }
                    }
                }
            }
        });
        SubtitleReader { stop, band }
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

impl Drop for SubtitleReader {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const WIN: Rect = Rect { x: 100.0, y: 50.0, w: 1000.0, h: 500.0 };

    #[test]
    fn scene_parsing_maps_boxes_to_screen() {
        let v = json!({"summary": "Main menu", "elements": [
            {"label": "Play", "kind": "button", "box": [400, 400, 600, 500]},
            {"label": "", "kind": "button", "box": [0, 0, 1, 1]},
            {"label": "Bad", "box": [1, 2]}
        ]});
        let s = parse_scene(&v, &WIN);
        assert_eq!(s.summary, "Main menu");
        assert_eq!(s.elements.len(), 1);
        let r = s.elements[0].rect;
        assert_eq!((r.x, r.y, r.w, r.h), (500.0, 250.0, 200.0, 50.0));
        assert_eq!(r.center(), (600.0, 275.0));
        assert_eq!(norm_box(&r, &WIN), [400, 400, 600, 500]);
    }

    #[test]
    fn step_parsing() {
        let (say, st) = parse_step(&json!({"say": "Opening options", "action": {"type": "click", "box": [0, 0, 100, 100], "label": "Options"}}), &WIN).unwrap();
        assert_eq!(say, "Opening options");
        assert_eq!(st, Step::Input { input: SyntheticInput::Click { x: 150.0, y: 75.0, button: MouseButton::Left }, describe: "click Options".into() });
        let (_, st) = parse_step(&json!({"action": {"type": "hold", "keys": "w", "ms": 99999}}), &WIN).unwrap();
        assert_eq!(st, Step::Input { input: SyntheticInput::HoldKey { key: "w".into(), millis: 5000 }, describe: "hold w for 5000 milliseconds".into() });
        assert!(parse_step(&json!({"action": {"type": "format_disk"}}), &WIN).is_err());
        assert!(parse_step(&json!({"action": {"type": "click", "box": [5000, 0, 6000, 1]}}), &WIN).is_err());
    }

    #[test]
    fn subtitle_dedup() {
        let prev = vec!["Where are you going?".to_string()];
        let now = vec!["Where are you goinq?".to_string(), "To the castle.".to_string()];
        assert_eq!(new_lines(&prev, &now), vec!["To the castle.".to_string()]);
        assert!(new_lines(&now, &now).is_empty());
        assert_eq!(new_lines(&[], &["  ".to_string(), "Hi".to_string()]), vec!["Hi".to_string()]);
    }

    /// Goal loop against a scripted model and a fake platform.
    #[test]
    fn goal_loop_executes_and_respects_approval() {
        use speechyaap_core::events::EventSink;
        use speechyaap_core::model::Node;
        use speechyaap_core::platform::Battery;
        use speechyaap_core::router::InputRouter;

        struct FakePlatform {
            injected: Mutex<Vec<SyntheticInput>>,
        }
        impl Platform for FakePlatform {
            fn name(&self) -> &'static str {
                "fake"
            }
            fn check_permissions(&self, _: bool) -> Result<(), String> {
                Ok(())
            }
            fn start_events(&self, _: EventSink) -> Result<(), String> {
                Ok(())
            }
            fn start_input(&self, _: Arc<InputRouter>) -> Result<(), String> {
                Ok(())
            }
            fn focused(&self) -> Option<Node> {
                None
            }
            fn foreground_window(&self) -> Option<Node> {
                None
            }
            fn foreground_app(&self) -> String {
                "Game".into()
            }
            fn clipboard_text(&self) -> Option<String> {
                None
            }
            fn set_clipboard_text(&self, _: &str) -> bool {
                false
            }
            fn battery(&self) -> Option<Battery> {
                None
            }
            fn inject(&self, i: &SyntheticInput) -> Result<(), String> {
                self.injected.lock().unwrap().push(i.clone());
                Ok(())
            }
            fn screenshot_png(&self, _: Option<Rect>) -> Result<(Vec<u8>, Rect), String> {
                let img = png_util::Image { width: 4, height: 4, data: vec![0; 64] };
                Ok((png_util::encode(&img)?, WIN))
            }
            fn ocr(&self, _: &[u8], _: Rect) -> Result<Vec<(String, Rect)>, String> {
                Ok(vec![("New Game".into(), Rect { x: 500.0, y: 250.0, w: 200.0, h: 50.0 })])
            }
        }
        struct Script(Mutex<Vec<&'static str>>);
        impl VisionModel for Script {
            fn name(&self) -> String {
                "script".into()
            }
            fn ask(&self, _: &str, prompt: &str, png: Option<&[u8]>) -> Result<String, String> {
                assert!(png.is_some());
                assert!(prompt.contains("\"New Game\" [400,400,600,500]"), "OCR must be passed with normalised boxes: {prompt}");
                Ok(self.0.lock().unwrap().remove(0).to_string())
            }
        }
        let p = FakePlatform { injected: Mutex::new(vec![]) };
        let model = Script(Mutex::new(vec![
            r#"{"say":"Main menu. Starting a new game.","action":{"type":"click","box":[400,400,600,500],"label":"New Game"}}"#,
            r#"{"say":"Game started.","action":{"type":"done","summary":"A new game has started."}}"#,
        ]));
        let said = Arc::new(Mutex::new(vec![]));
        let s2 = said.clone();
        let io = AgentIo {
            say: Box::new(move |s| s2.lock().unwrap().push(s)),
            approve: Box::new(|what| what == "click New Game"),
            cancelled: Arc::new(AtomicBool::new(false)),
        };
        let cfg = AgentConfig::default();
        let out = run_goal("start a new game", &p, &model, &cfg, &io).unwrap();
        assert_eq!(out, "A new game has started.");
        assert_eq!(*p.injected.lock().unwrap(), vec![SyntheticInput::Click { x: 600.0, y: 275.0, button: MouseButton::Left }]);
        assert_eq!(said.lock().unwrap().len(), 2);

        // Declined approval: nothing is injected.
        let p2 = FakePlatform { injected: Mutex::new(vec![]) };
        let model = Script(Mutex::new(vec![r#"{"say":"x","action":{"type":"key","keys":"enter"}}"#]));
        let io = AgentIo { say: Box::new(|_| {}), approve: Box::new(|_| false), cancelled: Arc::new(AtomicBool::new(false)) };
        let out = run_goal("g", &p2, &model, &cfg, &io).unwrap();
        assert!(out.contains("declined"));
        assert!(p2.injected.lock().unwrap().is_empty());
    }
}
