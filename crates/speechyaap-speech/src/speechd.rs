//! speech-dispatcher client speaking SSIP directly over its Unix socket.
//! Pure Rust: no libspeechd needed at build or run time.

use speechyaap_core::speech::{Synth, VoiceInfo};
use std::io::{BufRead, BufReader, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

#[cfg(unix)]
use std::os::unix::net::UnixStream;

pub struct SpeechD {
    #[cfg(unix)]
    stream: UnixStream,
    replies: mpsc::Receiver<(u32, Vec<String>)>,
    speaking: Arc<AtomicBool>,
    voice: String,
}

fn socket_path() -> Option<std::path::PathBuf> {
    if let Ok(addr) = std::env::var("SPEECHD_ADDRESS") {
        if let Some(p) = addr.strip_prefix("unix_socket:") {
            return Some(p.into());
        }
    }
    let rt = std::env::var("XDG_RUNTIME_DIR").ok()?;
    Some(std::path::PathBuf::from(rt).join("speech-dispatcher/speechd.sock"))
}

impl SpeechD {
    #[cfg(unix)]
    pub fn connect() -> Result<Self, String> {
        let path = socket_path().ok_or("XDG_RUNTIME_DIR not set")?;
        let stream = match UnixStream::connect(&path) {
            Ok(s) => s,
            Err(_) => {
                // Autospawn like libspeechd does.
                let _ = std::process::Command::new("speech-dispatcher").arg("--spawn").status();
                std::thread::sleep(Duration::from_millis(300));
                UnixStream::connect(&path).map_err(|e| format!("speech-dispatcher not reachable at {}: {e}", path.display()))?
            }
        };
        let speaking = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
        let sp = speaking.clone();
        std::thread::Builder::new()
            .name("speechd-reader".into())
            .spawn(move || read_loop(reader, tx, sp))
            .map_err(|e| e.to_string())?;
        let mut s = SpeechD { stream, replies: rx, speaking, voice: String::new() };
        let user = std::env::var("USER").unwrap_or_else(|_| "user".into());
        s.cmd(&format!("SET self CLIENT_NAME {user}:speechyaap:main"))?;
        s.cmd("SET self NOTIFICATION all on")?;
        s.cmd("SET self PRIORITY important")?;
        Ok(s)
    }

    #[cfg(not(unix))]
    pub fn connect() -> Result<Self, String> {
        Err("speech-dispatcher is only available on Unix".into())
    }

    #[cfg(unix)]
    fn cmd(&mut self, line: &str) -> Result<(u32, Vec<String>), String> {
        self.stream.write_all(format!("{line}\r\n").as_bytes()).map_err(|e| e.to_string())?;
        let r = self.replies.recv_timeout(Duration::from_secs(2)).map_err(|_| format!("no reply to {line}"))?;
        if r.0 >= 300 {
            return Err(format!("{line}: {} {}", r.0, r.1.join(" ")));
        }
        Ok(r)
    }
    #[cfg(not(unix))]
    fn cmd(&mut self, _line: &str) -> Result<(u32, Vec<String>), String> {
        Err("unsupported".into())
    }
}

/// `NNN-text` / `NNN text` -> (code, is-last-line, text); None if malformed
/// (including non-ASCII where the code or separator should be).
fn split_reply(line: &str) -> Option<(u32, bool, &str)> {
    let head = line.get(..3).filter(|h| h.is_ascii())?;
    let text = line.get(4..)?;
    Some((head.parse().unwrap_or(0), line.as_bytes()[3] == b' ', text))
}

/// Splits SSIP replies (1xx-5xx) from asynchronous event notifications (7xx).
fn read_loop(mut r: BufReader<impl std::io::Read>, tx: mpsc::Sender<(u32, Vec<String>)>, speaking: Arc<AtomicBool>) {
    let mut lines = vec![];
    let mut buf = String::new();
    loop {
        buf.clear();
        match r.read_line(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let line = buf.trim_end();
        if line.len() < 4 {
            continue;
        }
        let Some((code, last, text)) = split_reply(line) else { continue };
        lines.push(text.to_string());
        if !last {
            continue;
        }
        let body = std::mem::take(&mut lines);
        match code {
            701 => speaking.store(true, Ordering::SeqCst),
            702 | 703 => speaking.store(false, Ordering::SeqCst),
            700..=799 => {}
            _ => {
                if tx.send((code, body)).is_err() {
                    return;
                }
            }
        }
    }
}

/// SSIP rate/pitch/volume are -100..100.
fn ssip(v: u8) -> i32 {
    v as i32 * 2 - 100
}

pub fn escape_body(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for line in text.replace("\r\n", "\n").split('\n') {
        if line.starts_with('.') {
            out.push('.');
        }
        out.push_str(line);
        out.push_str("\r\n");
    }
    out.push_str(".\r\n");
    out
}

impl Synth for SpeechD {
    fn name(&self) -> &str {
        "speechd"
    }
    fn speak(&mut self, text: &str) {
        self.speaking.store(true, Ordering::SeqCst);
        if self.cmd("SPEAK").is_ok() {
            #[cfg(unix)]
            {
                let _ = self.stream.write_all(escape_body(text).as_bytes());
                let _ = self.replies.recv_timeout(Duration::from_secs(2));
            }
        } else {
            self.speaking.store(false, Ordering::SeqCst);
        }
    }
    fn cancel(&mut self) {
        let _ = self.cmd("CANCEL self");
        self.speaking.store(false, Ordering::SeqCst);
    }
    fn is_speaking(&self) -> bool {
        self.speaking.load(Ordering::SeqCst)
    }
    fn voices(&self) -> Vec<VoiceInfo> {
        vec![]
    }
    fn set_voice(&mut self, id: &str) -> bool {
        self.voice = id.into();
        self.cmd(&format!("SET self SYNTHESIS_VOICE {id}")).is_ok()
    }
    fn voice(&self) -> String {
        self.voice.clone()
    }
    fn set_rate(&mut self, r: u8) {
        let _ = self.cmd(&format!("SET self RATE {}", ssip(r)));
    }
    fn set_pitch(&mut self, p: u8) {
        let _ = self.cmd(&format!("SET self PITCH {}", ssip(p)));
    }
    fn set_volume(&mut self, v: u8) {
        let _ = self.cmd(&format!("SET self VOLUME {}", ssip(v)));
    }
    fn pause(&mut self, paused: bool) {
        let _ = self.cmd(if paused { "PAUSE self" } else { "RESUME self" });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn split_reply_rejects_non_ascii_without_panic() {
        assert_eq!(super::split_reply("200 ok"), Some((200, true, "ok")));
        assert_eq!(super::split_reply("701-x"), Some((701, false, "x")));
        assert_eq!(super::split_reply("\u{e9}200 x"), None);
        assert_eq!(super::split_reply("20\u{e9}x"), None);
    }

    use super::*;
    #[test]
    fn body_escaping() {
        assert_eq!(escape_body("hi\n.dot"), "hi\r\n..dot\r\n.\r\n");
        assert_eq!(ssip(50), 0);
        assert_eq!(ssip(100), 100);
        assert_eq!(ssip(0), -100);
    }

    #[test]
    fn reader_splits_events_from_replies() {
        let data = b"208 OK CLIENT NAME SET\r\n701-1\r\n701-1\r\n701 BEGIN\r\n225-17\r\n225 OK MESSAGE QUEUED\r\n702-1\r\n702 END\r\n";
        let (tx, rx) = mpsc::channel();
        let sp = Arc::new(AtomicBool::new(false));
        read_loop(BufReader::new(&data[..]), tx, sp.clone());
        let replies: Vec<_> = rx.try_iter().collect();
        assert_eq!(replies.len(), 2);
        assert_eq!(replies[0].0, 208);
        assert_eq!(replies[1], (225, vec!["17".into(), "OK MESSAGE QUEUED".into()]));
        assert!(!sp.load(Ordering::SeqCst));
    }
}
