//! Speech queue running on a dedicated thread (NVDA's `speech.manager`).
//!
//! The UI/event thread never waits for the synthesizer: it posts messages and
//! continues. That gives a fixed, tiny latency between an accessibility event
//! and the synth call, independent of how slow the engine is.

use crate::sync::LockExt;
use super::Synth;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Priority {
    /// Interrupts the current utterance, keeps the rest of the queue.
    Now,
    /// Spoken after the current utterance, ahead of the queue.
    Next,
    Normal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SpeechMode {
    #[default]
    Talk,
    Beeps,
    OnDemand,
    Off,
}

impl SpeechMode {
    pub fn next(self) -> Self {
        match self {
            SpeechMode::Talk => SpeechMode::Beeps,
            SpeechMode::Beeps => SpeechMode::OnDemand,
            SpeechMode::OnDemand => SpeechMode::Off,
            SpeechMode::Off => SpeechMode::Talk,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            SpeechMode::Talk => "talk",
            SpeechMode::Beeps => "beeps",
            SpeechMode::OnDemand => "on-demand",
            SpeechMode::Off => "off",
        }
    }
}

type SynthAction = Box<dyn FnOnce(&mut dyn Synth) + Send>;
pub type SpeechObserver = Box<dyn Fn(&str) + Send>;

enum Msg {
    /// One utterance: its (text, language) runs in spoken order.
    Speak { runs: Vec<(String, String)>, prio: Priority, tag: usize, pitch: Option<u8> },
    Cancel,
    Pause(bool),
    Rate(u8),
    Pitch(u8),
    Volume(u8),
    Voice(String),
    With(SynthAction),
    Replace(Box<dyn Synth>),
    Shutdown,
}

const HISTORY_CAP: usize = 500;

pub struct SpeechManager {
    tx: mpsc::Sender<Msg>,
    idle: Arc<AtomicBool>,
    /// Speak messages sent but not yet received by the speech thread.
    pending: Arc<AtomicUsize>,
    /// Tag of the utterance being spoken (say-all progress tracking).
    current_tag: Arc<AtomicUsize>,
    mode: Mutex<SpeechMode>,
    history: Mutex<VecDeque<String>>,
    history_pos: Mutex<Option<usize>>,
    /// Called for every utterance (speech viewer, braille flash messages).
    pub observer: Mutex<Option<SpeechObserver>>,
    /// Automatic language switching: the user's language ("en"), or None
    /// when switching is off.
    language: Mutex<Option<String>>,
    pub beep: Mutex<Option<Box<dyn Fn() + Send>>>,
    handle: Mutex<Option<thread::JoinHandle<()>>>,
}

impl SpeechManager {
    pub fn new(synth: Box<dyn Synth>) -> Self {
        let (tx, rx) = mpsc::channel::<Msg>();
        let idle = Arc::new(AtomicBool::new(true));
        let current_tag = Arc::new(AtomicUsize::new(0));
        let pending = Arc::new(AtomicUsize::new(0));
        let (idle2, tag2, pend2) = (idle.clone(), current_tag.clone(), pending.clone());
        let handle = thread::Builder::new()
            .name("speech".into())
            .spawn(move || run(synth, rx, idle2, tag2, pend2))
            .expect("spawn speech thread");
        SpeechManager {
            tx,
            idle,
            pending,
            current_tag,
            mode: Mutex::new(SpeechMode::Talk),
            history: Mutex::new(VecDeque::with_capacity(64)),
            history_pos: Mutex::new(None),
            observer: Mutex::new(None),
            language: Mutex::new(None),
            beep: Mutex::new(None),
            handle: Mutex::new(Some(handle)),
        }
    }

    /// Turn automatic language switching on (with the user's language) or
    /// off (None).
    pub fn set_auto_language(&self, own: Option<String>) {
        *self.language.lock_ok() = own;
    }

    pub fn mode(&self) -> SpeechMode {
        *self.mode.lock_ok()
    }
    pub fn set_mode(&self, m: SpeechMode) {
        *self.mode.lock_ok() = m;
    }

    fn record(&self, text: &str) {
        let mut h = self.history.lock_ok();
        if h.back().map(|s| s.as_str()) != Some(text) {
            if h.len() == HISTORY_CAP {
                h.pop_front();
            }
            h.push_back(text.to_string());
        }
        drop(h);
        *self.history_pos.lock_ok() = None;
        if let Some(obs) = self.observer.lock_ok().as_ref() {
            obs(text);
        }
    }

    /// Speak with a priority. Returns immediately.
    pub fn speak(&self, text: impl Into<String>, prio: Priority) {
        self.speak_tagged(text, prio, 0, false);
    }

    /// Speak even in on-demand mode (explicit user queries such as speechyaap+f12).
    pub fn speak_on_demand(&self, text: impl Into<String>) {
        if self.mode() == SpeechMode::Off {
            return;
        }
        self.cancel();
        self.speak_tagged(text, Priority::Now, 0, true);
    }

    /// Speak interrupting everything (focus changes).
    pub fn speak_interrupt(&self, text: impl Into<String>) {
        self.cancel();
        self.speak(text, Priority::Normal);
    }

    pub fn speak_tagged(&self, text: impl Into<String>, prio: Priority, tag: usize, on_demand: bool) {
        self.speak_pitched(text, prio, tag, on_demand, None);
    }

    /// Like `speak_tagged`, with this utterance spoken at `pitch` (0..100) and the
    /// base pitch restored afterwards.
    pub fn speak_pitched(&self, text: impl Into<String>, prio: Priority, tag: usize, on_demand: bool, pitch: Option<u8>) {
        let text = text.into();
        if text.trim().is_empty() {
            return;
        }
        match self.mode() {
            SpeechMode::Off => return,
            SpeechMode::OnDemand if !on_demand => return,
            SpeechMode::Beeps if !on_demand => {
                if let Some(b) = self.beep.lock_ok().as_ref() {
                    b();
                }
                return;
            }
            _ => {}
        }
        self.record(&text);
        let own = self.language.lock_ok().clone();
        let runs = match &own {
            Some(own) => super::lang::detect(&text, own)
                .into_iter()
                .map(|r| (r.text, if r.lang == *own { String::new() } else { r.lang }))
                .collect::<Vec<_>>(),
            None => vec![(text, String::new())],
        };
        self.send_speak(runs, prio, tag, pitch.map(|p| p.min(100)));
    }

    /// Send one utterance as a single message so priority handling happens once.
    fn send_speak(&self, runs: Vec<(String, String)>, prio: Priority, tag: usize, pitch: Option<u8>) {
        self.pending.fetch_add(1, Ordering::SeqCst);
        self.idle.store(false, Ordering::SeqCst);
        if self.tx.send(Msg::Speak { runs, prio, tag, pitch }).is_err() {
            self.pending.fetch_sub(1, Ordering::SeqCst);
        }
    }

    pub fn cancel(&self) {
        let _ = self.tx.send(Msg::Cancel);
    }
    pub fn pause(&self, paused: bool) {
        let _ = self.tx.send(Msg::Pause(paused));
    }
    pub fn set_rate(&self, v: u8) {
        let _ = self.tx.send(Msg::Rate(v.min(100)));
    }
    pub fn set_pitch(&self, v: u8) {
        let _ = self.tx.send(Msg::Pitch(v.min(100)));
    }
    pub fn set_volume(&self, v: u8) {
        let _ = self.tx.send(Msg::Volume(v.min(100)));
    }
    /// Engine-specific voice shaping (see `Synth::set_param`).
    pub fn set_param(&self, name: &'static str, v: u8) {
        let v = v.min(100);
        let _ = self.tx.send(Msg::With(Box::new(move |s| s.set_param(name, v))));
    }
    pub fn set_voice(&self, id: impl Into<String>) {
        let _ = self.tx.send(Msg::Voice(id.into()));
    }
    pub fn replace_synth(&self, s: Box<dyn Synth>) {
        let _ = self.tx.send(Msg::Replace(s));
    }

    /// Run a closure on the speech thread with the synth (voice listing etc.).
    pub fn with_synth<R: Send + 'static>(&self, f: impl FnOnce(&mut dyn Synth) -> R + Send + 'static) -> Option<R> {
        let (rtx, rrx) = mpsc::channel();
        let _ = self.tx.send(Msg::With(Box::new(move |s| {
            let _ = rtx.send(f(s));
        })));
        rrx.recv_timeout(Duration::from_secs(3)).ok()
    }

    pub fn is_idle(&self) -> bool {
        self.pending.load(Ordering::SeqCst) == 0 && self.idle.load(Ordering::SeqCst)
    }
    pub fn current_tag(&self) -> usize {
        self.current_tag.load(Ordering::SeqCst)
    }

    /// Block until the queue drains (tests and say-all).
    pub fn wait_idle(&self, timeout: Duration) -> bool {
        let start = Instant::now();
        while start.elapsed() < timeout {
            if self.is_idle() {
                return true;
            }
            thread::sleep(Duration::from_millis(5));
        }
        false
    }

    // --- Speech history (Speechyaap addition: NVDA has no built-in history review)

    pub fn history_step(&self, back: bool) -> Option<String> {
        let h = self.history.lock_ok();
        if h.is_empty() {
            return None;
        }
        let mut pos = self.history_pos.lock_ok();
        let last = h.len() - 1;
        let p = match (*pos, back) {
            (None, _) => last,
            (Some(p), true) => p.saturating_sub(1),
            (Some(p), false) => (p + 1).min(last),
        };
        *pos = Some(p);
        h.get(p).cloned()
    }

    pub fn last_spoken(&self) -> Option<String> {
        self.history.lock_ok().back().cloned()
    }

    /// Speak a history entry without adding it to history.
    pub fn speak_history_entry(&self, text: &str) {
        self.cancel();
        self.send_speak(vec![(text.to_string(), String::new())], Priority::Now, 0, None);
    }

    pub fn shutdown(&self) {
        let _ = self.tx.send(Msg::Shutdown);
        if let Some(h) = self.handle.lock_ok().take() {
            let _ = h.join();
        }
    }
}

impl Drop for SpeechManager {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Shutdown);
    }
}

type Utt = (String, usize, String, Option<u8>);

/// Base pitch and whether the current utterance runs at a raised one.
#[derive(Default)]
struct PitchState {
    base: Option<u8>,
    raised: bool,
}

/// Milliseconds one character may take at `rate` (0..=100): 300 slowest, 50 fastest.
fn ms_per_char(rate: u8) -> f64 {
    300.0 - 2.5 * f64::from(rate.min(100))
}

fn utterance_budget(rate: u8, chars: usize) -> Duration {
    Duration::from_millis(4000 + (ms_per_char(rate) * chars as f64) as u64)
}

fn run(mut synth: Box<dyn Synth>, rx: mpsc::Receiver<Msg>, idle: Arc<AtomicBool>, tag: Arc<AtomicUsize>, pending: Arc<AtomicUsize>) {
    let mut queue: VecDeque<Utt> = VecDeque::new();
    let mut cur_lang = String::new();
    let mut pit = PitchState::default();
    let mut speaking = false;
    let mut paused = false;
    let mut rate = 30u8; // until a Rate message: assume slow, so nothing is cut short
    // When the current utterance started and how long it may reasonably take.
    let mut deadline: Option<Instant> = None;
    loop {
        // Poll quickly while speaking so utterances chain without gaps;
        // sleep long when idle so we use no CPU.
        let timeout = if speaking || !queue.is_empty() { Duration::from_millis(8) } else { Duration::from_millis(250) };
        match rx.recv_timeout(timeout) {
            Ok(Msg::Shutdown) => {
                synth.cancel();
                return;
            }
            Ok(msg) => {
                if let Msg::Rate(v) = &msg {
                    rate = *v;
                }
                handle(msg, &mut synth, &mut queue, &mut speaking, &mut paused, &mut pit, &pending);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        // Apply the whole burst (e.g. cancel + speak) before choosing what to
        // speak, so an interrupt never lets a stale utterance start.
        while let Ok(m) = rx.try_recv() {
            if matches!(m, Msg::Shutdown) {
                synth.cancel();
                return;
            }
            if let Msg::Rate(v) = &m {
                rate = *v;
            }
            handle(m, &mut synth, &mut queue, &mut speaking, &mut paused, &mut pit, &pending);
        }
        if paused {
            // Paused time does not count against the utterance.
            deadline = deadline.map(|d| d + timeout);
            continue;
        }
        if speaking && !synth.is_speaking() {
            speaking = false;
        }
        // Watchdog: an engine that never reports the end of an utterance (a
        // hung driver, a lost audio device) must not silence Speechyaap for good.
        if speaking && deadline.is_some_and(|d| Instant::now() > d) {
            log::warn!("speech: {} did not finish an utterance in time; resetting it", synth.name());
            synth.cancel();
            speaking = false;
        }
        if !speaking && pit.raised {
            if let Some(b) = pit.base {
                synth.set_pitch(b);
            }
            pit.raised = false;
        }
        if !speaking {
            if let Some((text, t, lang, pitch)) = queue.pop_front() {
                if let (Some(p), Some(_)) = (pitch, pit.base) {
                    synth.set_pitch(p);
                    pit.raised = true;
                }
                tag.store(t, Ordering::SeqCst);
                if lang != cur_lang {
                    if !synth.set_language(&lang) && !lang.is_empty() {
                        log::debug!("no voice for language {lang}; using the current voice");
                    }
                    cur_lang = lang;
                }
                deadline = Some(Instant::now() + utterance_budget(rate, text.chars().count()));
                synth.speak(&text);
                speaking = true;
            }
        }
        idle.store(!speaking && queue.is_empty(), Ordering::SeqCst);
    }
}

fn handle(msg: Msg, synth: &mut Box<dyn Synth>, queue: &mut VecDeque<Utt>, speaking: &mut bool, paused: &mut bool, pit: &mut PitchState, pending: &AtomicUsize) {
    match msg {
        Msg::Speak { runs, prio, tag, pitch } if *paused => {
            // New speech resumes a paused voice (NVDA): otherwise everything
            // said after an accidental Shift tap would wait in silence.
            *paused = false;
            synth.pause(false);
            handle(Msg::Speak { runs, prio, tag, pitch }, synth, queue, speaking, paused, pit, pending);
        }
        Msg::Speak { runs, prio, tag, pitch } => {
            pending.fetch_sub(1, Ordering::SeqCst);
            let mut utts = runs.into_iter().map(|(text, lang)| (text, tag, lang, pitch));
            match prio {
                Priority::Now | Priority::Next => {
                    if prio == Priority::Now {
                        synth.cancel();
                        *speaking = false;
                    }
                    // Front-pushes: last run first keeps the spoken order.
                    for u in utts.rev() {
                        queue.push_front(u);
                    }
                }
                Priority::Normal => queue.extend(utts.by_ref()),
            }
        }
        Msg::Cancel => {
            queue.clear();
            synth.cancel();
            *speaking = false;
            // Cancelling while paused must also resume the engine, or its
            // audio stays paused and every later utterance waits forever.
            if std::mem::take(paused) {
                synth.pause(false);
            }
        }
        Msg::Pause(p) => {
            *paused = p;
            synth.pause(p);
        }
        Msg::Rate(v) => synth.set_rate(v),
        Msg::Pitch(v) => {
            pit.base = Some(v);
            if !pit.raised {
                synth.set_pitch(v);
            }
        }
        Msg::Volume(v) => synth.set_volume(v),
        Msg::Voice(v) => {
            synth.set_voice(&v);
        }
        Msg::With(f) => f(synth.as_mut()),
        Msg::Replace(s) => {
            synth.cancel();
            *synth = s;
            *speaking = false;
        }
        Msg::Shutdown => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::speech::CaptureSynth;

    #[test]
    fn watchdog_budget_scales_with_rate() {
        assert_eq!(ms_per_char(0) as u64, 300);
        assert_eq!(ms_per_char(50) as u64, 175);
        assert_eq!(ms_per_char(100) as u64, 50);
        assert_eq!(utterance_budget(0, 100), Duration::from_millis(34000));
    }

    /// A synth that takes 30ms per utterance, to test sequencing. "long" takes
    /// 1s, so it is still playing when interrupted even on a busy machine.
    struct Slow {
        log: Arc<Mutex<Vec<String>>>,
        until: Option<Instant>,
    }
    impl Synth for Slow {
        fn name(&self) -> &str {
            "slow"
        }
        fn speak(&mut self, t: &str) {
            self.log.lock_ok().push(t.into());
            let ms = if t == "long" { 1000 } else { 30 };
            self.until = Some(Instant::now() + Duration::from_millis(ms));
        }
        fn cancel(&mut self) {
            if self.until.take().is_some() {
                self.log.lock_ok().push("<cancel>".into());
            }
        }
        fn is_speaking(&self) -> bool {
            self.until.is_some_and(|u| Instant::now() < u)
        }
    }

    struct PitchLog(Arc<Mutex<Vec<String>>>, Option<Instant>);
    impl Synth for PitchLog {
        fn name(&self) -> &str {
            "pitchlog"
        }
        fn speak(&mut self, t: &str) {
            self.0.lock_ok().push(t.into());
            self.1 = Some(Instant::now() + Duration::from_millis(20));
        }
        fn cancel(&mut self) {
            self.1 = None;
        }
        fn is_speaking(&self) -> bool {
            self.1.is_some_and(|u| Instant::now() < u)
        }
        fn set_pitch(&mut self, p: u8) {
            self.0.lock_ok().push(format!("pitch {p}"));
        }
    }

    #[test]
    fn per_utterance_pitch_is_restored() {
        let log = Arc::new(Mutex::new(vec![]));
        let m = SpeechManager::new(Box::new(PitchLog(log.clone(), None)));
        m.set_pitch(50);
        m.speak("plain", Priority::Normal);
        m.speak_pitched("cap a", Priority::Normal, 0, false, Some(75));
        m.speak("after", Priority::Normal);
        assert!(m.wait_idle(Duration::from_secs(2)));
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(*log.lock_ok(), vec!["pitch 50", "plain", "pitch 75", "cap a", "pitch 50", "after"]);
    }

    #[test]
    fn sequencing_and_cancel() {
        let log = Arc::new(Mutex::new(vec![]));
        let m = SpeechManager::new(Box::new(Slow { log: log.clone(), until: None }));
        m.speak("one", Priority::Normal);
        m.speak("two", Priority::Normal);
        assert!(m.wait_idle(Duration::from_secs(2)));
        assert_eq!(*log.lock_ok(), vec!["one", "two"]);
        log.lock_ok().clear();
        m.speak("long", Priority::Normal);
        m.speak("queued", Priority::Normal);
        thread::sleep(Duration::from_millis(10));
        m.speak_interrupt("focus");
        assert!(m.wait_idle(Duration::from_secs(2)));
        let l = log.lock_ok().clone();
        assert_eq!(l.first().map(String::as_str), Some("long"));
        assert!(l.contains(&"<cancel>".to_string()));
        assert_eq!(l.last().map(String::as_str), Some("focus"));
        assert!(!l.contains(&"queued".to_string()), "interrupt must flush the queue: {l:?}");
    }

    /// A synth whose audio stalls while paused, like the real players.
    struct Pausable {
        paused: Arc<AtomicBool>,
        until: Option<Instant>,
    }
    impl Synth for Pausable {
        fn name(&self) -> &str {
            "pausable"
        }
        fn speak(&mut self, _t: &str) {
            self.until = Some(Instant::now() + Duration::from_millis(20));
        }
        fn cancel(&mut self) {
            self.until = None;
        }
        fn is_speaking(&self) -> bool {
            self.until.is_some_and(|u| self.paused.load(Ordering::SeqCst) || Instant::now() < u)
        }
        fn pause(&mut self, p: bool) {
            self.paused.store(p, Ordering::SeqCst);
        }
    }

    #[test]
    fn cancel_while_paused_resumes_engine() {
        let paused = Arc::new(AtomicBool::new(false));
        let m = SpeechManager::new(Box::new(Pausable { paused: paused.clone(), until: None }));
        m.speak("one", Priority::Normal);
        m.pause(true);
        thread::sleep(Duration::from_millis(30));
        m.speak_interrupt("two");
        assert!(m.wait_idle(Duration::from_secs(1)), "speech stayed stuck after cancel during pause");
        assert!(!paused.load(Ordering::SeqCst));
    }

    /// An engine that claims to speak forever.
    struct Hung;
    impl Synth for Hung {
        fn name(&self) -> &str {
            "hung"
        }
        fn speak(&mut self, _t: &str) {}
        fn cancel(&mut self) {}
        fn is_speaking(&self) -> bool {
            true
        }
    }

    #[test]
    fn watchdog_frees_a_hung_engine() {
        let m = SpeechManager::new(Box::new(Hung));
        m.speak("x", Priority::Normal);
        assert!(m.wait_idle(Duration::from_secs(6)), "a hung engine must not block the queue forever");
    }

    /// Records speech with the language it was spoken in.
    struct LangLog {
        log: Arc<Mutex<Vec<String>>>,
        lang: String,
    }
    impl Synth for LangLog {
        fn name(&self) -> &str {
            "langlog"
        }
        fn speak(&mut self, t: &str) {
            self.log.lock_ok().push(format!("{}:{}", if self.lang.is_empty() { "own" } else { &self.lang }, t.trim()));
        }
        fn cancel(&mut self) {}
        fn is_speaking(&self) -> bool {
            false
        }
        fn set_language(&mut self, l: &str) -> bool {
            self.lang = l.to_string();
            true
        }
    }

    #[test]
    fn automatic_language_switching() {
        let log = Arc::new(Mutex::new(vec![]));
        let m = SpeechManager::new(Box::new(LangLog { log: log.clone(), lang: String::new() }));
        m.set_auto_language(Some("en".into()));
        m.speak("Message from Ali: آپ کیسے ہیں؟ Reply button", Priority::Normal);
        m.speak("Bonjour, je suis dans la maison avec les enfants", Priority::Normal);
        m.speak("Back in English", Priority::Normal);
        assert!(m.wait_idle(Duration::from_secs(2)));
        thread::sleep(Duration::from_millis(30));
        assert_eq!(
            *log.lock_ok(),
            vec!["own:Message from Ali:", "ur:آپ کیسے ہیں؟", "own:Reply button", "fr:Bonjour, je suis dans la maison avec les enfants", "own:Back in English"]
        );
        // Interruptions keep the runs in order.
        log.lock_ok().clear();
        m.speak_interrupt("Hello میں ٹھیک ہوں");
        assert!(m.wait_idle(Duration::from_secs(2)));
        thread::sleep(Duration::from_millis(30));
        assert_eq!(*log.lock_ok(), vec!["own:Hello", "ur:میں ٹھیک ہوں"]);
    }

    #[test]
    fn now_utterance_with_two_runs_speaks_both_in_order() {
        let synth = CaptureSynth::default();
        let log = synth.log.clone();
        let m = SpeechManager::new(Box::new(synth));
        m.set_auto_language(Some("en".into()));
        for _ in 0..20 {
            log.lock_ok().clear();
            m.speak("Hello میں ٹھیک ہوں", Priority::Now);
            assert!(m.wait_idle(Duration::from_secs(2)));
            thread::sleep(Duration::from_millis(20));
            let l: Vec<String> = log.lock_ok().iter().map(|t| t.trim().to_string()).collect();
            assert_eq!(l, vec!["Hello", "میں ٹھیک ہوں"]);
        }
    }

    #[test]
    fn idle_is_false_while_a_message_is_pending() {
        let m = SpeechManager::new(Box::new(CaptureSynth::default()));
        for _ in 0..50 {
            m.speak("x", Priority::Normal);
            assert!(!m.is_idle() || m.pending.load(Ordering::SeqCst) == 0);
            assert!(m.wait_idle(Duration::from_secs(1)));
        }
    }

    #[test]
    fn modes_and_history() {
        let synth = CaptureSynth::default();
        let log = synth.log.clone();
        let m = SpeechManager::new(Box::new(synth));
        m.speak("a", Priority::Normal);
        assert!(m.wait_idle(Duration::from_secs(1)));
        m.set_mode(SpeechMode::OnDemand);
        m.speak("suppressed", Priority::Normal);
        m.speak_on_demand("time");
        m.set_mode(SpeechMode::Off);
        m.speak_on_demand("nothing");
        assert!(m.wait_idle(Duration::from_secs(1)));
        thread::sleep(Duration::from_millis(30));
        assert_eq!(*log.lock_ok(), vec!["a", "time"]);
        assert_eq!(m.history_step(true).as_deref(), Some("time"));
        assert_eq!(m.history_step(true).as_deref(), Some("a"));
        assert_eq!(m.history_step(true).as_deref(), Some("a"));
        assert_eq!(m.history_step(false).as_deref(), Some("time"));
    }
}
