//! Speech soak test: the real neural voice under a screen-reader workload
//! (interruptions, cancels, pauses, long and short text) for several minutes.
//! Every utterance that is allowed to start must produce audio. Plays at
//! volume 0. Usage: soak [seconds]
use speechyaap_core::speech::{Priority, SpeechManager, Synth};
use speechyaap_speech::neural::{NeuralSynth, FIRST_AUDIO_US};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

fn main() {
    let secs: u64 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(180);
    let mut synth = NeuralSynth::new("").expect("neural voice");
    synth.set_volume(0);
    let m = SpeechManager::new(Box::new(synth));
    m.set_rate(60);
    std::thread::sleep(Duration::from_secs(3));
    let texts = [
        "button",
        "Remember me, check box, not checked",
        "heading level 2, Sign in",
        "a",
        "This is a longer paragraph that a user reads with say all, and it goes on for a while so that it is interrupted part way through.",
        "list with 13 items, Chats, 3 of 13",
        "out of list, out of tool bar, main landmark",
    ];
    let (mut ok, mut silent, mut n) = (0u32, 0u32, 0u64);
    let mut seed: u64 = 0x9E3779B97F4A7C15;
    let mut rnd = |k: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % k
    };
    let t0 = Instant::now();
    let mut worst = Duration::ZERO;
    while t0.elapsed() < Duration::from_secs(secs) {
        n += 1;
        match rnd(10) {
            0 => m.cancel(),
            1 => {
                m.pause(true);
                std::thread::sleep(Duration::from_millis(rnd(300)));
            }
            _ => {}
        }
        let text = texts[rnd(texts.len() as u64) as usize];
        FIRST_AUDIO_US.store(0, Ordering::SeqCst);
        let start = Instant::now();
        let interrupt = rnd(2) == 0;
        if interrupt {
            m.speak_interrupt(text);
        } else {
            m.speak(text, Priority::Normal);
        }
        // Like a user, sometimes press the next key before speech starts.
        let quick = rnd(4) == 0;
        if quick {
            std::thread::sleep(Duration::from_millis(rnd(60)));
        } else if interrupt {
            // An interruption must start speaking promptly.
            while FIRST_AUDIO_US.load(Ordering::SeqCst) == 0 && start.elapsed() < Duration::from_secs(3) {
                std::thread::sleep(Duration::from_millis(2));
            }
            if FIRST_AUDIO_US.load(Ordering::SeqCst) != 0 {
                ok += 1;
                worst = worst.max(Duration::from_micros(FIRST_AUDIO_US.load(Ordering::SeqCst)));
            } else {
                silent += 1;
                eprintln!("SILENT after {:?}: interrupting utterance {n} ({text:?})", t0.elapsed());
            }
        } else {
            // Queued speech must eventually be spoken.
            if m.wait_idle(Duration::from_secs(25)) {
                ok += 1;
            } else {
                silent += 1;
                eprintln!("STUCK after {:?}: queued utterance {n} ({text:?})", t0.elapsed());
            }
        }
        std::thread::sleep(Duration::from_millis(rnd(400)));
    }
    // Final check: speech must still work at the end.
    FIRST_AUDIO_US.store(0, Ordering::SeqCst);
    m.speak_interrupt("final check");
    let s = Instant::now();
    while FIRST_AUDIO_US.load(Ordering::SeqCst) == 0 && s.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(2));
    }
    let final_ok = FIRST_AUDIO_US.load(Ordering::SeqCst) != 0;
    println!("{n} operations in {:?}: {ok} spoke, {silent} silent, slowest start {worst:?}, final check {}", t0.elapsed(), if final_ok { "spoke" } else { "SILENT" });
    std::process::exit(if silent == 0 && final_ok { 0 } else { 1 });
}
