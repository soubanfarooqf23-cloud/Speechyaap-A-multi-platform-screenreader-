//! Speechyaap screen reader.
//!
//! `speechyaap` runs a tiny supervisor that restarts the screen reader if it ever
//! crashes, so a blind user is never left in silence. Diagnostics:
//!
//! ```text
//! speechyaap --say "text"        speak with the configured synth and exit
//! speechyaap --voices            list voices of the configured synth
//! speechyaap --check             report permissions and the selected synth
//! speechyaap --dump-focus        print the focused object and its ancestors
//! speechyaap --keys              print the key command reference
//! speechyaap --ocr               OCR the foreground window
//! speechyaap --describe          AI/OCR description of the foreground window
//! speechyaap --bench             measure event-to-speech latency and memory
//! speechyaap --worker [--synth NAME] [--speech-log FILE] [--no-input] [--exit-after SECS]
//! ```

// Windows: no console window. Speechyaap would read its own log in it (and,
// with the console in front, what it had just said, over and over).
#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod logger;
mod selftest;

use speechyaap_core::LockExt;
use speechyaap_core::config::Config;
use speechyaap_core::events::AppEvent;
use speechyaap_core::keymap::KeyMap;
use speechyaap_core::keys::{Gesture, Key};
use speechyaap_core::platform::Platform;
use speechyaap_core::router::{InputRouter, RouterConfig};
use speechyaap_core::speech::{Priority, SpeechManager, Synth};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

fn arg_value(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned())
}

/// Windows: Eloquence is the default voice. With no engine set up yet, use
/// an Eloquence add-on file the user downloaded (such as IBMTTS), copied
/// into Speechyaap's own folder, so it works without NVDA.
fn auto_install_eloquence(cfg: &Config) {
    use speechyaap_speech::eci_install;
    if !cfg!(windows) || !matches!(cfg.speech.synth.as_str(), "auto" | "eloquence") || !cfg.speech.eci_library.is_empty() {
        return;
    }
    if speechyaap_speech::eci::find_library("").is_some() {
        return;
    }
    if let Some(src) = eci_install::find_addon_file() {
        match eci_install::install(&src) {
            Ok(lib) => log::info!("Eloquence installed from {} ({})", src.display(), lib.display()),
            Err(e) => log::warn!("Eloquence add-on {}: {e}", src.display()),
        }
    }
}

/// Run from a command prompt, print there as a console program would.
#[cfg(windows)]
fn attach_parent_console() {
    #[link(name = "kernel32")]
    extern "system" {
        fn AttachConsole(pid: u32) -> i32;
    }
    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn main() {
    #[cfg(windows)]
    attach_parent_console();
    let args: Vec<String> = std::env::args().collect();
    let has = |f: &str| args.iter().any(|a| a == f);
    logger::init(has("--verbose"));
    let cfg_path = arg_value(&args, "--config").map(Into::into).unwrap_or_else(Config::default_path);
    let (mut cfg, cfg_err) = Config::load(&cfg_path);
    if let Some(s) = arg_value(&args, "--synth") {
        cfg.speech.synth = s;
    }

    if let Some(i) = args.iter().position(|a| a == "--install-eloquence") {
        // speechyaap --install-eloquence [IBMTTS.nvda-addon | folder | eci.dll]
        let src = args.get(i + 1).filter(|a| !a.starts_with("--")).map(std::path::PathBuf::from)
            .or_else(speechyaap_speech::eci_install::find_addon_file);
        let Some(src) = src else {
            eprintln!("No Eloquence add-on found in Downloads, Desktop or Documents. Give its path: speechyaap --install-eloquence FILE");
            std::process::exit(1);
        };
        match speechyaap_speech::eci_install::install(&src) {
            Ok(lib) => println!("Eloquence installed from {} into {}", src.display(), lib.parent().unwrap_or(&lib).display()),
            Err(e) => {
                eprintln!("Could not install Eloquence: {e}");
                std::process::exit(1);
            }
        }
        return;
    }
    if let Some(text) = arg_value(&args, "--say") {
        let m = SpeechManager::new(speechyaap_speech::create(&cfg.speech));
        let t0 = Instant::now();
        m.speak(text, Priority::Normal);
        std::thread::sleep(Duration::from_millis(200));
        m.wait_idle(Duration::from_secs(60));
        eprintln!("spoke in {:?}", t0.elapsed());
        return;
    }
    if let Some(out) = arg_value(&args, "--say-to-wav") {
        // speechyaap --say-to-wav out.wav "text": the bundled natural voice, no sound card needed.
        let text = args.last().cloned().unwrap_or_default();
        let t0 = Instant::now();
        match speechyaap_speech::neural::render(&text) {
            Ok((samples, rate)) => {
                let pcm: Vec<i16> = samples.iter().map(|v| (v.clamp(-1.0, 1.0) * i16::MAX as f32) as i16).collect();
                let wav = speechyaap_platform::sounds::wav_bytes_at(&pcm, rate);
                let ok = std::fs::write(&out, wav).is_ok();
                println!("{} {:.2} s of audio at {rate} Hz in {:?}{}", if ok { "wrote" } else { "FAILED to write" }, pcm.len() as f64 / rate as f64, t0.elapsed(), if ok { format!(" -> {out}") } else { String::new() });
            }
            Err(e) => {
                eprintln!("neural voice error: {e}");
                std::process::exit(1);
            }
        }
        return;
    }
    if let Some(list) = arg_value(&args, "--install-voice") {
        // speechyaap --install-voice fr,ur,ar: download natural voices now.
        let mut failed = false;
        for lang in list.split(',').map(str::trim).filter(|l| !l.is_empty()) {
            match speechyaap_speech::voices::install(lang) {
                Ok(p) => println!("{}: installed at {}", speechyaap_core::speech::lang::name(lang), p.display()),
                Err(e) => {
                    println!("{lang}: {e}");
                    failed = true;
                }
            }
        }
        std::process::exit(if failed { 1 } else { 0 });
    }
    if has("--voices") {
        let s = speechyaap_speech::create(&cfg.speech);
        println!("synth: {} (current voice {})", s.name(), s.voice());
        for v in s.voices() {
            println!("{}\t{}\t{}", v.id, v.name, v.language);
        }
        return;
    }
    if has("--keys") {
        print!("{}", keys_reference());
        return;
    }
    if has("--check") {
        let p = speechyaap_platform::create(&cfg);
        let s = speechyaap_speech::create(&cfg.speech);
        println!("platform: {}", p.name());
        println!("synth: {} / voice {}", s.name(), s.voice());
        match p.check_permissions(has("--prompt")) {
            Ok(()) => {
                println!("accessibility permission: granted");
                log::info!("check: accessibility granted");
            }
            Err(e) => {
                println!("accessibility permission: MISSING\n  {e}");
                log::info!("check: accessibility missing");
            }
        }
        println!("config: {}", cfg_path.display());
        println!("ai agent: {}", speechyaap_agent::providers::from_config(&cfg.agent).map(|m| m.name()).unwrap_or_else(|| "no API key (on-device OCR only)".into()));
        return;
    }
    if has("--dump-browse") || has("--dump-window") {
        // Print the browse-mode buffer of the frontmost window's web page.
        let p = speechyaap_platform::create(&cfg);
        if let Err(e) = p.check_permissions(false) {
            eprintln!("{e}");
            std::process::exit(2);
        }
        fn find(n: &speechyaap_core::model::Node, d: u32) -> Option<speechyaap_core::model::Node> {
            for c in n.children() {
                if c.info().role == speechyaap_core::model::Role::WebArea {
                    return Some(c);
                }
                if d > 0 {
                    if let Some(f) = find(&c, d - 1) {
                        return Some(f);
                    }
                }
            }
            None
        }
        // --dump-window: the whole front window, as reading mode sees an app.
        let window = has("--dump-window");
        let Some(doc) = p.foreground_window().and_then(|w| if window { Some(w) } else { find(&w, 12) }) else {
            println!("no web page in the front window");
            return;
        };
        let t0 = Instant::now();
        let b = speechyaap_core::browse::BrowseBuffer::build(&doc);
        println!("{} items in {:?}", b.items.len(), t0.elapsed());
        let o = speechyaap_core::speech::gen::SpeechOptions::default();
        if let Ok(probe) = std::env::var("SPEECHYAAP_DUMP_PARENT").or_else(|_| std::env::var("LUMEN_DUMP_PARENT")) {
            for it in b.items.iter().filter(|it| it.info.name.contains(probe.as_str())) {
                if let Some(p) = it.node.as_ref().and_then(|n| n.parent()) {
                    println!("parent of {:?}:\n{}", it.info.name, p.dev_info().lines().take(4).collect::<Vec<_>>().join("\n"));
                }
            }
        }
        for (i, it) in b.items.iter().enumerate() {
            println!("{i:3} {}{:?}{} ({}) {:?} | {}", "  ".repeat(it.depth as usize), it.info.role, if it.marker { "*" } else { "" }, it.info.role_text, it.cell, b.line_text(i, &o));
        }
        return;
    }
    if has("--dump-focus") {
        let p = speechyaap_platform::create(&cfg);
        if let Err(e) = p.check_permissions(false) {
            eprintln!("{e}");
            std::process::exit(2);
        }
        println!("app: {}", p.foreground_app());
        println!("window: {:?}", p.foreground_window().map(|w| w.info().name));
        let mut cur = p.focused();
        let mut depth = 0;
        while let Some(n) = cur {
            let i = n.info();
            println!("{}{:?} name={:?} value={:?} states={:?}", "  ".repeat(depth), i.role, i.name, i.value.chars().take(60).collect::<String>(), i.states);
            cur = n.parent();
            depth += 1;
            if depth > 30 {
                break;
            }
        }
        return;
    }
    if has("--ocr") || has("--describe") {
        let p = speechyaap_platform::create(&cfg);
        let t0 = Instant::now();
        if has("--ocr") {
            match p.screenshot_png(None).and_then(|(png, r)| p.ocr(&png, r)) {
                Ok(lines) => {
                    for (t, r) in &lines {
                        println!("[{:.0},{:.0} {:.0}x{:.0}] {t}", r.x, r.y, r.w, r.h);
                    }
                    eprintln!("{} lines in {:?}", lines.len(), t0.elapsed());
                }
                Err(e) => eprintln!("error: {e}"),
            }
        } else {
            let model = speechyaap_agent::providers::from_config(&cfg.agent);
            match speechyaap_agent::describe(p.as_ref(), model.as_deref()) {
                Ok(s) => {
                    println!("{} ({})", s.summary, s.source);
                    for e in s.elements {
                        println!("- {} [{}] at {:.0},{:.0}", e.label, e.kind, e.rect.x, e.rect.y);
                    }
                    eprintln!("in {:?}", t0.elapsed());
                }
                Err(e) => eprintln!("error: {e}"),
            }
        }
        return;
    }
    #[cfg(any(target_os = "macos", windows))]
    if let Some(spec) = arg_value(&args, "--send-keys") {
        #[cfg(target_os = "macos")]
        let r = speechyaap_platform::macos::system::send_test_keys(&spec);
        #[cfg(windows)]
        let r = speechyaap_platform::windows::system::send_test_keys(&spec);
        if let Err(e) = r {
            log::error!("send-keys: {e}");
        }
        return;
    }
    if has("--selftest") {
        let audible = has("--audible").then(|| speechyaap_speech::create(&cfg.speech));
        let r = selftest::run(audible);
        println!("\n{} passed, {} failed", r.passed, r.failed.len());
        std::process::exit(if r.failed.is_empty() { 0 } else { 1 });
    }
    if let Some(path) = arg_value(&args, "--ocr-file") {
        let p = speechyaap_platform::create(&cfg);
        let png = std::fs::read(&path).unwrap_or_default();
        let (w, h) = speechyaap_platform::png_util::decode(&png).map(|i| (i.width as f64, i.height as f64)).unwrap_or((1.0, 1.0));
        let t0 = Instant::now();
        match p.ocr(&png, speechyaap_core::model::Rect { x: 0.0, y: 0.0, w, h }) {
            Ok(lines) => {
                for (t, r) in &lines {
                    println!("[{:.0},{:.0}] {t}", r.x, r.y);
                }
                eprintln!("{} lines in {:?}", lines.len(), t0.elapsed());
            }
            Err(e) => eprintln!("error: {e}"),
        }
        return;
    }
    if has("--sounds") {
        let s = SpeechManager::new(speechyaap_speech::create(&cfg.speech));
        for e in speechyaap_core::platform::Earcon::ALL {
            s.speak(format!("{e:?}"), Priority::Normal);
            s.wait_idle(Duration::from_secs(5));
            speechyaap_platform::sounds::play(*e);
            std::thread::sleep(Duration::from_millis(700));
        }
        return;
    }
    if has("--bench") {
        bench(&cfg);
        return;
    }
    if has("--worker") {
        std::process::exit(worker(cfg, cfg_path, cfg_err, &args));
    }
    supervise(&args);
}

/// Restart the worker if it crashes (exit code other than 0); code 3 = restart request.
fn supervise(args: &[String]) {
    // Development: run a freshly built worker under a signed, permission-granted
    // app bundle (macOS ties permissions to the bundle's main executable).
    let exe = std::env::var_os("SPEECHYAAP_WORKER").or_else(|| std::env::var_os("LUMEN_WORKER"))
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_file())
        .unwrap_or_else(|| std::env::current_exe().expect("current exe"));
    let passthrough: Vec<String> = args.iter().skip(1).cloned().collect();
    let mut crashes: Vec<Instant> = vec![];
    let mut restarted = false;
    let mut over_budget = 0u32;
    loop {
        let mut cmd = std::process::Command::new(&exe);
        cmd.arg("--worker").args(&passthrough).env("SPEECHYAAP_PARENT", std::process::id().to_string());
        if restarted {
            cmd.arg("--recovered");
        }
        let started = Instant::now();
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                eprintln!("cannot start worker: {e}");
                os_speak("Speechyaap could not start.");
                return;
            }
        };
        let child_pid = child.id();
        let status = match child.wait() {
            Ok(s) => s,
            Err(e) => {
                eprintln!("cannot wait for worker: {e}");
                os_speak("Speechyaap could not start.");
                return;
            }
        };
        match status.code() {
            Some(0) => return,
            Some(2) => return, // configuration/permission problem already spoken
            Some(3) => {
                restarted = false;
                continue;
            }
            _ if replaced_by_another(child_pid) => {
                log::warn!("worker was replaced by a newer Speechyaap; not restarting");
                return;
            }
            _ => {
                log::error!("worker exited abnormally ({status}); restarting");
                if started.elapsed() >= Duration::from_secs(60) {
                    crashes.clear();
                    over_budget = 0;
                }
                crashes.retain(|t| t.elapsed() < Duration::from_secs(60));
                crashes.push(Instant::now());
                if crashes.len() > 5 {
                    let secs = backoff_secs(over_budget);
                    over_budget += 1;
                    log::error!("too many crashes in a minute; restarting in {secs} s");
                    os_speak(&format!("Speechyaap stopped unexpectedly. Restarting in {secs} seconds."));
                    std::thread::sleep(Duration::from_secs(secs));
                }
                restarted = true;
            }
        }
    }
}

/// Seconds to wait before the n-th (0-based) restart past the crash budget:
/// 2, 4, 8 ... capped at 60.
fn backoff_secs(n: u32) -> u64 {
    (2u64 << n.min(5)).min(60)
}

/// Say `text` with the OS's own speech, independent of our synth.
/// Fire and forget: never blocks, errors ignored.
fn os_speak(text: &str) {
    use std::process::{Command, Stdio};
    #[cfg(any(target_os = "macos", windows))]
    let quiet = |c: &mut Command| { let _ = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn(); };
    #[cfg(target_os = "macos")]
    quiet(Command::new("say").arg(text));
    #[cfg(windows)]
    {
        // CREATE_NO_WINDOW: a console window would take focus from the user's app.
        use std::os::windows::process::CommandExt;
        quiet(Command::new("powershell").creation_flags(0x0800_0000).args(["-NoProfile", "-Command", &format!(
            "Add-Type -AssemblyName System.Speech; (New-Object System.Speech.Synthesis.SpeechSynthesizer).Speak('{}')", text.replace('\'', "''"))]));
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let spd = Command::new("spd-say").arg(text).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
        if spd.is_err() {
            for e in ["espeak-ng", "espeak"] {
                if Command::new(e).arg(text).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().is_ok() {
                    break;
                }
            }
        }
    }
}

/// Synth wrapper that also appends every utterance to a file (`--speech-log`),
/// used by the end-to-end tests.
struct LoggingSynth {
    inner: Box<dyn Synth>,
    file: Mutex<std::fs::File>,
    /// Language of the following utterances ("" = the user's own).
    lang: String,
}

impl Synth for LoggingSynth {
    fn name(&self) -> &str {
        self.inner.name()
    }
    fn speak(&mut self, text: &str) {
        use std::io::Write;
        if std::env::var_os("SPEECHYAAP_LOG_TIMES").or_else(|| std::env::var_os("LUMEN_LOG_TIMES")).is_some() {
            let _ = writeln!(self.file.lock_ok(), "[{}] {text}", chrono::Local::now().format("%H:%M:%S%.3f"));
            return self.inner.speak(text);
        }
        if self.lang.is_empty() {
            let _ = writeln!(self.file.lock_ok(), "{text}");
        } else {
            let _ = writeln!(self.file.lock_ok(), "[{}] {text}", self.lang);
        }
        self.inner.speak(text)
    }
    fn set_language(&mut self, lang: &str) -> bool {
        self.lang = lang.to_string();
        self.inner.set_language(lang)
    }
    fn cancel(&mut self) {
        self.inner.cancel()
    }
    fn is_speaking(&self) -> bool {
        self.inner.is_speaking()
    }
    fn voices(&self) -> Vec<speechyaap_core::speech::VoiceInfo> {
        self.inner.voices()
    }
    fn set_voice(&mut self, id: &str) -> bool {
        self.inner.set_voice(id)
    }
    fn voice(&self) -> String {
        self.inner.voice()
    }
    fn set_rate(&mut self, r: u8) {
        self.inner.set_rate(r)
    }
    fn set_pitch(&mut self, p: u8) {
        self.inner.set_pitch(p)
    }
    fn set_volume(&mut self, v: u8) {
        self.inner.set_volume(v)
    }
    fn pause(&mut self, p: bool) {
        self.inner.pause(p)
    }
}

fn worker(cfg: Config, cfg_path: std::path::PathBuf, cfg_err: Option<String>, args: &[String]) -> i32 {
    let has = |f: &str| args.iter().any(|a| a == f);
    let t_start = Instant::now();
    if let Some(part) = arg_value(args, "--dump-shell") {
        // Diagnostics: the Dock, menu bar or status menu items, as roles and
        // names (these are the system's own labels, not user content).
        let p = speechyaap_platform::create(&cfg);
        let lines: Vec<String> = p.shell_items(&part).iter().map(|n| { let i = n.info(); format!("{:?} | {} | {} | {}", i.role, i.name, i.description, i.value) }).collect();
        let _ = std::fs::write(arg_value(args, "--out").unwrap_or_else(|| "/dev/stdout".into()), lines.join("\n"));
        return 0;
    }
    if let Some(out) = arg_value(args, "--dump-tree") {
        // Structure of the front window's accessibility tree for diagnosing
        // apps that are hard to explore. Text is redacted to its length, so
        // a dump of a chat or mail app reveals no messages.
        let p = speechyaap_platform::create(&cfg);
        let mut lines = vec![];
        fn walk(n: &speechyaap_core::model::Node, depth: usize, lines: &mut Vec<String>, budget: &mut usize) {
            if *budget == 0 || depth > 40 {
                return;
            }
            *budget -= 1;
            let i = n.info();
            let kids = n.children();
            let actions = n.dev_info().lines().find_map(|l| l.strip_prefix("actions: ").map(str::to_string)).unwrap_or_default();
            lines.push(format!(
                "{}{:?} [{}] name:{} value:{} desc:{} states:{:#x} kids:{}{} actions:[{}]",
                "  ".repeat(depth),
                i.role,
                i.role_text,
                i.name.chars().count(),
                i.value.chars().count(),
                i.description.chars().count(),
                i.states.0,
                kids.len(),
                if i.bounds.is_some() { "" } else { " nobounds" },
                actions
            ));
            for k in kids.iter().take(60) {
                walk(k, depth + 1, lines, budget);
            }
        }
        let mut budget = 3000;
        match p.foreground_window() {
            Some(w) => walk(&w, 0, &mut lines, &mut budget),
            None => lines.push("no foreground window".into()),
        }
        let _ = std::fs::write(&out, lines.join("\n"));
        return 0;
    }
    #[cfg(target_os = "macos")]
    if let Some(pid) = arg_value(args, "--dump-pid").and_then(|p| p.parse::<i32>().ok()) {
        // Like --dump-tree, for an app in the background (no focus change),
        // with the time each node's info and children took to read.
        use speechyaap_core::model::Node;
        let app: Node = std::sync::Arc::new(speechyaap_platform::macos::ax::application(pid));
        let mut lines = vec![];
        fn walk(n: &Node, depth: usize, lines: &mut Vec<String>, budget: &mut usize, total: &mut u128) {
            if *budget == 0 || depth > 40 {
                return;
            }
            *budget -= 1;
            let t = Instant::now();
            let i = n.info();
            let ti = t.elapsed().as_micros();
            let t = Instant::now();
            let kids = n.children();
            let tk = t.elapsed().as_micros();
            *total += ti + tk;
            lines.push(format!(
                "{}{:?} [{}] name:{} value:{} desc:{} states:{:#x} kids:{} info:{}us kids:{}us",
                "  ".repeat(depth), i.role, i.role_text, i.name.chars().count(), i.value.chars().count(),
                i.description.chars().count(), i.states.0, kids.len(), ti, tk
            ));
            for k in kids.iter().take(80) {
                walk(k, depth + 1, lines, budget, total);
            }
        }
        let (mut budget, mut total) = (4000, 0u128);
        let t = Instant::now();
        walk(&app, 0, &mut lines, &mut budget, &mut total);
        // Descriptions shared by 3+ nodes are the app's own UI text (hints),
        // never a person's content: list those so verbose hints can be found.
        fn descs(n: &Node, depth: usize, m: &mut std::collections::HashMap<String, usize>) {
            if depth > 30 {
                return;
            }
            let d = n.info().description;
            if !d.is_empty() {
                *m.entry(d).or_default() += 1;
            }
            for k in n.children().iter().take(80) {
                descs(k, depth + 1, m);
            }
        }
        let mut m = Default::default();
        descs(&app, 0, &mut m);
        if let Some(w) = app.children().into_iter().find(|k| k.info().role == speechyaap_core::model::Role::Window) {
            for _ in 0..3 {
                let t = Instant::now();
                let b = speechyaap_core::browse::BrowseBuffer::build(&w);
                lines.push(format!("browse build: {} items in {} ms", b.items.len(), t.elapsed().as_millis()));
            }
        }
        for (d, c) in m.iter().filter(|(_, c)| **c >= 3) {
            lines.push(format!("shared description x{c}: {d}"));
        }
        lines.push(format!("nodes: {} wall: {} ms ax: {} ms", 4000 - budget, t.elapsed().as_millis(), total / 1000));
        let _ = std::fs::write(arg_value(args, "--out").unwrap_or_else(|| "/dev/stdout".into()), lines.join("\n"));
        return 0;
    }
    #[cfg(target_os = "macos")]
    if let Some(out) = arg_value(args, "--call-check") {
        // Is a video call open in Chrome? (yes/no only; titles not stored)
        let pid = std::process::Command::new("/usr/bin/pgrep").args(["-x", "Google Chrome"]).output().ok().and_then(|o| String::from_utf8(o.stdout).ok()).and_then(|s| s.lines().next().and_then(|l| l.trim().parse::<i32>().ok()));
        let call = pid.is_some_and(|pid| {
            let app = speechyaap_platform::macos::ax::application(pid);
            app.get("AXWindows").map(|ws| ws.array().into_iter().filter(|w| w.is_element()).any(|el| {
                let t = speechyaap_platform::macos::ax::MacNode { el }.get_string("AXTitle").to_lowercase();
                ["meet", "zoom", "teams", "call", "microphone recording", "camera recording"].iter().any(|k| t.contains(k))
            })).unwrap_or(false)
        });
        let _ = std::fs::write(&out, if call { "call" } else { "no call" });
        return 0;
    }
    if let Some(out) = arg_value(args, "--activate-test") {
        // Diagnostic: how a button in the front window responds to each way
        // of activating it. Only buttons the app marks as already read
        // (custom action "Unread") are used, so no read receipts are sent.
        // Output is structural only (node counts), never names or text.
        let p = speechyaap_platform::create(&cfg);
        let Some(win) = p.foreground_window() else { return 0 };
        fn count(n: &speechyaap_core::model::Node, d: u32) -> usize {
            if d > 30 {
                return 0;
            }
            1 + n.children().iter().map(|c| count(c, d + 1)).sum::<usize>()
        }
        fn sig(win: &speechyaap_core::model::Node) -> String {
            // Selected rows plus node count: changes when another chat opens.
            let mut sel = vec![];
            fn walk(n: &speechyaap_core::model::Node, sel: &mut Vec<usize>, i: &mut usize, d: u32) {
                if d > 30 {
                    return;
                }
                *i += 1;
                if n.info().states.contains(speechyaap_core::model::States::SELECTED) {
                    sel.push(*i);
                }
                for c in n.children() {
                    walk(&c, sel, i, d + 1);
                }
            }
            let mut i = 0;
            walk(win, &mut sel, &mut i, 0);
            format!("{} nodes, selected at {:?}", count(win, 0), sel)
        }
        let mut read_chats = vec![];
        let mut stack = vec![win.clone()];
        while let Some(n) = stack.pop() {
            if n.dev_info().lines().any(|l| l.starts_with("actions:") && l.contains("Name:\u{200e}Unread")) {
                read_chats.push(n.clone());
            }
            stack.extend(n.children().into_iter().rev());
        }
        let mut lines = vec![format!("{} already-read chats; before: {}", read_chats.len(), sig(&win))];
        type ActivationMethod<'a> = (&'static str, &'a dyn Fn(&speechyaap_core::model::Node) -> bool);
        let methods: [ActivationMethod<'_>; 3] = [
            ("activate (AXPress)", &|n| n.activate()),
            ("set_focus + activate", &|n| {
                n.set_focus();
                n.activate()
            }),
            ("mouse click", &|n| match n.info().bounds {
                Some(b) => {
                    let (x, y) = b.center();
                    p.inject(&speechyaap_core::platform::SyntheticInput::Click { x, y, button: speechyaap_core::platform::MouseButton::Left }).is_ok()
                }
                None => false,
            }),
        ];
        for (k, (name, f)) in methods.iter().enumerate() {
            let Some(n) = read_chats.get(k + 1) else { break };
            let ok = f(n);
            std::thread::sleep(Duration::from_millis(1500));
            lines.push(format!("{name}: returned {ok}; after: {}", sig(&win)));
        }
        let _ = std::fs::write(&out, lines.join("\n"));
        return 0;
    }
    // One Speechyaap at a time: two would read and handle every key twice.
    take_over_running_worker(&Config::default_path());
    auto_install_eloquence(&cfg);
    let mut synth = speechyaap_speech::create(&cfg.speech);
    if let Some(p) = arg_value(args, "--speech-log") {
        match std::fs::OpenOptions::new().create(true).append(true).open(&p) {
            Ok(f) => synth = Box::new(LoggingSynth { inner: synth, file: Mutex::new(f), lang: String::new() }),
            Err(e) => log::warn!("speech log {p}: {e}"),
        }
    }
    let speech = Arc::new(SpeechManager::new(synth));
    if cfg.speech.auto_language {
        speech.set_auto_language(Some(cfg.speech.language.clone()));
    }
    let platform: Arc<dyn Platform> = Arc::from(speechyaap_platform::create(&cfg));
    {
        let p = platform.clone();
        *speech.beep.lock_ok() = Some(Box::new(move || p.beep(880, 30)));
    }

    if let Some(e) = cfg_err {
        speech.speak(e, Priority::Normal);
    }
    if let Err(e) = platform.check_permissions(true) {
        log::error!("{e}");
        speech.speak(e, Priority::Normal);
        speech.wait_idle(Duration::from_secs(30));
        return 2;
    }

    let (tx, rx) = mpsc::channel::<AppEvent>();
    let mut speechyaap_keys = vec![];
    if cfg.keyboard.use_capslock {
        speechyaap_keys.push(Key::CapsLock);
    }
    if cfg.keyboard.use_insert {
        speechyaap_keys.extend([Key::Insert, Key::NumpadDelete]);
    }
    let router_cfg = RouterConfig { speechyaap_keys, ctrl_alt_is_speechyaap: cfg!(target_os = "macos") && cfg.keyboard.use_ctrl_option, ..Default::default() };
    let mut keymap = KeyMap::defaults();
    for e in keymap.apply_overrides(&cfg.keyboard.bindings) {
        log::warn!("key binding: {e}");
    }
    let router = Arc::new(InputRouter::new(keymap, router_cfg, tx.clone()));

    if let Err(e) = platform.start_events(tx.clone()) {
        log::error!("events: {e}");
    }
    if !has("--no-input") {
        if let Err(e) = platform.start_input(router.clone()) {
            log::error!("input: {e}");
            speech.speak(format!("Keyboard commands unavailable: {e}"), Priority::Normal);
        }
    }
    platform.set_follow_mouse(cfg.general.follow_mouse);

    // Graceful shutdown on Ctrl+C / SIGTERM restores CapsLock mapping and gamma.
    install_signal_handler(tx.clone());
    exit_with_parent(tx.clone(), Config::default_path().parent().map(|d| d.join("speechyaap.pid")));
    // The event loop stuck for 20 s: restart (the supervisor restarts on code 1).
    let wd_router = router.clone();
    let _ = std::thread::Builder::new().name("loop-watchdog".into()).spawn(move || loop {
        std::thread::sleep(Duration::from_secs(1));
        if wd_router.busy_longer_than(Duration::from_secs(20)) {
            log::error!("event loop stalled for 20 s; exiting so the supervisor restarts it");
            std::process::exit(1);
        }
    });
    if let Some(secs) = arg_value(args, "--exit-after").and_then(|s| s.parse::<u64>().ok()) {
        let t = tx.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(secs));
            let _ = t.send(AppEvent::Quit);
        });
    }

    if let Some(p) = arg_value(args, "--key-script") {
        run_key_script(p, router.clone(), platform.clone());
    }

    let mut app = app::App::new(cfg, cfg_path, speech.clone(), platform.clone(), router, tx);
    app.apply_speech_settings();
    app.sound(speechyaap_core::platform::Earcon::Start);
    if app.cfg.general.announce_startup {
        let msg = if has("--recovered") { "Speechyaap recovered from an error and is running again" } else { "Speechyaap started" };
        speech.speak(msg, Priority::Normal);
    }
    log::info!("Speechyaap {} ready in {:?}", speechyaap_core::VERSION, t_start.elapsed());
    let code = app.run(rx);
    platform.stop();
    speech.wait_idle(Duration::from_secs(2));
    speech.shutdown();
    code
}

/// `--key-script FILE`: press keys exactly as a user would, through the same
/// router the OS keyboard hook uses (end-to-end tests on CI machines, where
/// grabbing the real keyboard is impossible). One gesture per line, or
/// `sleep <ms>`; keys the router passes through are sent to the app.
fn run_key_script(path: String, router: Arc<InputRouter>, platform: Arc<dyn Platform>) {
    std::thread::spawn(move || {
        let Ok(script) = std::fs::read_to_string(&path) else { return log::error!("key script {path} not readable") };
        for line in script.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            if let Some(ms) = line.strip_prefix("sleep ").and_then(|v| v.trim().parse::<u64>().ok()) {
                std::thread::sleep(Duration::from_millis(ms));
                continue;
            }
            let Ok(g) = line.parse::<Gesture>() else {
                log::warn!("key script: bad gesture {line}");
                continue;
            };
            let d = router.simulate(&g);
            log::info!("key script: {line} -> {d:?}");
            if d == speechyaap_core::router::Decision::Pass {
                let _ = platform.inject(&speechyaap_core::platform::SyntheticInput::Key(line.to_string()));
            }
            std::thread::sleep(Duration::from_millis(700));
        }
    });
}

static SIGNAL_TX: Mutex<Option<mpsc::Sender<AppEvent>>> = Mutex::new(None);

#[cfg(unix)]
fn install_signal_handler(tx: mpsc::Sender<AppEvent>) {
    static ASKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    extern "C" fn on_signal(_: i32) {
        // Async-signal-safe: only an atomic store; the watchdog thread sends Quit.
        ASKED.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    extern "C" {
        fn signal(sig: i32, handler: extern "C" fn(i32)) -> usize;
    }
    *SIGNAL_TX.lock_ok() = Some(tx);
    // Asked to quit: always gone within 2 seconds, even if the event loop
    // is stuck in a slow app, so a new Speechyaap never waits on this one.
    let _ = std::thread::Builder::new().name("quit-watchdog".into()).spawn(|| {
        while !ASKED.load(std::sync::atomic::Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(50));
        }
        if let Some(t) = SIGNAL_TX.lock_ok().as_ref() {
            let _ = t.send(AppEvent::Quit);
        }
        std::thread::sleep(Duration::from_secs(2));
        std::process::exit(0);
    });
    unsafe {
        signal(2, on_signal); // SIGINT
        signal(15, on_signal); // SIGTERM
    }
}

#[cfg(unix)]
extern "C" {
    fn getppid() -> i32;
    fn getpid() -> i32;
    fn kill(pid: i32, sig: i32) -> i32;
    fn flock(fd: i32, op: i32) -> i32;
}

/// Another live Speechyaap worker has registered itself (it replaced ours).
/// `exited` is the pid of the child that just exited (a reused pid may match).
fn replaced_by_another(exited: u32) -> bool {
    #[cfg(not(unix))]
    let _ = exited;
    #[cfg(unix)]
    {
        let pid_file = speechyaap_core::config::Config::default_path().parent().map(|d| d.join("speechyaap.pid"));
        let other = pid_file.and_then(|p| std::fs::read_to_string(p).ok()).and_then(|s| s.trim().parse::<i32>().ok());
        return other.is_some_and(|p| p > 1 && p as u32 != exited && unsafe { kill(p, 0) } == 0 && is_worker_process(p));
    }
    #[allow(unreachable_code)]
    false
}

/// The process is really a Speechyaap `--worker` (guards against pid reuse).
#[cfg(unix)]
fn is_worker_process(pid: i32) -> bool {
    std::process::Command::new("ps").args(["-o", "command=", "-p", &pid.to_string()]).output()
        .is_ok_and(|o| { let c = String::from_utf8_lossy(&o.stdout); c.contains("speechyaap") && c.contains("--worker") })
}

/// Ask a worker that is still running (an earlier start, or one whose
/// launcher was killed) to quit, and wait for it; then record this one.
#[cfg(unix)]
fn take_over_running_worker(cfg_path: &std::path::Path) {
    let Some(dir) = cfg_path.parent() else { return };
    let pid_file = dir.join("speechyaap.pid");
    let me = unsafe { getpid() };
    // Serialise simultaneous starts; released when `_lock` drops (or on exit).
    let _ = std::fs::create_dir_all(dir);
    let _lock = std::fs::OpenOptions::new().create(true).write(true).truncate(false).open(dir.join("speechyaap.pid.lock")).ok().inspect(|f| {
        use std::os::fd::AsRawFd;
        unsafe { flock(f.as_raw_fd(), 2) }; // LOCK_EX
    });
    if let Some(old) = std::fs::read_to_string(&pid_file).ok().and_then(|s| s.trim().parse::<i32>().ok()).filter(|&p| p > 1 && p != me) {
        // Only a process that is really a Speechyaap worker.
        if is_worker_process(old) {
            log::warn!("another Speechyaap worker ({old}) is running; asking it to quit");
            unsafe { kill(old, 15) };
            let t0 = Instant::now();
            while t0.elapsed() < Duration::from_secs(3) && unsafe { kill(old, 0) } == 0 {
                std::thread::sleep(Duration::from_millis(50));
            }
            if unsafe { kill(old, 0) } == 0 {
                unsafe { kill(old, 9) };
            }
        }
    }
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(&pid_file, me.to_string());
}

/// Windows: the same as on macOS and Linux. Speechyaap has no window there,
/// so starting it twice is easy; two workers would each hook the keyboard and
/// speak everything twice. The running one is asked to quit (a named event it
/// waits on), then stopped if it does not, and this one is recorded.
#[cfg(windows)]
fn take_over_running_worker(cfg_path: &std::path::Path) {
    use win::*;
    let Some(dir) = cfg_path.parent() else { return };
    let pid_file = dir.join("speechyaap.pid");
    let me = std::process::id();
    if let Some(old) = std::fs::read_to_string(&pid_file).ok().and_then(|s| s.trim().parse::<u32>().ok()).filter(|&p| p != 0 && p != me) {
        let name = speechyaap_platform::windows::system::process_name(old).to_lowercase();
        if name == "speechyaap" || name == "lumen" {
            log::warn!("another Speechyaap worker ({old}) is running; asking it to quit");
            unsafe {
                let ev = OpenEventW(EVENT_MODIFY_STATE | SYNCHRONIZE, 0, quit_event_name(old).as_ptr());
                if !ev.is_null() {
                    SetEvent(ev);
                    CloseHandle(ev);
                }
                let h = OpenProcess(SYNCHRONIZE | PROCESS_TERMINATE, 0, old);
                if !h.is_null() {
                    if WaitForSingleObject(h, 3000) != 0 {
                        log::warn!("worker {old} did not quit; stopping it");
                        TerminateProcess(h, 0);
                        WaitForSingleObject(h, 2000);
                    }
                    CloseHandle(h);
                }
            }
        }
    }
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(&pid_file, me.to_string());
}

#[cfg(not(any(unix, windows)))]
fn take_over_running_worker(_cfg_path: &std::path::Path) {}

/// Hand-declared kernel32 calls for single-instance and parent watching.
#[cfg(windows)]
mod win {
    pub type Handle = *mut core::ffi::c_void;
    pub const SYNCHRONIZE: u32 = 0x0010_0000;
    pub const EVENT_MODIFY_STATE: u32 = 0x0002;
    pub const PROCESS_TERMINATE: u32 = 0x0001;
    pub const INFINITE: u32 = 0xFFFF_FFFF;
    #[link(name = "kernel32")]
    extern "system" {
        pub fn CreateEventW(attrs: *const core::ffi::c_void, manual: i32, initial: i32, name: *const u16) -> Handle;
        pub fn OpenEventW(access: u32, inherit: i32, name: *const u16) -> Handle;
        pub fn SetEvent(h: Handle) -> i32;
        pub fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
        pub fn TerminateProcess(h: Handle, code: u32) -> i32;
        pub fn WaitForSingleObject(h: Handle, ms: u32) -> u32;
        pub fn WaitForMultipleObjects(n: u32, hs: *const Handle, all: i32, ms: u32) -> u32;
        pub fn CloseHandle(h: Handle) -> i32;
    }
    pub fn quit_event_name(pid: u32) -> Vec<u16> {
        format!("Local\\speechyaap-quit-{pid}").encode_utf16().chain(Some(0)).collect()
    }
}

/// The launcher that started this worker is gone (killed, crashed): quit
/// too, instead of running on unseen next to the next Speechyaap.
/// Also quits when a newer Speechyaap has registered itself (two started
/// at the same moment: the newest wins, so speech is never doubled).
#[cfg(unix)]
fn exit_with_parent(tx: mpsc::Sender<AppEvent>, pid_file: Option<std::path::PathBuf>) {
    let parent = unsafe { getppid() };
    let me = unsafe { getpid() };
    let _ = std::thread::Builder::new().name("parent-watch".into()).spawn(move || loop {
        std::thread::sleep(Duration::from_millis(1000));
        let orphaned = parent > 1 && unsafe { getppid() } != parent;
        let replaced = pid_file.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|s| s.trim().parse::<i32>().ok()).is_some_and(|p| p != me && unsafe { kill(p, 0) } == 0);
        if replaced {
            // The newer one already owns the keyboard hook and the CapsLock
            // mapping: leave without the shutdown that would undo them.
            log::warn!("a newer Speechyaap is running; quitting");
            std::process::exit(0);
        }
        if orphaned {
            log::warn!("launcher exited; quitting");
            let _ = tx.send(AppEvent::Quit);
            std::thread::sleep(Duration::from_secs(3));
            std::process::exit(0);
        }
    });
}

/// Windows: quit when the launcher is gone (ended in Task Manager, crashed),
/// or when a newer Speechyaap asks (see `take_over_running_worker`).
#[cfg(windows)]
fn exit_with_parent(tx: mpsc::Sender<AppEvent>, _pid_file: Option<std::path::PathBuf>) {
    use win::*;
    let parent = std::env::var("SPEECHYAAP_PARENT").ok().and_then(|s| s.parse::<u32>().ok());
    let _ = std::thread::Builder::new().name("parent-watch".into()).spawn(move || unsafe {
        let quit = CreateEventW(std::ptr::null(), 1, 0, quit_event_name(std::process::id()).as_ptr());
        let parent_h = parent.map(|p| OpenProcess(SYNCHRONIZE, 0, p)).filter(|h| !h.is_null());
        let mut hs: Vec<Handle> = vec![];
        if !quit.is_null() {
            hs.push(quit);
        }
        hs.extend(parent_h);
        if hs.is_empty() {
            return;
        }
        let r = WaitForMultipleObjects(hs.len() as u32, hs.as_ptr(), 0, INFINITE);
        if r == 0 && !quit.is_null() {
            log::warn!("a newer Speechyaap is starting; quitting");
        } else {
            log::warn!("launcher exited; quitting");
        }
        let _ = tx.send(AppEvent::Quit);
        std::thread::sleep(Duration::from_secs(3));
        std::process::exit(0);
    });
}

#[cfg(not(any(unix, windows)))]
fn exit_with_parent(_tx: mpsc::Sender<AppEvent>, _pid_file: Option<std::path::PathBuf>) {}

#[cfg(not(unix))]
fn install_signal_handler(tx: mpsc::Sender<AppEvent>) {
    *SIGNAL_TX.lock_ok() = Some(tx);
}

pub fn keys_reference() -> String {
    let km = KeyMap::defaults();
    let mut out = String::from("Speechyaap key commands\n\nThe Speechyaap key is CapsLock on every system. Insert also works on Windows and Linux, and Control+Option on macOS.\nPress CapsLock twice quickly to toggle Caps Lock itself.\n");
    let mut cat = "";
    for (g, c, browse) in km.all() {
        if c.category() != cat {
            cat = c.category();
            out.push_str(&format!("\n## {cat}\n"));
        }
        out.push_str(&format!("{:<34} {}{}\n", g.to_string(), c.description(), if browse { " (browse mode)" } else { "" }));
    }
    out
}

fn rss_kb() -> Option<u64> {
    let out = std::process::Command::new("ps").args(["-o", "rss=", "-p", &std::process::id().to_string()]).output().ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

/// Microbenchmarks of the hot paths, with the capture synth so the numbers
/// measure Speechyaap itself, not the speech engine.
fn bench(cfg: &Config) {
    use speechyaap_core::model::{NodeInfo, Role, StaticNode};
    use speechyaap_core::speech::gen::{speak_object, Reason, SpeechOptions};
    use speechyaap_core::speech::CaptureSynth;

    let rss0 = rss_kb();
    let cap = CaptureSynth::default();
    let log = cap.log.clone();
    let speech = SpeechManager::new(Box::new(cap));
    let opts = SpeechOptions::default();

    // 1. Focus event → synth call latency, through the real speech thread.
    let n = 2000;
    let mut lat = vec![];
    for i in 0..n {
        let mut info = NodeInfo::new(Role::Button, format!("Button {i}"));
        info.description = "Saves the document".into();
        let t0 = Instant::now();
        let text = speak_object(&info, Reason::Focus, &opts);
        speech.speak_interrupt(text);
        while log.lock_ok().len() <= i {
            std::hint::spin_loop();
        }
        lat.push(t0.elapsed());
    }
    lat.sort();
    let p50 = lat[n / 2];
    let p99 = lat[n * 99 / 100];
    println!("focus event -> synth.speak: p50 {p50:?}, p99 {p99:?} ({n} events)");

    // 2. Browse buffer build + quick nav on a 20k-node synthetic page.
    let root = StaticNode::new(0, NodeInfo::new(Role::WebArea, "Big page"));
    let mut id = 1;
    for s in 0..1000 {
        let sec = root.add(StaticNode::new(id, NodeInfo::new(Role::Group, "")));
        id += 1;
        let mut h = NodeInfo::new(Role::Heading, format!("Section {s}"));
        h.level = Some(2);
        sec.add(StaticNode::new(id, h));
        id += 1;
        for k in 0..18 {
            let role = if k % 3 == 0 { Role::Link } else { Role::StaticText };
            sec.add(StaticNode::new(id, NodeInfo::new(role, format!("Item {k} of section {s}"))));
            id += 1;
        }
    }
    let node: speechyaap_core::model::Node = root;
    let t0 = Instant::now();
    let mut buf = speechyaap_core::browse::BrowseBuffer::build(&node);
    let build = t0.elapsed();
    let t0 = Instant::now();
    let mut hops = 0;
    while buf.quick_nav(speechyaap_core::commands::Command::NextHeading).is_some() {
        hops += 1;
    }
    let nav = t0.elapsed();
    println!("browse buffer: {} items built in {build:?}; {hops} heading jumps in {nav:?} ({:?}/jump)", buf.items.len(), nav / hops.max(1));

    // 3. Router decision latency (runs inside the OS keyboard hook).
    let (tx, _rx) = mpsc::channel();
    let router = InputRouter::new(KeyMap::defaults(), RouterConfig::default(), tx);
    let t0 = Instant::now();
    let iters = 100_000;
    for _ in 0..iters {
        router.handle(speechyaap_core::keys::KeyEvent { key: Key::Char('a'), down: true, mods: speechyaap_core::keys::Mods::NONE, text: Some('a'), repeat: false });
    }
    println!("keyboard hook decision: {:?} per key", t0.elapsed() / iters);

    // 4. Real synth start latency.
    let real = SpeechManager::new(speechyaap_speech::create(&cfg.speech));
    let t0 = Instant::now();
    real.speak("Benchmark", Priority::Normal);
    real.wait_idle(Duration::from_secs(10));
    println!("real synth ({}) utterance round trip: {:?}", real.with_synth(|s| s.name().to_string()).unwrap_or_default(), t0.elapsed());
    if real.with_synth(|s| s.name() == "neural").unwrap_or(false) {
        let mut firsts = vec![];
        for phrase in ["Submit, button", "Email, edit, blank", "heading level 2, Sign in", "Remember me, check box, not checked"] {
            real.speak_interrupt(phrase.to_string());
            real.wait_idle(Duration::from_secs(10));
            firsts.push(speechyaap_speech::neural::FIRST_AUDIO_US.load(std::sync::atomic::Ordering::Relaxed) / 1000);
        }
        println!("neural voice: time to first audio (ms) for typical announcements: {firsts:?}");
    }

    // 5. Audio output: first callback after a push while the stream runs; with
    // BENCH_AUDIO_CPU also the stream's CPU cost (ours + coreaudiod) and the
    // first callback after an idle pause (takes about a minute).
    if let Ok(p) = speechyaap_speech::audio::Player::new() {
        let quiet = vec![0.0f32; 2205];
        let first_cb = |p: &speechyaap_speech::audio::Player| {
            let pushed = p.since_start();
            p.push(&quiet, 0.0);
            let t0 = Instant::now();
            while p.last_callback() <= pushed && t0.elapsed() < Duration::from_secs(2) {
                std::thread::sleep(Duration::from_micros(200));
            }
            t0.elapsed()
        };
        first_cb(&p);
        let warm: Vec<_> = (0..5).map(|_| { std::thread::sleep(Duration::from_millis(200)); first_cb(&p) }).collect();
        println!("audio first callback after push (stream running): {warm:?}");
        if std::env::var_os("BENCH_AUDIO_CPU").is_some() {
            let cpu = |pid: &str| std::process::Command::new("ps").args(["-o", "time=", "-p", pid]).output().ok()
                .and_then(|o| { let t = String::from_utf8_lossy(&o.stdout).trim().to_string(); let (m, s) = t.split_once(':')?; Some(m.parse::<f64>().ok()? * 60.0 + s.parse::<f64>().ok()?) })
                .unwrap_or(0.0);
            let me = std::process::id().to_string();
            let ca = std::process::Command::new("pgrep").args(["-x", "coreaudiod"]).output().ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
            let both = || cpu(&me) + if ca.is_empty() { 0.0 } else { cpu(&ca) };
            let c0 = both();
            for _ in 0..20 {
                p.push(&quiet[..10], 0.0);
                std::thread::sleep(Duration::from_secs(1));
            }
            let c1 = both();
            std::thread::sleep(speechyaap_speech::audio::IDLE_PAUSE + Duration::from_secs(1));
            let c2 = both();
            std::thread::sleep(Duration::from_secs(20));
            let c3 = both();
            let cold = first_cb(&p);
            println!("audio CPU (this process + coreaudiod): stream running {:.2} s / 20 s; paused {:.2} s / 20 s", c1 - c0, c3 - c2);
            println!("audio first callback after an idle pause: {cold:?}");
        }
    }

    println!("resident memory: start {} KB, after benchmarks {} KB", rss0.unwrap_or(0), rss_kb().unwrap_or(0));
}

#[cfg(test)]
mod supervise_tests {
    use super::backoff_secs;

    #[test]
    fn backoff_doubles_and_caps_at_a_minute() {
        let v: Vec<u64> = (0..8).map(backoff_secs).collect();
        assert_eq!(v, [2, 4, 8, 16, 32, 60, 60, 60]);
        assert_eq!(backoff_secs(u32::MAX), 60);
    }
}
