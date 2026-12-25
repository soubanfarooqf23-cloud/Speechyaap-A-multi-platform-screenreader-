//! speechyaap-eci-host <library|fake> [--engine-audio]
//!
//! Loads an Eloquence/IBM ECI library the user supplies and serves
//! Speechyaap's line protocol on stdin/stdout (see `speechyaap-speech/src/eci.rs`).
//! Running out of process lets a 64-bit Speechyaap use a 32-bit engine, and
//! isolates engine crashes.
//!
//! By default the engine renders into a buffer (ECI's waveform callback) and
//! the audio is sent to Speechyaap as `A <base64 PCM>` lines, so Speechyaap plays
//! it itself: speech starts sooner, stops at once, and follows ducking,
//! sound split and the audio device like every other voice.
//! `--engine-audio` keeps the engine's own audio output instead.
//!
//! The callback and parameter use follow the ECI API as the IBMTTS NVDA
//! driver uses it (GPL, David CM and others).

use std::ffi::{c_int, c_long, c_void, CString};
use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

type Hand = *mut c_void;

// ECI enums (eci.h).
const ECI_SYNTH_MODE: c_int = 0;
const ECI_INPUT_TYPE: c_int = 1;
const ECI_SAMPLE_RATE: c_int = 5;
const ECI_LANGUAGE_DIALECT: c_int = 9;
const ECI_HEAD_SIZE: c_int = 1;
const ECI_PITCH_BASELINE: c_int = 2;
const ECI_PITCH_FLUCTUATION: c_int = 3;
const ECI_ROUGHNESS: c_int = 4;
const ECI_BREATHINESS: c_int = 5;
const ECI_SPEED: c_int = 6;
const ECI_VOLUME: c_int = 7;
const MSG_WAVEFORM: c_int = 0;
const MSG_INDEX: c_int = 2;
const DATA_PROCESSED: c_int = 1;
const DATA_ABORT: c_int = 2;
/// Index inserted after each utterance: its reply means all audio was sent.
const END_MARK: c_int = 0xffff;
/// Samples per callback (about 0.3 s at 11025 Hz, as the NVDA driver uses).
const BUF_SAMPLES: usize = 3300;

/// Lines to the client. Shared with the engine callback.
static OUT: Mutex<()> = Mutex::new(());
/// Set while a cancel is in progress: the callback aborts synthesis.
static CANCEL: AtomicBool = AtomicBool::new(false);
/// Set by the end-of-utterance index reply.
static ENDED: AtomicBool = AtomicBool::new(false);
static BUF: AtomicPtr<i16> = AtomicPtr::new(std::ptr::null_mut());
/// When the engine last delivered audio (ms since START).
static LAST_AUDIO: AtomicU64 = AtomicU64::new(0);
static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

fn now_ms() -> u64 {
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

fn send_line(line: &str) {
    let _g = OUT.lock().unwrap_or_else(|e| e.into_inner());
    let mut o = std::io::stdout().lock();
    let _ = writeln!(o, "{line}");
    let _ = o.flush();
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 (the host has no dependencies but libloading).
fn b64(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        s.push(B64[(n >> 18) as usize & 63] as char);
        s.push(B64[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 { B64[(n >> 6) as usize & 63] as char } else { '=' });
        s.push(if c.len() > 2 { B64[n as usize & 63] as char } else { '=' });
    }
    s
}

fn send_audio(samples: &[i16]) {
    if samples.is_empty() {
        return;
    }
    let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    send_line(&format!("A {}", b64(&bytes)));
}

extern "system" fn callback(_h: Hand, msg: c_int, lparam: c_long, _data: *mut c_void) -> c_int {
    if CANCEL.load(Ordering::SeqCst) {
        return DATA_ABORT;
    }
    match msg {
        MSG_WAVEFORM => {
            let p = BUF.load(Ordering::SeqCst);
            let n = (lparam.max(0) as usize).min(BUF_SAMPLES);
            LAST_AUDIO.store(now_ms(), Ordering::SeqCst);
            if !p.is_null() && n > 0 {
                // SAFETY: the engine filled `n` samples of the buffer it was given.
                let s = unsafe { std::slice::from_raw_parts(p, n) };
                send_audio(s);
            }
        }
        MSG_INDEX if lparam as c_int == END_MARK => ENDED.store(true, Ordering::SeqCst),
        _ => {}
    }
    DATA_PROCESSED
}

trait Engine {
    fn speak(&mut self, text: &str);
    fn stop(&mut self);
    /// Also drives synthesis: ECI renders and calls back from inside it.
    fn speaking(&mut self) -> bool;
    fn set(&mut self, what: char, v: i32);
    fn languages(&mut self) -> Vec<i32>;
    fn set_language(&mut self, dialect: i32) -> bool;
    /// Deliver audio still on its way after the end of an utterance.
    fn drain(&mut self) {}
}

type FnNew = unsafe extern "system" fn() -> Hand;
type FnNewEx = unsafe extern "system" fn(c_int) -> Hand;

struct Eci {
    _lib: libloading::Library,
    h: Hand,
    add_text: unsafe extern "system" fn(Hand, *const c_void) -> c_int,
    synthesize: unsafe extern "system" fn(Hand) -> c_int,
    stop: unsafe extern "system" fn(Hand) -> c_int,
    speaking: unsafe extern "system" fn(Hand) -> c_int,
    set_param: unsafe extern "system" fn(Hand, c_int, c_int) -> c_int,
    get_param: unsafe extern "system" fn(Hand, c_int) -> c_int,
    set_voice_param: unsafe extern "system" fn(Hand, c_int, c_int, c_int) -> c_int,
    copy_voice: unsafe extern "system" fn(Hand, c_int, c_int) -> c_int,
    insert_index: Option<unsafe extern "system" fn(Hand, c_int) -> c_int>,
    available: Option<unsafe extern "system" fn(*mut c_int, *mut c_int) -> c_int>,
    /// Engine renders into our buffer (false = it plays itself).
    buffered: bool,
    /// Voice settings, re-applied after a language switch resets them.
    vparams: std::collections::BTreeMap<char, i32>,
}

impl Eci {
    fn load(path: &str, buffered: bool) -> Result<Self, String> {
        unsafe {
            let lib = libloading::Library::new(path).map_err(|e| format!("load {path}: {e}"))?;
            macro_rules! sym {
                ($n:literal) => {
                    *lib.get($n).map_err(|e| format!("missing {}: {e}", String::from_utf8_lossy($n)))?
                };
            }
            macro_rules! opt {
                ($n:literal) => {
                    lib.get($n).ok().map(|s| *s)
                };
            }
            let new: FnNew = sym!(b"eciNew\0");
            let new_ex: Option<FnNewEx> = opt!(b"eciNewEx\0");
            let dialect = std::env::var("SPEECHYAAP_ECI_DIALECT").ok().and_then(|v| parse_int(&v));
            let h = match (new_ex, dialect) {
                (Some(f), Some(d)) => {
                    let h = f(d);
                    if h.is_null() {
                        new()
                    } else {
                        h
                    }
                }
                _ => new(),
            };
            if h.is_null() {
                return Err("eciNew failed (engine not licensed or data files missing)".into());
            }
            let set_param: unsafe extern "system" fn(Hand, c_int, c_int) -> c_int = sym!(b"eciSetParam\0");
            let mut buffered = buffered;
            if buffered {
                let register: Option<unsafe extern "system" fn(Hand, extern "system" fn(Hand, c_int, c_long, *mut c_void) -> c_int, *mut c_void)> =
                    opt!(b"eciRegisterCallback\0");
                let out_buf: Option<unsafe extern "system" fn(Hand, c_int, *mut i16) -> c_int> = opt!(b"eciSetOutputBuffer\0");
                match (register, out_buf) {
                    (Some(reg), Some(ob)) => {
                        let buf: &'static mut [i16] = Box::leak(vec![0i16; BUF_SAMPLES].into_boxed_slice());
                        BUF.store(buf.as_mut_ptr(), Ordering::SeqCst);
                        reg(h, callback, std::ptr::null_mut());
                        if ob(h, BUF_SAMPLES as c_int, buf.as_mut_ptr()) == 0 {
                            buffered = false;
                        } else {
                            // Required for buffered audio (as the NVDA driver does).
                            set_param(h, ECI_SYNTH_MODE, 1);
                        }
                    }
                    _ => buffered = false,
                }
            }
            // Text with annotations: Speechyaap strips backquotes from user text.
            set_param(h, ECI_INPUT_TYPE, 1);
            if let Some(r) = std::env::var("SPEECHYAAP_ECI_RATE").ok().and_then(|v| v.parse::<c_int>().ok()) {
                set_param(h, ECI_SAMPLE_RATE, r.clamp(0, 2));
            }
            Ok(Eci {
                add_text: sym!(b"eciAddText\0"),
                synthesize: sym!(b"eciSynthesize\0"),
                stop: sym!(b"eciStop\0"),
                speaking: sym!(b"eciSpeaking\0"),
                set_voice_param: sym!(b"eciSetVoiceParam\0"),
                copy_voice: sym!(b"eciCopyVoice\0"),
                get_param: sym!(b"eciGetParam\0"),
                insert_index: opt!(b"eciInsertIndex\0"),
                available: opt!(b"eciGetAvailableLanguages\0"),
                set_param,
                buffered,
                vparams: Default::default(),
                h,
                _lib: lib,
            })
        }
    }

    fn sample_rate(&self) -> u32 {
        match unsafe { (self.get_param)(self.h, ECI_SAMPLE_RATE) } {
            0 => 8000,
            2 => 22050,
            _ => 11025,
        }
    }
}

fn parse_int(s: &str) -> Option<i32> {
    let s = s.trim();
    match s.strip_prefix("0x") {
        Some(h) => i32::from_str_radix(h, 16).ok(),
        None => s.parse().ok(),
    }
}

/// ECI expects the ANSI code page; map to Latin-1 and drop the rest.
fn to_latin1(text: &str) -> CString {
    let bytes: Vec<u8> = text
        .chars()
        .map(|c| match c {
            // Typographic punctuation the engine knows in code page 1252.
            '\u{2018}' | '\u{2019}' => b'\'',
            '\u{201C}' | '\u{201D}' => b'"',
            '\u{2013}' => 0x96,
            '\u{2014}' => 0x97,
            '\u{2026}' => 0x85,
            '\u{20AC}' => 0x80,
            '`' | '\0' => b' ',
            c if (c as u32) < 256 => c as u32 as u8,
            _ => b' ',
        })
        .collect();
    CString::new(bytes).unwrap_or_default()
}

impl Engine for Eci {
    fn speak(&mut self, text: &str) {
        let c = to_latin1(text);
        ENDED.store(false, Ordering::SeqCst);
        CANCEL.store(false, Ordering::SeqCst);
        LAST_AUDIO.store(now_ms(), Ordering::SeqCst);
        unsafe {
            (self.add_text)(self.h, c.as_ptr() as *const c_void);
            if let Some(ix) = self.insert_index.filter(|_| self.buffered) {
                ix(self.h, END_MARK);
            }
            (self.synthesize)(self.h);
        }
    }
    fn stop(&mut self) {
        CANCEL.store(true, Ordering::SeqCst);
        unsafe {
            (self.stop)(self.h);
        }
        CANCEL.store(false, Ordering::SeqCst);
    }
    fn speaking(&mut self) -> bool {
        // Window messages drive synthesis (the engine's hidden window).
        pump_messages();
        if !self.buffered || self.insert_index.is_none() {
            return unsafe { (self.speaking)(self.h) != 0 };
        }
        // Buffered: eciSpeaking is unreliable there (it can turn false
        // mid-sentence, or stay true after the end). The index placed after
        // the text says when all audio has come; as a safety net, an engine
        // that has been silent for 3 s and says it is idle is done.
        if ENDED.load(Ordering::SeqCst) {
            return false;
        }
        let quiet = now_ms().saturating_sub(LAST_AUDIO.load(Ordering::SeqCst)) > 3000;
        !(quiet && unsafe { (self.speaking)(self.h) } == 0)
    }
    fn set(&mut self, what: char, v: i32) {
        if what != 'O' {
            self.vparams.insert(what, v);
        }
        unsafe {
            match what {
                // Speechyaap sends the engine speed itself (0..250).
                'R' => (self.set_voice_param)(self.h, 0, ECI_SPEED, v.clamp(0, 250)),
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
    fn drain(&mut self) {
        if !self.buffered {
            return;
        }
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_millis(300) {
            pump_messages();
            let busy = unsafe { (self.speaking)(self.h) } != 0;
            let quiet = now_ms().saturating_sub(LAST_AUDIO.load(Ordering::SeqCst)) > 40;
            if quiet && (!busy || t0.elapsed() > Duration::from_millis(60)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    fn languages(&mut self) -> Vec<i32> {
        let Some(f) = self.available else { return vec![] };
        let mut n: c_int = 0;
        unsafe {
            f(std::ptr::null_mut(), &mut n);
            if n <= 0 || n > 64 {
                return vec![];
            }
            let mut v = vec![0 as c_int; n as usize];
            f(v.as_mut_ptr(), &mut n);
            v.truncate(n.max(0) as usize);
            v
        }
    }
    fn set_language(&mut self, dialect: i32) -> bool {
        let ok = unsafe { (self.set_param)(self.h, ECI_LANGUAGE_DIALECT, dialect) } >= 0;
        // A new language loads its own voice: restore the user's settings.
        for (c, v) in self.vparams.clone() {
            self.set(c, v);
        }
        ok
    }
}

/// ECI on Windows drives synthesis with window messages on its thread.
#[cfg(windows)]
fn pump_messages() {
    #[repr(C)]
    struct Msg([usize; 8]);
    #[link(name = "user32")]
    extern "system" {
        fn PeekMessageW(msg: *mut Msg, hwnd: *mut c_void, min: u32, max: u32, remove: u32) -> i32;
        fn TranslateMessage(msg: *const Msg) -> i32;
        fn DispatchMessageW(msg: *const Msg) -> isize;
    }
    let mut m = Msg([0; 8]);
    unsafe {
        let mut n = 0;
        while n < 200 && PeekMessageW(&mut m, std::ptr::null_mut(), 0, 0, 1) != 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
            n += 1;
        }
    }
}

#[cfg(not(windows))]
fn pump_messages() {}

/// Simulator: renders a quiet tone, 2 ms per character, through the same
/// audio path as the real engine. Lets the client and the test suite
/// exercise the exact protocol without a licensed engine.
struct Fake {
    pending: usize,
    phase: f32,
    buffered: bool,
    until: Option<Instant>,
}

impl Engine for Fake {
    fn speak(&mut self, text: &str) {
        eprintln!("[fake-eci] {text}");
        let n = 2 * text.chars().count() + 5;
        if self.buffered {
            self.pending += n * 11025 / 1000;
        } else {
            self.until = Some(Instant::now() + Duration::from_millis(n as u64));
        }
    }
    fn stop(&mut self) {
        self.pending = 0;
        self.until = None;
    }
    fn speaking(&mut self) -> bool {
        if !self.buffered {
            return self.until.is_some_and(|u| Instant::now() < u);
        }
        if self.pending == 0 {
            // Like the real engine: the end index arrives, speaking stays on.
            ENDED.store(true, Ordering::SeqCst);
            return true;
        }
        let n = self.pending.min(256);
        let chunk: Vec<i16> = (0..n)
            .map(|_| {
                self.phase += 2.0 * std::f32::consts::PI * 220.0 / 11025.0;
                (self.phase.sin() * 3000.0) as i16
            })
            .collect();
        send_audio(&chunk);
        self.pending -= n;
        true
    }
    fn set(&mut self, _: char, _: i32) {}
    fn languages(&mut self) -> Vec<i32> {
        vec![0x10000, 0x10001, 0x20000]
    }
    fn set_language(&mut self, _: i32) -> bool {
        true
    }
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
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = args.first().cloned().unwrap_or_default();
    let buffered = !args.iter().any(|a| a == "--engine-audio");
    let (mut engine, rate): (Box<dyn Engine>, u32) = if arg == "fake" {
        (Box::new(Fake { pending: 0, phase: 0.0, buffered, until: None }), 11025)
    } else {
        match Eci::load(&arg, buffered) {
            Ok(e) => {
                let rate = if e.buffered { e.sample_rate() } else { 0 };
                (Box::new(e), rate)
            }
            Err(e) => {
                send_line(&format!("ERR {e}"));
                return;
            }
        }
    };
    // RATE 0 = the engine plays its own audio.
    send_line(&format!("RATE {rate}"));
    let langs = engine.languages();
    if !langs.is_empty() {
        send_line(&format!("LANGS {}", langs.iter().map(|l| format!("{l:#x}")).collect::<Vec<_>>().join(",")));
    }
    send_line("READY");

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
    // Utterances received: `B n` tells the client which one audio belongs to.
    let mut seq: u64 = 0;
    loop {
        // While speaking, come back every 5 ms to drive the engine.
        let wait = if was_speaking { Duration::from_millis(5) } else { Duration::from_millis(50) };
        match rx.recv_timeout(wait) {
            Ok(line) => {
                let (cmd, rest) = line.split_at(line.len().min(1));
                let rest = rest.trim_start();
                match cmd {
                    "S" => {
                        if was_speaking {
                            // Speak while speaking: the new text replaces the old.
                            engine.stop();
                            send_line("E");
                        }
                        seq += 1;
                        send_line(&format!("B {seq}"));
                        engine.speak(&unescape(rest));
                        was_speaking = true;
                    }
                    "C" => {
                        engine.stop();
                        if was_speaking {
                            was_speaking = false;
                            send_line("E");
                        }
                    }
                    "L" => {
                        if let Some(d) = parse_int(rest) {
                            engine.set_language(d);
                        }
                    }
                    "R" | "P" | "V" | "O" | "I" | "H" | "U" | "A" => engine.set(cmd.chars().next().unwrap_or('R'), rest.parse().unwrap_or(50)),
                    "Q" => break,
                    _ => {}
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        // Buffered engines report the end with the index after the text
        // (eciSpeaking can stay true there); the engine's own audio ends
        // when eciSpeaking turns false.
        if was_speaking && (!engine.speaking() || ENDED.swap(false, Ordering::SeqCst)) {
            // The last, partly filled buffer can come just after the end
            // index (at high speeds): keep the engine running briefly.
            engine.drain();
            was_speaking = false;
            send_line("E");
        }
        if !alive.load(Ordering::SeqCst) && !was_speaking {
            break;
        }
    }
    engine.stop();
}

#[cfg(test)]
mod tests {
    #[test]
    fn base64_matches_standard() {
        assert_eq!(super::b64(b""), "");
        assert_eq!(super::b64(b"f"), "Zg==");
        assert_eq!(super::b64(b"fo"), "Zm8=");
        assert_eq!(super::b64(b"foo"), "Zm9v");
        assert_eq!(super::b64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn latin1_drops_backquotes_and_maps_typography() {
        let c = super::to_latin1("it\u{2019}s `vs999 caf\u{e9}\u{2026}");
        assert_eq!(c.as_bytes(), b"it's  vs999 caf\xe9\x85");
    }
}
