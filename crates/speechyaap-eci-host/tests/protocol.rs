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
