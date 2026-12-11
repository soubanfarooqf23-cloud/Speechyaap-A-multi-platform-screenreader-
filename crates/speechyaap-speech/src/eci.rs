//! Eloquence (ETI/IBM ECI) via the out-of-process `speechyaap-eci-host`.
//!
//! Protocol, one line per message:
//!   client → host:  `S <text>` speak · `C` cancel · `R n` rate · `P n` pitch ·
//!                   `V n` volume · `O n` voice preset (1-8) ·
//!                   `I n` inflection · `H n` head size · `U n` roughness ·
//!                   `A n` breathiness · `Q` quit
//!   host → client:  `READY` · `B` begin · `E` end · `ERR <msg>`
//! Newlines in text are sent as `\n` escapes.

use speechyaap_core::speech::{Synth, VoiceInfo};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Eloquence's eight classic presets, in ECI order.
pub const ECI_VOICES: [&str; 8] = ["Reed", "Shelley", "Sandy", "Rocko", "Glen", "Grandma", "Grandpa", "Flo"];

pub struct EciSynth {
    child: Child,
    stdin: ChildStdin,
    speaking: Arc<AtomicBool>,
    voice: usize,
    /// Rate, pitch and volume as last set: a voice preset resets them in the
    /// engine, so they are sent again after it.
    rpv: [u8; 3],
    /// Voice parameters (`I`/`H`/`U`/`A`) as last set, re-sent after a respawn.
    extra: std::collections::BTreeMap<char, u8>,
    /// Cleared when the host's pipe closes (it died) or a write fails.
    alive: Arc<AtomicBool>,
    exe: PathBuf,
    library: String,
    /// When a respawn was last tried; at most one every 5 s.
    last_respawn: Option<Instant>,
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
        Self::spawn_with(&host_exe(), library)
    }

    pub fn spawn_with(exe: &Path, library: &str) -> Result<Self, String> {
        // eci.dll loads eci.ini and its language modules from its own folder.
        let dir = Path::new(library).parent().filter(|d| d.is_dir()).map(Path::to_path_buf);
        let mut cmd = Command::new(exe);
        if let Some(d) = dir {
            cmd.current_dir(d);
        }
        let mut child = cmd
            .arg(library)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| format!("cannot start {}: {e}", exe.display()))?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            reap(&mut child);
            return Err("no stdio".into());
        };
        let speaking = Arc::new(AtomicBool::new(false));
        let alive = Arc::new(AtomicBool::new(true));
        let al = alive.clone();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let sp = speaking.clone();
        let spawned = std::thread::Builder::new()
            .name("eci-reader".into())
            .spawn(move || {
                let mut ready = Some(ready_tx);
                for line in BufReader::new(stdout).lines() {
                    let Ok(line) = line else { break };
                    match line.as_str() {
                        "READY" => {
                            if let Some(t) = ready.take() {
                                let _ = t.send(Ok(()));
                            }
                        }
                        "B" => sp.store(true, Ordering::SeqCst),
                        "E" => sp.store(false, Ordering::SeqCst),
                        l if l.starts_with("ERR") => {
                            log::warn!("eci host: {l}");
                            if let Some(t) = ready.take() {
                                let _ = t.send(Err(l.to_string()));
                            }
                        }
                        _ => {}
                    }
                }
                sp.store(false, Ordering::SeqCst);
                al.store(false, Ordering::SeqCst);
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
                    speaking,
                    voice: 0,
                    rpv: [50, 50, 100],
                    extra: Default::default(),
                    alive,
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

    fn send(&mut self, line: &str) {
        if writeln!(self.stdin, "{line}").and_then(|_| self.stdin.flush()).is_err() && self.alive.swap(false, Ordering::SeqCst) {
            log::warn!("eci host pipe closed");
        }
    }

    /// Restart a dead host (at most every 5 s) and restore voice and parameters.
    fn ensure_alive(&mut self) {
        if self.alive.load(Ordering::SeqCst) || self.last_respawn.is_some_and(|t| t.elapsed() < Duration::from_secs(5)) {
            return;
        }
        self.last_respawn = Some(Instant::now());
        log::warn!("eci host died; restarting it");
        match Self::spawn_with(&self.exe, &self.library) {
            Ok(mut new) => {
                std::mem::swap(&mut self.child, &mut new.child);
                std::mem::swap(&mut self.stdin, &mut new.stdin);
                std::mem::swap(&mut self.speaking, &mut new.speaking);
                std::mem::swap(&mut self.alive, &mut new.alive);
                drop(new); // the dead one
                self.send(&format!("O {}", self.voice + 1));
                let [r, p, v] = self.rpv;
                self.send(&format!("R {r}"));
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
        self.speaking.store(true, Ordering::SeqCst);
        let line = format!("S {}", escape(text));
        self.send(&line);
    }
    fn cancel(&mut self) {
        self.send("C");
        self.speaking.store(false, Ordering::SeqCst);
    }
    fn is_speaking(&self) -> bool {
        self.speaking.load(Ordering::SeqCst)
    }
    fn voices(&self) -> Vec<VoiceInfo> {
        ECI_VOICES
            .iter()
            .enumerate()
            .map(|(i, n)| VoiceInfo { id: (i + 1).to_string(), name: n.to_string(), language: "en-US".into() })
            .collect()
    }
    fn set_voice(&mut self, id: &str) -> bool {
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
        self.send(&format!("R {r}"));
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
        if let Some(c) = param_code(name) {
            let v = v.min(100);
            self.extra.insert(c, v);
            self.send(&format!("{c} {v}"));
        }
    }
    fn has_param(&self, name: &str) -> bool {
        param_code(name).is_some()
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
        while s.alive.load(Ordering::SeqCst) && t0.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!s.alive.load(Ordering::SeqCst), "death detected");
        s.speak("hello");
        assert_eq!(std::fs::read_to_string(dir.join("count")).unwrap().lines().count(), 2, "respawned once");
        s.last_respawn = Some(Instant::now());
        s.alive.store(false, Ordering::SeqCst);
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
    fn escaping_roundtrip_and_annotation_stripping() {
        let t = "line1\nline\\2 `vv200 sneaky";
        let e = escape(t);
        assert!(!e.contains('\n'));
        assert!(!e.contains('`'));
        assert_eq!(unescape(&e), "line1\nline\\2  vv200 sneaky");
    }
}
