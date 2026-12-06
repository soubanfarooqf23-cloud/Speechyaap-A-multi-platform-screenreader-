//! Neural voice: time from `speak` to the first audio sample, for a fresh
//! phrase and for a phrase already in the cache. Plays at volume 0.
use speechyaap_core::speech::Synth;
use speechyaap_speech::neural::{NeuralSynth, FIRST_AUDIO_US};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

fn first_audio(s: &mut NeuralSynth, text: &str) -> Duration {
    FIRST_AUDIO_US.store(0, Ordering::SeqCst);
    s.speak(text);
    let t0 = Instant::now();
    while FIRST_AUDIO_US.load(Ordering::SeqCst) == 0 && t0.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_micros(200));
    }
    let d = Duration::from_micros(FIRST_AUDIO_US.load(Ordering::SeqCst));
    while s.is_speaking() {
        std::thread::sleep(Duration::from_millis(5));
    }
    d
}

fn main() {
    let mut s = NeuralSynth::new("").expect("neural voice");
    s.set_volume(0);
    s.set_rate(60);
    std::thread::sleep(Duration::from_secs(4)); // let the warm-up cache fill
    println!("fresh  'Remember me, check box, not checked': {:?}", first_audio(&mut s, "Remember me, check box, not checked"));
    println!("fresh  'Quarterly report draft': {:?}", first_audio(&mut s, "Quarterly report draft"));
    println!("cached 'Quarterly report draft': {:?}", first_audio(&mut s, "Quarterly report draft"));
    println!("cached typed letter 'k': {:?}", first_audio(&mut s, "k"));
    let long = "This is a long paragraph that a user might read with say all, it goes on for a while so that we can see how fast the first words arrive.";
    println!("fresh  long paragraph: {:?}", first_audio(&mut s, long));
}
