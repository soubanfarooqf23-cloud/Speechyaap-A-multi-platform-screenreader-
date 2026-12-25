//! Drives the real host binary in simulator mode through the client used in
//! production, covering spawn, speak, speaking-state tracking, cancel, voices.

use speechyaap_core::speech::{Priority, SpeechManager, Synth};
use speechyaap_speech::eci::EciSynth;
use std::path::Path;
use std::time::{Duration, Instant};

fn host() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_speechyaap-eci-host"))
}

#[test]
fn speak_wait_cancel() {
    let mut s = EciSynth::spawn_with(host(), "fake").expect("host starts");
    assert_eq!(s.name(), "eloquence");
    assert!(s.set_voice("Shelley"));
    assert_eq!(s.voice(), "Shelley");
    s.speak(&"word ".repeat(60)); // ~600ms in the simulator
    std::thread::sleep(Duration::from_millis(50));
    assert!(s.is_speaking());
    s.cancel();
    std::thread::sleep(Duration::from_millis(50));
    assert!(!s.is_speaking());
    s.speak("short");
    let t0 = Instant::now();
    while s.is_speaking() && t0.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!s.is_speaking(), "end-of-speech must be reported");
}

#[test]
fn through_speech_manager() {
    let s = EciSynth::spawn_with(host(), "fake").unwrap();
    let m = SpeechManager::new(Box::new(s));
    for i in 0..5 {
        m.speak(format!("line {i}"), Priority::Normal);
    }
    assert!(m.wait_idle(Duration::from_secs(5)));
}

#[test]
fn missing_library_reports_error() {
    let err = EciSynth::spawn_with(host(), "/nonexistent/eci.dll").err().unwrap();
    assert!(err.contains("load"), "{err}");
}

/// Speechyaap plays the engine's audio: wait until it stops arriving.
fn collect(p: &speechyaap_speech::audio::Player, ms: u64) -> Vec<f32> {
    let mut all = vec![];
    let t0 = Instant::now();
    let mut quiet = 0;
    while t0.elapsed() < Duration::from_millis(ms) && quiet < 10 {
        std::thread::sleep(Duration::from_millis(20));
        let got = p.take();
        if got.is_empty() && !all.is_empty() { quiet += 1 } else { quiet = 0 }
        all.extend(got);
    }
    all
}

#[test]
fn buffered_audio_reaches_speechyaap() {
    use speechyaap_speech::audio::Player;
    use std::sync::Arc;
    let p = Arc::new(Player::detached());
    let mut s = EciSynth::spawn_with_player(host(), "fake", p.clone()).expect("host starts");
    assert!(s.buffered(), "host renders into a buffer");
    s.speak(&"word ".repeat(20)); // 205 ms in the simulator = ~2260 samples
    let normal = collect(&p, 3000);
    assert!(normal.len() > 2000 && normal.len() < 2600, "{} samples", normal.len());
    assert!(normal.iter().any(|v| v.abs() > 0.05), "audible");

    // Rate boost past the engine's top speed: time-compressed, ~1.6x shorter.
    s.set_rate(100);
    s.set_param("rate_boost", 1);
    s.speak(&"word ".repeat(20));
    let fast = collect(&p, 3000);
    let r = normal.len() as f64 / fast.len() as f64;
    assert!((1.4..1.8).contains(&r), "speed-up {r}");

    // Cancel: nothing of the old utterance plays afterwards.
    s.set_param("rate_boost", 0);
    s.speak(&"word ".repeat(300));
    std::thread::sleep(Duration::from_millis(30));
    s.cancel();
    p.take();
    std::thread::sleep(Duration::from_millis(200));
    assert!(p.take().is_empty(), "cancelled audio must not play");
    s.speak("next");
    assert!(!collect(&p, 2000).is_empty(), "speaks again after cancel");
}

#[test]
fn engine_languages_become_voices() {
    let mut s = EciSynth::spawn_with(host(), "fake").unwrap();
    let t0 = Instant::now();
    while s.languages().is_empty() && t0.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(10));
    }
    let v = s.voices();
    assert!(v.iter().any(|v| v.language == "en-GB" && v.id.starts_with("lang:")), "{v:?}");
    assert!(s.set_voice("lang:0x10001"));
    assert!(!s.set_voice("lang:0x90000"), "not installed");
}
