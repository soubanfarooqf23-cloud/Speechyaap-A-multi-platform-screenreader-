//! eSpeak NG via its command-line tool (the same engine NVDA bundles).
//! Used as the universal fallback on every OS.

use speechyaap_core::LockExt;
use speechyaap_core::speech::{Synth, VoiceInfo};
use std::io::Write;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;

pub struct Espeak {
    exe: String,
    child: Mutex<Option<Child>>,
    voice: String,
    rate: u8,
    pitch: u8,
    volume: u8,
}

impl Espeak {
    pub fn new() -> Option<Self> {
        ["espeak-ng", "espeak"].into_iter().find_map(|exe| {
            let ok = Command::new(exe).arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok();
            ok.then(|| Espeak { exe: exe.into(), child: Mutex::new(None), voice: "en".into(), rate: 50, pitch: 50, volume: 100 })
        })
    }
}

impl Synth for Espeak {
    fn name(&self) -> &str {
        "espeak"
    }
    fn speak(&mut self, text: &str) {
        self.cancel();
        // NVDA maps 0..100 to roughly 80..450 wpm for eSpeak.
        let wpm = 80 + self.rate as u32 * 37 / 10;
        // Text goes on stdin: argv has a length limit (E2BIG) and cannot hold NUL.
        let text = text.replace('\0', "");
        let child = Command::new(&self.exe)
            .args(["-s", &wpm.to_string(), "-p", &self.pitch.to_string(), "-a", &(self.volume as u32 * 2).to_string()])
            .args(["-v", &self.voice, "--stdin"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        let mut child = match child {
            Ok(c) => c,
            Err(e) => {
                log::warn!("espeak: could not start {}: {e}", self.exe);
                return;
            }
        };
        // Write from a thread so a long text never blocks the speech thread.
        if let Some(mut si) = child.stdin.take() {
            std::thread::spawn(move || {
                let _ = si.write_all(text.as_bytes());
            });
        }
        *self.child.lock_ok() = Some(child);
    }
    fn cancel(&mut self) {
        if let Some(mut c) = self.child.lock_ok().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
    fn is_speaking(&self) -> bool {
        let mut guard = self.child.lock_ok();
        let running = guard.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None)));
        if !running {
            *guard = None;
        }
        running
    }
    fn voices(&self) -> Vec<VoiceInfo> {
        let Ok(out) = Command::new(&self.exe).arg("--voices").output() else { return vec![] };
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .skip(1)
            .filter_map(|l| {
                let cols: Vec<&str> = l.split_whitespace().collect();
                (cols.len() >= 4).then(|| VoiceInfo { id: cols[1].into(), name: cols[3].into(), language: cols[1].into() })
            })
            .collect()
    }
    fn set_voice(&mut self, id: &str) -> bool {
        self.voice = id.into();
        true
    }
    fn voice(&self) -> String {
        self.voice.clone()
    }
    fn set_rate(&mut self, r: u8) {
        self.rate = r;
    }
    fn set_pitch(&mut self, p: u8) {
        self.pitch = p;
    }
    fn set_volume(&mut self, v: u8) {
        self.volume = v;
    }
}
