//! Speak one sentence per installed language to WAV files and report the
//! duration and loudness of each (a silent or garbled engine shows up as
//! near-zero audio). Usage: langs <out dir>
use speechyaap_speech::neural::render_with;

fn main() {
    let out = std::path::PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| ".".into()));
    std::fs::create_dir_all(&out).unwrap();
    let tests = [
        ("en", "lessac", "Hello, this is Speechyaap speaking English."),
        ("fr", "fr_", "Bonjour, je suis Speechyaap et je parle français."),
        ("es", "es_", "Hola, soy Speechyaap y hablo español."),
        ("de", "de_", "Hallo, ich bin Speechyaap und spreche Deutsch."),
        ("ar", "ar_", "مرحبا، أنا لومين وأتحدث العربية."),
        ("hi", "hi_", "नमस्ते, मैं लूमेन हूँ और हिंदी बोलता हूँ।"),
        ("ur", "ur_", "السلام علیکم، میں لومن ہوں اور اردو بولتا ہوں۔"),
    ];
    let mut bad = 0;
    for (lang, voice, text) in tests {
        match render_with(text, voice) {
            Ok((s, rate)) => {
                let secs = s.len() as f32 / rate as f32;
                let rms = (s.iter().map(|x| x * x).sum::<f32>() / s.len().max(1) as f32).sqrt();
                let ok = secs > 1.0 && rms > 0.02;
                if !ok {
                    bad += 1;
                }
                let pcm: Vec<i16> = s.iter().map(|v| (v.clamp(-1.0, 1.0) * i16::MAX as f32) as i16).collect();
                let path = out.join(format!("{lang}.wav"));
                let mut w = vec![];
                let data = pcm.len() as u32 * 2;
                w.extend_from_slice(b"RIFF");
                w.extend_from_slice(&(36 + data).to_le_bytes());
                w.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
                w.extend_from_slice(&rate.to_le_bytes());
                w.extend_from_slice(&(rate * 2).to_le_bytes());
                w.extend_from_slice(b"\x02\0\x10\0data");
                w.extend_from_slice(&data.to_le_bytes());
                for p in pcm {
                    w.extend_from_slice(&p.to_le_bytes());
                }
                std::fs::write(&path, w).unwrap();
                println!("{} {lang}: {secs:.2} s, loudness {rms:.3} -> {}", if ok { "OK  " } else { "BAD " }, path.display());
            }
            Err(e) => {
                bad += 1;
                println!("BAD  {lang}: {e}");
            }
        }
    }
    std::process::exit(if bad == 0 { 0 } else { 1 });
}
