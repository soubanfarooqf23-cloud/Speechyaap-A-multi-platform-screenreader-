//! Synthesizer drivers and the selection logic: Eloquence first (Apple's
//! built-in Eloquence voices on macOS, a licensed ECI engine elsewhere), then
//! the bundled neural voice, then the platform voice.

pub mod audio;
pub mod eci;
pub mod eci_fix;
pub mod eci_install;
pub mod espeak;
pub mod multi;
pub mod neural;
pub mod stretch;
pub mod voices;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(windows)]
pub mod sapi;
#[cfg(unix)]
pub mod speechd;

use speechyaap_core::config::SpeechConfig;
use speechyaap_core::speech::{CaptureSynth, Synth};

/// Build the configured synthesizer, falling back down the chain so the user
/// is never left without speech.
///
/// `auto` order: Eloquence → bundled neural voice → platform native → eSpeak NG.
pub fn create(cfg: &SpeechConfig) -> Box<dyn Synth> {
    let main = create_main(cfg);
    if cfg.auto_language && !matches!(main.name(), "capture") {
        let mut m = multi::MultiSynth::new(main, cfg.download_voices);
        m.set_rate(cfg.rate);
        m.set_pitch(cfg.pitch);
        m.set_volume(cfg.volume);
        return Box::new(m);
    }
    main
}

fn create_main(cfg: &SpeechConfig) -> Box<dyn Synth> {
    let order: Vec<&str> = match cfg.synth.as_str() {
        "auto" | "" => vec!["eloquence", "neural", "native", "espeak"],
        other => vec![other, "eloquence", "neural", "native", "espeak"],
    };
    for name in order {
        if let Some(mut s) = try_create(name, cfg) {
            s.set_rate(cfg.rate);
            s.set_pitch(cfg.pitch);
            s.set_volume(cfg.volume);
            if !cfg.voice.is_empty() && !s.set_voice(&cfg.voice) {
                log::warn!("voice '{}' not available on {}", cfg.voice, s.name());
            }
            for (name, v) in cfg.voice_params() {
                s.set_param(name, v);
            }
            log::info!("speech: using {} ({})", s.name(), s.voice());
            return s;
        }
    }
    log::error!("no speech synthesizer available; speech will only be logged");
    Box::new(CaptureSynth { echo: true, ..Default::default() })
}

fn try_create(name: &str, cfg: &SpeechConfig) -> Option<Box<dyn Synth>> {
    match name {
        "capture" => Some(Box::new(CaptureSynth { echo: true, ..Default::default() })),
        "silence" => Some(Box::new(CaptureSynth::default())),
        "neural" => match neural::NeuralSynth::new(&cfg.voice) {
            Ok(s) => Some(Box::new(s)),
            Err(e) => {
                log::warn!("neural voice unavailable: {e}");
                None
            }
        },
        "eloquence" => {
            #[cfg(target_os = "macos")]
            {
                if cfg.eci_library.is_empty() {
                    let s = macos::AvSynth::new()?;
                    return s.voice().contains("eloquence").then(|| Box::new(s) as Box<dyn Synth>);
                }
            }
            let lib = eci::find_library(&cfg.eci_library)?;
            match eci::EciSynth::spawn(&lib.to_string_lossy()) {
                Ok(s) => Some(Box::new(s)),
                Err(e) => {
                    log::warn!("Eloquence unavailable: {e}");
                    None
                }
            }
        }
        "native" | "avspeech" | "sapi5" | "speechd" => native(name),
        "espeak" => espeak::Espeak::new().map(|s| Box::new(s) as Box<dyn Synth>),
        _ => None,
    }
}

#[allow(unused_variables)]
fn native(name: &str) -> Option<Box<dyn Synth>> {
    #[cfg(target_os = "macos")]
    if matches!(name, "native" | "avspeech") {
        return macos::AvSynth::new().map(|s| Box::new(s) as Box<dyn Synth>);
    }
    #[cfg(windows)]
    if matches!(name, "native" | "sapi5") {
        return sapi::Sapi::new().map(|s| Box::new(s) as Box<dyn Synth>);
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    if matches!(name, "native" | "speechd") {
        return match speechd::SpeechD::connect() {
            Ok(s) => Some(Box::new(s)),
            Err(e) => {
                log::warn!("{e}");
                None
            }
        };
    }
    None
}
