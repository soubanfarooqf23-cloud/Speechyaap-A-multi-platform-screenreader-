//! Same Urdu sentence through the Hindi voice and through the Urdu voice.
fn main() {
    let t = "السلام علیکم، میں لومن ہوں اور اردو بولتا ہوں۔";
    for v in ["hi_IN", "ur_PK"] {
        match speechyaap_speech::neural::render_with(t, v) {
            Ok((s, r)) => println!("{v}: {:.2} s of audio", s.len() as f32 / r as f32),
            Err(e) => println!("{v}: {e}"),
        }
    }
}
