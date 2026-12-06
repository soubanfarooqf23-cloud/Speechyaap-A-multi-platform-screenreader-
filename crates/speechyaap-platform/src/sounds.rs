//! Earcons: short synthesized sounds, generated in code (no sound files, no
//! licensing questions), cached as WAV and played natively on each OS.

use speechyaap_core::platform::Earcon;
use std::collections::HashMap;
use std::f64::consts::PI;
use std::sync::OnceLock;

const RATE: u32 = 22_050;

/// A note: start Hz, end Hz (glide), duration ms, gap after ms.
struct Note(f64, f64, u32, u32);

fn design(e: Earcon) -> (Vec<Note>, f64, bool) {
    use Earcon::*;
    // (notes, volume, bell-like decay)
    match e {
        Start => (vec![Note(523.3, 523.3, 70, 10), Note(659.3, 659.3, 70, 10), Note(784.0, 784.0, 130, 0)], 0.32, true),
        Exit => (vec![Note(784.0, 784.0, 70, 10), Note(659.3, 659.3, 70, 10), Note(523.3, 523.3, 150, 0)], 0.32, true),
        BrowseMode => (vec![Note(330.0, 330.0, 60, 0)], 0.35, true),
        FocusMode => (vec![Note(660.0, 660.0, 60, 0)], 0.30, true),
        Working => (vec![Note(880.0, 880.0, 35, 45), Note(880.0, 880.0, 35, 0)], 0.25, true),
        Done => (vec![Note(660.0, 660.0, 60, 15), Note(990.0, 990.0, 110, 0)], 0.28, true),
        Error => (vec![Note(260.0, 180.0, 180, 0)], 0.30, false),
        ToggleOn => (vec![Note(600.0, 900.0, 90, 0)], 0.28, false),
        ToggleOff => (vec![Note(900.0, 600.0, 90, 0)], 0.28, false),
        Notification => (vec![Note(1175.0, 1175.0, 220, 0)], 0.22, true),
        Tick => (vec![Note(1500.0, 1500.0, 18, 0)], 0.18, true),
        // A soft, quick "typewriter" double click: unmistakable, never in the way.
        TextField => (vec![Note(1250.0, 1250.0, 22, 18), Note(1650.0, 1650.0, 26, 0)], 0.22, true),
        MenuOpen => (vec![Note(440.0, 660.0, 70, 0)], 0.26, false),
        MenuClose => (vec![Note(660.0, 440.0, 70, 0)], 0.26, false),
    }
}

fn render(e: Earcon) -> Vec<i16> {
    let (notes, vol, bell) = design(e);
    let mut out = vec![];
    for Note(f0, f1, ms, gap) in notes {
        let n = (RATE * ms / 1000) as usize;
        let attack = (RATE as usize * 4 / 1000).max(1);
        let mut phase = 0.0f64;
        for i in 0..n {
            let t = i as f64 / n as f64;
            let f = f0 + (f1 - f0) * t;
            phase += 2.0 * PI * f / RATE as f64;
            let env_attack = (i as f64 / attack as f64).min(1.0);
            let env_decay = if bell { (-4.0 * t).exp() } else { 1.0 - t.powi(3) };
            // Fundamental plus a soft octave for warmth.
            let s = phase.sin() * 0.8 + (2.0 * phase).sin() * 0.2;
            out.push((s * env_attack * env_decay * vol * i16::MAX as f64) as i16);
        }
        out.extend(std::iter::repeat_n(0i16, (RATE * gap / 1000) as usize));
    }
    out
}

pub fn wav_bytes(samples: &[i16]) -> Vec<u8> {
    wav_bytes_at(samples, RATE)
}

pub fn wav_bytes_at(samples: &[i16], rate: u32) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut w = Vec::with_capacity(44 + data_len as usize);
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + data_len).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes()); // PCM
    w.extend_from_slice(&1u16.to_le_bytes()); // mono
    w.extend_from_slice(&rate.to_le_bytes());
    w.extend_from_slice(&(rate * 2).to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        w.extend_from_slice(&s.to_le_bytes());
    }
    w
}

/// WAV data for an earcon, generated once and kept for the process lifetime
/// (Windows plays straight from this memory).
pub fn wav(e: Earcon) -> &'static [u8] {
    static CACHE: OnceLock<HashMap<Earcon, Vec<u8>>> = OnceLock::new();
    CACHE.get_or_init(|| Earcon::ALL.iter().map(|e| (*e, wav_bytes(&render(*e)))).collect())[&e].as_slice()
}

/// Path of a cached WAV file (macOS/Linux players read files).
#[cfg(not(windows))]
fn file(e: Earcon) -> Option<std::path::PathBuf> {
    let dir = std::env::temp_dir().join(format!("speechyaap-sounds-{}", crate::SOUND_VERSION));
    let p = dir.join(format!("{e:?}.wav"));
    if !p.exists() {
        std::fs::create_dir_all(&dir).ok()?;
        std::fs::write(&p, wav(e)).ok()?;
    }
    Some(p)
}

/// Earcons go through Speechyaap's own audio stream (instant, mixes with
/// speech); external players are only a fallback when no device opens.
fn mixer() -> Option<&'static speechyaap_speech::audio::Player> {
    static P: OnceLock<Option<speechyaap_speech::audio::Player>> = OnceLock::new();
    P.get_or_init(|| match speechyaap_speech::audio::Player::new() {
        Ok(p) => {
            p.set_source_rate(RATE);
            Some(p)
        }
        Err(e) => {
            log::debug!("earcon mixer unavailable: {e}");
            None
        }
    })
    .as_ref()
}

pub fn play(e: Earcon) {
    static SAMPLES: OnceLock<HashMap<Earcon, Vec<f32>>> = OnceLock::new();
    if let Some(m) = mixer() {
        let s = SAMPLES.get_or_init(|| Earcon::ALL.iter().map(|e| (*e, render(*e).iter().map(|v| *v as f32 / i16::MAX as f32).collect())).collect());
        m.clear();
        m.push(&s[&e], 1.0);
        return;
    }
    #[cfg(target_os = "macos")]
    if let Some(p) = file(e) {
        let _ = std::process::Command::new("afplay").arg(p).spawn();
    }
    #[cfg(windows)]
    unsafe {
        use windows::core::PCWSTR;
        use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
        let data = wav(e);
        let _ = PlaySoundW(PCWSTR(data.as_ptr() as *const u16), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    if let Some(p) = file(e) {
        let spawned = std::process::Command::new("paplay").arg(&p).stderr(std::process::Stdio::null()).spawn();
        if spawned.is_err() {
            let _ = std::process::Command::new("aplay").args(["-q"]).arg(&p).spawn();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_earcon_renders_short_valid_wav() {
        for e in Earcon::ALL {
            let w = wav(*e);
            assert_eq!(&w[..4], b"RIFF");
            assert_eq!(&w[8..12], b"WAVE");
            let ms = (w.len() - 44) as u32 / 2 * 1000 / RATE;
            assert!((10..400).contains(&ms), "{e:?} is {ms} ms");
            let peak = w[44..].chunks(2).map(|c| i16::from_le_bytes([c[0], c[1]]).unsigned_abs()).max().unwrap();
            assert!(peak > 2000 && peak < 16000, "{e:?} peak {peak}: audible but not loud");
        }
        assert_ne!(wav(Earcon::Start), wav(Earcon::Exit));
    }
}
