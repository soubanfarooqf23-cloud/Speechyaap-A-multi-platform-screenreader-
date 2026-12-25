//! Eloquence (ETI/IBM ECI) via the out-of-process `speechyaap-eci-host`.
//!
//! Protocol, one line per message:
//!   client → host:  `S <text>` speak · `C` cancel · `R n` rate · `P n` pitch ·
//!                   `V n` volume · `O n` voice preset (1-8) ·
//!                   `I n` inflection · `H n` head size · `U n` roughness ·
//!                   `A n` breathiness · `Q` quit
//!                   `L n` language (ECI dialect code)
//!   host → client:  `RATE hz` (0 = the engine plays its own audio) ·
//!                   `LANGS a,b,…` dialects installed · `READY` ·
//!                   `B n` utterance n begins · `A <base64 i16 PCM>` audio ·
//!                   `E` end · `ERR <msg>`
//! Newlines in text are sent as `\n` escapes. With buffered audio the
//! engine renders and Speechyaap plays: faster start, instant stop, ducking
//! and sound split, and a faster top speed (time compression).

use speechyaap_core::speech::{Synth, VoiceInfo};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use crate::audio::Player;
use crate::eci_fix::{self, dialect_info};
use crate::stretch::Stretcher;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Eloquence's eight classic presets, in ECI order.
pub const ECI_VOICES: [&str; 8] = ["Reed", "Shelley", "Sandy", "Rocko", "Glen", "Grandma", "Grandpa", "Flo"];

pub struct EciSynth {
    child: Child,
    stdin: ChildStdin,
    sh: Arc<Shared>,
    voice: usize,
    /// Rate, pitch and volume as last set: a voice preset resets them in the
    /// engine, so they are sent again after it.
    rpv: [u8; 3],
    /// Voice parameters (`I`/`H`/`U`/`A`) as last set, re-sent after a respawn.
    extra: std::collections::BTreeMap<char, u8>,
    /// Faster top speed: the engine at full speed, then time-compressed.
    rate_boost: bool,
    /// The engine's language (ECI dialect code).
    dialect: i32,
    /// Utterances sent to this host process (the host counts the same).
    sent: u64,
    exe: PathBuf,
    library: String,
    /// When a respawn was last tried; at most one every 5 s.
    last_respawn: Option<Instant>,
}

/// State shared with the thread reading the host's output.
struct Shared {
    /// The host is producing speech for the current utterance.
    speaking: AtomicBool,
    /// Cleared when the host's pipe closes (it died) or a write fails.
    alive: AtomicBool,
    /// The utterance whose audio may play (0 = none: cancelled).
    current: AtomicU64,
    /// Speed-up applied on top of the engine's own speed (f64 bits).
    stretch: AtomicU64,
    /// Engine sample rate; 0 = the engine plays its own audio.
    rate: AtomicU32,
    languages: Mutex<Vec<i32>>,
    /// Plays the engine's audio (None: the engine plays it itself).
    player: Option<Arc<Player>>,
}

impl Shared {
    fn busy(&self) -> bool {
        self.speaking.load(Ordering::SeqCst) || (self.rate.load(Ordering::SeqCst) > 0 && self.player.as_ref().is_some_and(|p| p.busy()))
    }
}

/// Engine speed (ECI 0..250) and extra speed-up for a 0..100 rate.
/// The scale is NVDA's IBMTTS driver's (40..156), so a rate sounds the
/// same as there; IBM's speed curve is steep (156 is already ~1000 words a
/// minute). Rate boost multiplies by 1.6 as that driver does, and above 80
/// adds up to 1.6x more by time compression: faster than any setting there.
pub fn rate_to_engine(rate: u8, boost: bool) -> (i32, f64) {
    let r = rate.min(100) as f64;
    let base = 40.0 + r * 1.16;
    if !boost {
        return (base.round() as i32, 1.0);
    }
    let speed = (base * 1.6).min(250.0);
    let extra = 1.0 + ((r - 80.0).max(0.0) / 20.0) * 0.6;
    (speed.round() as i32, extra)
}

fn decode_b64(s: &str) -> Vec<u8> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.decode(s.trim()).unwrap_or_default()
}

fn reap(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

pub fn escape(text: &str) -> String {
    // Backticks start ECI inline annotations; strip them so page content can
    // never re-program the synthesizer (NVDA does the same).
    text.replace('\\', "\\\\").replace('\n', "\\n").replace(['\r', '`'], " ")
}

pub fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut it = text.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('n') => out.push('\n'),
                Some(o) => out.push(o),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn host_exe() -> PathBuf {
    let name = if cfg!(windows) { "speechyaap-eci-host.exe" } else { "speechyaap-eci-host" };
    let dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default();
    // Prefer a 32-bit build when present (32-bit eci.dll).
    let x86 = dir.join(if cfg!(windows) { "speechyaap-eci-host-x86.exe" } else { "speechyaap-eci-host-x86" });
    if x86.exists() {
        x86
    } else {
        dir.join(name)
    }
}

/// Locate a licensed Eloquence engine the user already has, so Eloquence is
/// the default voice with no setup: config → `SPEECHYAAP_ECI` → NVDA's Eloquence
/// add-on → common install folders (Eloquence, JAWS, IBM TTS, Voxin).
pub fn find_library(configured: &str) -> Option<PathBuf> {
    if !configured.is_empty() {
        return Some(PathBuf::from(configured));
    }
    if let Some(p) = std::env::var_os("SPEECHYAAP_ECI").or_else(|| std::env::var_os("LUMEN_ECI")).map(PathBuf::from).filter(|p| p.is_file()) {
        return Some(p);
    }
    // Installed into Speechyaap (from the user's own add-on file).
    if let Some(p) = crate::eci_install::installed_library() {
        return Some(p);
    }
    let (names, roots): (&[&str], Vec<PathBuf>) = if cfg!(windows) {
        let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
        let mut roots = vec![];
        if let Some(a) = env("APPDATA") {
            roots.push(a.join("nvda").join("addons"));
        }
        for pf in [env("ProgramFiles(x86)"), env("ProgramFiles")].into_iter().flatten() {
            for sub in ["NVDA", "Eloquence", "Code Factory", "Freedom Scientific", "ETI-Eloquence", "IBM"] {
                roots.push(pf.join(sub));
            }
        }
        (&["eci.dll"], roots)
    } else {
        (
            &["libibmeci.so", "eci.so", "libeci.so"],
            ["/opt/IBM/ibmtts/lib", "/opt/voxin", "/opt/eloquence", "/usr/lib", "/usr/local/lib", "/usr/lib/x86_64-linux-gnu", "/usr/lib/i386-linux-gnu"]
                .iter()
                .map(PathBuf::from)
                .collect(),
        )
    };
    roots.iter().find_map(|r| search(r, names, 6, &mut 0))
}

/// Depth- and size-bounded search so startup stays fast.
fn search(dir: &Path, names: &[&str], depth: u32, visited: &mut u32) -> Option<PathBuf> {
    *visited += 1;
    if depth == 0 || *visited > 4000 {
        return None;
    }
    let entries: Vec<_> = std::fs::read_dir(dir).ok()?.flatten().collect();
    for e in &entries {
        let n = e.file_name().to_string_lossy().to_lowercase();
        if names.contains(&n.as_str()) && e.path().is_file() {
            return Some(e.path());
        }
    }
    entries.iter().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).find_map(|e| search(&e.path(), names, depth - 1, visited))
}

impl EciSynth {
    /// `library` may be the literal string `fake` to run the host's built-in
    /// simulator (used by the test suite).
    pub fn spawn(library: &str) -> Result<Self, String> {
        let exe = host_exe();
        match Player::new() {
            Ok(p) => Self::spawn_inner(&exe, library, Some(Arc::new(p))),
            // No audio device for us: let the engine use its own output.
            Err(e) => {
                log::warn!("eloquence: own audio output ({e})");
                Self::spawn_inner(&exe, library, None)
            }
        }
    }

    /// The engine plays its own audio (old behaviour; tests).
    pub fn spawn_with(exe: &Path, library: &str) -> Result<Self, String> {
        Self::spawn_inner(exe, library, None)
    }

    /// Audio goes to `player` (tests pass a detached one to inspect it).
    pub fn spawn_with_player(exe: &Path, library: &str, player: Arc<Player>) -> Result<Self, String> {
        Self::spawn_inner(exe, library, Some(player))
    }

    fn spawn_inner(exe: &Path, library: &str, player: Option<Arc<Player>>) -> Result<Self, String> {
        // eci.dll loads eci.ini and its language modules from its own folder.
        let dir = Path::new(library).parent().filter(|d| d.is_dir()).map(Path::to_path_buf);
        let mut cmd = Command::new(exe);
        if let Some(d) = dir {
            cmd.current_dir(d);
        }
        cmd.arg(library);
        if player.is_none() {
            cmd.arg("--engine-audio");
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| format!("cannot start {}: {e}", exe.display()))?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            reap(&mut child);
            return Err("no stdio".into());
        };
        let sh = Arc::new(Shared {
            speaking: AtomicBool::new(false),
            alive: AtomicBool::new(true),
            current: AtomicU64::new(0),
            stretch: AtomicU64::new(1.0f64.to_bits()),
            rate: AtomicU32::new(0),
            languages: Mutex::new(vec![]),
            player,
        });
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let st = sh.clone();
        let spawned = std::thread::Builder::new()
            .name("eci-reader".into())
            .spawn(move || {
                let mut ready = Some(ready_tx);
                // The utterance the host is producing now.
                let mut heard: u64 = 0;
                let mut stretch: Option<Stretcher> = None;
                let mut samples: Vec<f32> = vec![];
                let mut out: Vec<f32> = vec![];
                for line in BufReader::new(stdout).lines() {
                    let Ok(line) = line else { break };
                    let (cmd, rest) = line.split_once(' ').unwrap_or((line.as_str(), ""));
                    match cmd {
                        "READY" => {
                            if let Some(t) = ready.take() {
                                let _ = t.send(Ok(()));
                            }
                        }
                        "RATE" => {
                            let hz: u32 = rest.trim().parse().unwrap_or(0);
                            st.rate.store(hz, Ordering::SeqCst);
                            if let Some(p) = st.player.as_ref().filter(|_| hz > 0) {
                                p.set_source_rate(hz);
                            }
                        }
                        "LANGS" => {
                            let mut l = st.languages.lock().unwrap_or_else(|e| e.into_inner());
                            *l = rest.split(',').filter_map(|v| {
                                let v = v.trim();
                                v.strip_prefix("0x").map_or_else(|| v.parse().ok(), |h| i32::from_str_radix(h, 16).ok())
                            }).collect();
                        }
                        "B" => {
                            heard = rest.trim().parse().unwrap_or(0);
                            let ratio = f64::from_bits(st.stretch.load(Ordering::SeqCst));
                            let hz = st.rate.load(Ordering::SeqCst).max(8000);
                            stretch = (ratio > 1.01).then(|| Stretcher::new(hz, ratio));
                            if heard == st.current.load(Ordering::SeqCst) || st.rate.load(Ordering::SeqCst) == 0 {
                                st.speaking.store(true, Ordering::SeqCst);
                            }
                        }
                        "A" => {
                            let Some(p) = st.player.as_ref() else { continue };
                            if heard != st.current.load(Ordering::SeqCst) {
                                continue; // audio of a cancelled utterance
                            }
                            let bytes = decode_b64(rest);
                            samples.clear();
                            samples.extend(bytes.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b) as f32 / 32768.0));
                            out.clear();
                            match stretch.as_mut() {
                                Some(s) => s.push(&samples, &mut out),
                                None => std::mem::swap(&mut out, &mut samples),
                            }
                            let me = heard;
                            p.push_if(&out, 1.0, || st.current.load(Ordering::SeqCst) == me);
                        }
                        "E" => {
                            let current = heard == st.current.load(Ordering::SeqCst);
                            if let (Some(p), Some(s), true) = (st.player.as_ref(), stretch.as_mut(), current) {
                                out.clear();
                                s.finish(&mut out);
                                let me = heard;
                                p.push_if(&out, 1.0, || st.current.load(Ordering::SeqCst) == me);
                            }
                            stretch = None;
                            if current || st.rate.load(Ordering::SeqCst) == 0 {
                                st.speaking.store(false, Ordering::SeqCst);
                            }
                        }
                        "ERR" => {
                            log::warn!("eci host: {line}");
                            if let Some(t) = ready.take() {
                                let _ = t.send(Err(line.clone()));
                            }
                        }
                        _ => {}
                    }
                }
                st.speaking.store(false, Ordering::SeqCst);
                st.alive.store(false, Ordering::SeqCst);
            });
        if let Err(e) = spawned {
            reap(&mut child);
            return Err(e.to_string());
        }
        let err = match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => {
                return Ok(EciSynth {
                    child,
                    stdin,
                    sh,
                    voice: 0,
                    rpv: [50, 50, 100],
                    extra: Default::default(),
                    rate_boost: false,
                    dialect: eci_fix::dialect::AMERICAN_ENGLISH,
                    sent: 0,
                    exe: exe.to_path_buf(),
                    library: library.to_string(),
                    last_respawn: None,
                })
            }
            Ok(Err(e)) => e,
            Err(_) => "Eloquence host did not start".into(),
        };
        reap(&mut child);
        Err(err)
    }

    /// Whether Speechyaap plays the engine's audio (rather than the engine).
    pub fn buffered(&self) -> bool {
        self.sh.rate.load(Ordering::SeqCst) > 0 && self.sh.player.is_some()
    }

    /// Dialects the engine has installed.
    pub fn languages(&self) -> Vec<i32> {
        self.sh.languages.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn send_rate(&mut self) {
        let (speed, ratio) = rate_to_engine(self.rpv[0], self.rate_boost);
        // Time compression needs our own playback.
        let ratio = if self.buffered() { ratio } else { 1.0 };
        self.sh.stretch.store(ratio.to_bits(), Ordering::SeqCst);
        self.send(&format!("R {speed}"));
    }

    fn send(&mut self, line: &str) {
        if writeln!(self.stdin, "{line}").and_then(|_| self.stdin.flush()).is_err() && self.sh.alive.swap(false, Ordering::SeqCst) {
            log::warn!("eci host pipe closed");
        }
    }

    /// Restart a dead host (at most every 5 s) and restore voice and parameters.
    fn ensure_alive(&mut self) {
        if self.sh.alive.load(Ordering::SeqCst) || self.last_respawn.is_some_and(|t| t.elapsed() < Duration::from_secs(5)) {
            return;
        }
        self.last_respawn = Some(Instant::now());
        log::warn!("eci host died; restarting it");
        match Self::spawn_inner(&self.exe, &self.library, self.sh.player.clone()) {
            Ok(mut new) => {
                std::mem::swap(&mut self.child, &mut new.child);
                std::mem::swap(&mut self.stdin, &mut new.stdin);
                std::mem::swap(&mut self.sh, &mut new.sh);
                drop(new); // the dead one
                self.sent = 0;
                if self.dialect != eci_fix::dialect::AMERICAN_ENGLISH {
                    self.send(&format!("L {}", self.dialect));
                }
                self.send(&format!("O {}", self.voice + 1));
                let [_, p, v] = self.rpv;
                self.send_rate();
                self.send(&format!("P {p}"));
                self.send(&format!("V {v}"));
                for (c, v) in self.extra.clone() {
                    self.send(&format!("{c} {v}"));
                }
            }
            Err(e) => log::warn!("eci host restart failed: {e}"),
        }
    }
}

impl Drop for EciSynth {
    fn drop(&mut self) {
        self.send("Q");
        // Runs on the speech thread: never wait on a host that ignores `Q`.
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_millis(500) {
            if !matches!(self.child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        reap(&mut self.child);
    }
}

impl Synth for EciSynth {
    fn name(&self) -> &str {
        "eloquence"
    }
    fn speak(&mut self, text: &str) {
        self.ensure_alive();
        self.sent += 1;
        self.sh.current.store(self.sent, Ordering::SeqCst);
        self.sh.speaking.store(true, Ordering::SeqCst);
        let line = format!("S {}", escape(&eci_fix::fix(text, self.dialect)));
        self.send(&line);
    }
    fn cancel(&mut self) {
        // Audio still in the pipe belongs to no utterance now.
        self.sh.current.store(0, Ordering::SeqCst);
        if let Some(p) = &self.sh.player {
            p.clear();
        }
        self.send("C");
        self.sh.speaking.store(false, Ordering::SeqCst);
    }
    fn is_speaking(&self) -> bool {
        self.sh.busy()
    }
    fn pause(&mut self, paused: bool) {
        match &self.sh.player {
            Some(p) if self.buffered() => p.pause(paused),
            _ => {}
        }
    }
    fn voices(&self) -> Vec<VoiceInfo> {
        let lang = dialect_info(self.dialect).map(|d| d.0).unwrap_or("en-US");
        let mut v: Vec<VoiceInfo> = ECI_VOICES
            .iter()
            .enumerate()
            .map(|(i, n)| VoiceInfo { id: (i + 1).to_string(), name: n.to_string(), language: lang.into() })
            .collect();
        for d in self.languages() {
            if let Some((code, name)) = dialect_info(d) {
                v.push(VoiceInfo { id: format!("lang:{d:#x}"), name: format!("{} ({name})", ECI_VOICES[self.voice]), language: code.into() });
            }
        }
        v
    }
    fn set_voice(&mut self, id: &str) -> bool {
        if let Some(d) = id.strip_prefix("lang:").and_then(|h| i32::from_str_radix(h.trim_start_matches("0x"), 16).ok()) {
            if !self.languages().contains(&d) {
                return false;
            }
            self.dialect = d;
            self.send(&format!("L {d}"));
            return true;
        }
        let idx = id
            .parse::<usize>()
            .ok()
            .or_else(|| ECI_VOICES.iter().position(|v| v.eq_ignore_ascii_case(id)).map(|i| i + 1));
        match idx {
            Some(i @ 1..=8) => {
                self.voice = i - 1;
                self.send(&format!("O {i}"));
                let [r, p, v] = self.rpv;
                self.set_rate(r);
                self.set_pitch(p);
                self.set_volume(v);
                true
            }
            _ => false,
        }
    }
    fn voice(&self) -> String {
        ECI_VOICES[self.voice].to_string()
    }
    fn set_rate(&mut self, r: u8) {
        self.rpv[0] = r;
        self.send_rate();
    }
    fn set_pitch(&mut self, p: u8) {
        self.rpv[1] = p;
        self.send(&format!("P {p}"));
    }
    fn set_volume(&mut self, v: u8) {
        self.rpv[2] = v;
        self.send(&format!("V {v}"));
    }
    fn set_param(&mut self, name: &str, v: u8) {
        if name == "rate_boost" {
            self.rate_boost = v > 0;
            self.send_rate();
            return;
        }
        if let Some(c) = param_code(name) {
            let v = v.min(100);
            self.extra.insert(c, v);
            self.send(&format!("{c} {v}"));
        }
    }
    fn has_param(&self, name: &str) -> bool {
        name == "rate_boost" || param_code(name).is_some()
    }
}

/// Protocol letter for each Eloquence voice parameter.
fn param_code(name: &str) -> Option<char> {
    match name {
        "inflection" => Some('I'),
        "head_size" => Some('H'),
        "roughness" => Some('U'),
        "breathiness" => Some('A'),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn script(name: &str, body: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("speechyaap-eci-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sh = dir.join("host.sh");
        std::fs::write(&sh, body).unwrap();
        (dir, sh)
    }

    #[cfg(unix)]
    #[test]
    fn dead_host_is_detected_and_respawned() {
        let (dir, sh) = script("dead", "echo x >> count\necho READY\nsleep 0.2\n");
        let mut s = EciSynth::spawn_with(Path::new("/bin/sh"), sh.to_str().unwrap()).unwrap();
        let t0 = Instant::now();
        while s.sh.alive.load(Ordering::SeqCst) && t0.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!s.sh.alive.load(Ordering::SeqCst), "death detected");
        s.speak("hello");
        assert_eq!(std::fs::read_to_string(dir.join("count")).unwrap().lines().count(), 2, "respawned once");
        s.last_respawn = Some(Instant::now());
        s.sh.alive.store(false, Ordering::SeqCst);
        s.speak("again");
        assert_eq!(std::fs::read_to_string(dir.join("count")).unwrap().lines().count(), 2, "rate-limited");
        drop(s);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn drop_does_not_hang_on_unresponsive_host() {
        let (dir, sh) = script("hang", "echo READY\nexec sleep 30\n");
        let s = EciSynth::spawn_with(Path::new("/bin/sh"), sh.to_str().unwrap()).unwrap();
        let t0 = Instant::now();
        drop(s);
        assert!(t0.elapsed() < Duration::from_millis(1500), "{:?}", t0.elapsed());
        let _ = std::fs::remove_dir_all(dir);
    }
    #[test]
    fn finds_engine_in_nested_addon_folder() {
        let root = std::env::temp_dir().join(format!("speechyaap-eci-find-{}", std::process::id()));
        let deep = root.join("Eloquence").join("synthDrivers").join("eloquence");
        std::fs::create_dir_all(&deep).unwrap();
        let name = if cfg!(windows) { "eci.dll" } else { "libibmeci.so" };
        std::fs::write(deep.join(name), b"x").unwrap();
        assert_eq!(search(&root, &[name], 6, &mut 0), Some(deep.join(name)));
        assert_eq!(search(&root, &[name], 2, &mut 0), None, "depth limit");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn rate_scale_matches_nvda_and_boost_goes_further() {
        assert_eq!(rate_to_engine(0, false), (40, 1.0));
        assert_eq!(rate_to_engine(50, false), (98, 1.0));
        assert_eq!(rate_to_engine(100, false), (156, 1.0));
        assert_eq!(rate_to_engine(50, true).0, 157);
        let (speed, extra) = rate_to_engine(100, true);
        assert_eq!(speed, 250);
        assert!((extra - 1.6).abs() < 1e-9);
        assert_eq!(rate_to_engine(80, true).1, 1.0);
    }

    #[test]
    fn escaping_roundtrip_and_annotation_stripping() {
        let t = "line1\nline\\2 `vv200 sneaky";
        let e = escape(t);
        assert!(!e.contains('\n'));
        assert!(!e.contains('`'));
        assert_eq!(unescape(&e), "line1\nline\\2  vv200 sneaky");
    }
}
