//! speechyaap-eci-host <library|fake>
//!
//! Loads an Eloquence/IBM ECI library and serves Speechyaap's line protocol on
//! stdin/stdout (see `speechyaap-speech/src/eci.rs`). Running out of process lets
//! a 64-bit Speechyaap use the 32-bit engine, and isolates engine crashes.

use std::ffi::{c_int, c_void, CString};
use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

type Hand = *mut c_void;

// ECI enums (eci.h).
const ECI_INPUT_TYPE: c_int = 1;
const ECI_SPEED: c_int = 6;
const ECI_VOLUME: c_int = 7;
const ECI_PITCH_BASELINE: c_int = 2;
const ECI_HEAD_SIZE: c_int = 1;
const ECI_PITCH_FLUCTUATION: c_int = 3;
const ECI_ROUGHNESS: c_int = 4;
const ECI_BREATHINESS: c_int = 5;

trait Engine {
    fn speak(&mut self, text: &str);
    fn stop(&mut self);
    fn speaking(&mut self) -> bool;
    fn set(&mut self, what: char, v: i32);
}

struct Eci {
    _lib: libloading::Library,
    h: Hand,
    add_text: unsafe extern "system" fn(Hand, *const c_void) -> c_int,
    synthesize: unsafe extern "system" fn(Hand) -> c_int,
    stop: unsafe extern "system" fn(Hand) -> c_int,
    speaking: unsafe extern "system" fn(Hand) -> c_int,
    set_voice_param: unsafe extern "system" fn(Hand, c_int, c_int, c_int) -> c_int,
    copy_voice: unsafe extern "system" fn(Hand, c_int, c_int) -> c_int,
}

impl Eci {
    fn load(path: &str) -> Result<Self, String> {
        unsafe {
            let lib = libloading::Library::new(path).map_err(|e| format!("load {path}: {e}"))?;
            macro_rules! sym {
                ($n:literal) => {
                    *lib.get($n).map_err(|e| format!("missing {}: {e}", String::from_utf8_lossy($n)))?
                };
            }
            let new: unsafe extern "system" fn() -> Hand = sym!(b"eciNew\0");
            let set_param: unsafe extern "system" fn(Hand, c_int, c_int) -> c_int = sym!(b"eciSetParam\0");
            let h = new();
            if h.is_null() {
                return Err("eciNew failed (engine not licensed or data files missing)".into());
            }
            // Plain text input, annotations enabled for our own use only.
            set_param(h, ECI_INPUT_TYPE, 1);
            Ok(Eci {
                add_text: sym!(b"eciAddText\0"),
                synthesize: sym!(b"eciSynthesize\0"),
                stop: sym!(b"eciStop\0"),
                speaking: sym!(b"eciSpeaking\0"),
                set_voice_param: sym!(b"eciSetVoiceParam\0"),
                copy_voice: sym!(b"eciCopyVoice\0"),
                h,
                _lib: lib,
            })
        }
    }
}

/// ECI expects the ANSI code page; map to Latin-1 and drop the rest.
fn to_latin1(text: &str) -> CString {
    let bytes: Vec<u8> = text.chars().map(|c| if (c as u32) < 256 && c != '\0' { c as u32 as u8 } else { b' ' }).collect();
    CString::new(bytes).unwrap_or_default()
}

impl Engine for Eci {
    fn speak(&mut self, text: &str) {
        let c = to_latin1(text);
        unsafe {
            (self.add_text)(self.h, c.as_ptr() as *const c_void);
            (self.synthesize)(self.h);
        }
    }
    fn stop(&mut self) {
        unsafe {
            (self.stop)(self.h);
        }
    }
    fn speaking(&mut self) -> bool {
        unsafe { (self.speaking)(self.h) != 0 }
    }
    fn set(&mut self, what: char, v: i32) {
        unsafe {
            match what {
                // NVDA scale 0..100 → ECI speed 0..250 (NVDA's Eloquence mapping tops out near 150 without rate boost).
                'R' => (self.set_voice_param)(self.h, 0, ECI_SPEED, v * 250 / 100),
                'P' => (self.set_voice_param)(self.h, 0, ECI_PITCH_BASELINE, v),
                'V' => (self.set_voice_param)(self.h, 0, ECI_VOLUME, v),
                'I' => (self.set_voice_param)(self.h, 0, ECI_PITCH_FLUCTUATION, v),
                'H' => (self.set_voice_param)(self.h, 0, ECI_HEAD_SIZE, v),
                'U' => (self.set_voice_param)(self.h, 0, ECI_ROUGHNESS, v),
                'A' => (self.set_voice_param)(self.h, 0, ECI_BREATHINESS, v),
                'O' => (self.copy_voice)(self.h, v, 0),
                _ => 0,
            };
        }
    }
}

/// Simulator: "speaks" for 2 ms per character. Lets the client and the test
/// suite exercise the exact protocol without a licensed engine.
struct Fake {
    until: Option<Instant>,
}

impl Engine for Fake {
    fn speak(&mut self, text: &str) {
        eprintln!("[fake-eci] {text}");
        self.until = Some(Instant::now() + Duration::from_millis(2 * text.chars().count() as u64 + 5));
    }
    fn stop(&mut self) {
        self.until = None;
    }
    fn speaking(&mut self) -> bool {
        self.until.is_some_and(|u| Instant::now() < u)
    }
    fn set(&mut self, _: char, _: i32) {}
}

fn unescape(text: &str) -> String {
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

fn main() {
    let arg = std::env::args().nth(1).unwrap_or_default();
    let mut out = std::io::stdout();
    let mut engine: Box<dyn Engine> = if arg == "fake" {
        Box::new(Fake { until: None })
    } else {
        match Eci::load(&arg) {
            Ok(e) => Box::new(e),
            Err(e) => {
                let _ = writeln!(out, "ERR {e}");
                return;
            }
        }
    };
    let _ = writeln!(out, "READY");
    let _ = out.flush();

    // Read commands on a thread; the engine stays on the main thread (ECI
    // handles are thread-affine).
    let (tx, rx) = mpsc::channel::<String>();
    let alive = Arc::new(AtomicBool::new(true));
    let a2 = alive.clone();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            match line {
                Ok(l) => {
                    if tx.send(l).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        a2.store(false, Ordering::SeqCst);
    });

    let mut was_speaking = false;
    loop {
        match rx.recv_timeout(Duration::from_millis(10)) {
            Ok(line) => {
                let (cmd, rest) = line.split_at(line.len().min(1));
                let rest = rest.trim_start();
                match cmd {
                    "S" => {
                        engine.speak(&unescape(rest));
                        was_speaking = true;
                        let _ = writeln!(out, "B");
                    }
                    "C" => {
                        engine.stop();
                        if was_speaking {
                            was_speaking = false;
                            let _ = writeln!(out, "E");
                        }
                    }
                    "R" | "P" | "V" | "O" | "I" | "H" | "U" | "A" => engine.set(cmd.chars().next().unwrap(), rest.parse().unwrap_or(50)),
                    "Q" => break,
                    _ => {}
                }
                let _ = out.flush();
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        if was_speaking && !engine.speaking() {
            was_speaking = false;
            let _ = writeln!(out, "E");
            let _ = out.flush();
        }
        if !alive.load(Ordering::SeqCst) && !was_speaking {
            break;
        }
    }
    engine.stop();
}
