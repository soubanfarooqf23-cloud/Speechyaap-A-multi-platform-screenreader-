//! Speech: synthesizer abstraction, queueing, and text generation.

pub mod gen;
pub mod lang;
pub mod manager;
pub mod symbols;

pub use manager::{Priority, SpeechManager, SpeechMode};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceInfo {
    pub id: String,
    pub name: String,
    pub language: String,
}

/// A speech synthesizer driver (NVDA's `SynthDriver`).
///
/// All parameters use NVDA's 0..=100 scale so settings carry across engines.
/// `speak` must not block; the manager polls `is_speaking` to sequence
/// utterances, which is what makes say-all and cancellation precise.
pub trait Synth: Send {
    fn name(&self) -> &str;
    fn speak(&mut self, text: &str);
    fn cancel(&mut self);
    fn is_speaking(&self) -> bool;
    fn voices(&self) -> Vec<VoiceInfo> {
        vec![]
    }
    fn set_voice(&mut self, _id: &str) -> bool {
        false
    }
    fn voice(&self) -> String {
        String::new()
    }
    fn set_rate(&mut self, _rate: u8) {}
    fn set_pitch(&mut self, _pitch: u8) {}
    fn set_volume(&mut self, _volume: u8) {}
    /// Engine-specific voice shaping, 0..100: "inflection", "head_size",
    /// "roughness", "breathiness" (Eloquence). Unknown names are ignored.
    fn set_param(&mut self, _name: &str, _value: u8) {}
    fn has_param(&self, _name: &str) -> bool {
        false
    }
    fn pause(&mut self, _paused: bool) {}
    /// Speak following utterances in this language (ISO 639-1, "" = the
    /// user's own). Returns false when no voice for it exists; the current
    /// voice is then kept.
    fn set_language(&mut self, _lang: &str) -> bool {
        false
    }
}

/// Discards speech; also records it, which the tests and `--synth capture`
/// rely on to verify behaviour end-to-end.
#[derive(Default)]
pub struct CaptureSynth {
    pub log: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    pub echo: bool,
}

impl Synth for CaptureSynth {
    fn name(&self) -> &str {
        "capture"
    }
    fn speak(&mut self, text: &str) {
        if self.echo {
            println!("SPEAK: {text}");
        }
        self.log.lock().unwrap().push(text.to_string());
    }
    fn cancel(&mut self) {
        if self.echo {
            println!("CANCEL");
        }
    }
    fn is_speaking(&self) -> bool {
        false
    }
}
