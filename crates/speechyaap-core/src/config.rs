//! User configuration (NVDA's `config` + `configSpec`), stored as TOML.

use crate::speech::symbols::SymbolLevel;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SpeechConfig {
    /// Synth driver: "auto" (bundled natural voice first), "neural", "eloquence",
    /// "native" (avspeech / sapi5 / speechd), "espeak", "capture".
    pub synth: String,
    /// Voice id; empty = the driver's Eloquence voice if present.
    pub voice: String,
    pub rate: u8,
    pub pitch: u8,
    pub volume: u8,
    /// Eloquence voice shaping, 0..100 (other engines ignore these).
    pub inflection: u8,
    pub head_size: u8,
    pub roughness: u8,
    pub breathiness: u8,
    /// Faster top speed (Eloquence: past the engine's maximum, NVDA's
    /// IBMTTS "rate boost").
    pub rate_boost: bool,
    pub symbol_level: SymbolLevel,
    pub cap_pitch_change: bool,
    pub say_cap_before_capitals: bool,
    pub report_position: bool,
    pub report_description: bool,
    pub report_shortcut: bool,
    /// Path to an Eloquence ECI library (eci.dll / libibmeci.so) on Windows/Linux.
    pub eci_library: String,
    /// Switch voice automatically when text is in another language.
    pub auto_language: bool,
    /// The user's own language (ISO 639-1), spoken with the main voice.
    pub language: String,
    /// Download a natural voice the first time a language is met.
    pub download_voices: bool,
}

impl SpeechConfig {
    /// The engine-specific voice parameters, as `Synth::set_param` takes them.
    pub fn voice_params(&self) -> [(&'static str, u8); 5] {
        [
            ("inflection", self.inflection),
            ("head_size", self.head_size),
            ("roughness", self.roughness),
            ("breathiness", self.breathiness),
            ("rate_boost", self.rate_boost as u8),
        ]
    }
}

impl Default for SpeechConfig {
    fn default() -> Self {
        SpeechConfig {
            synth: "auto".into(),
            voice: String::new(),
            rate: 50,
            pitch: 50,
            volume: 100,
            // Reed's own preset values.
            inflection: 30,
            head_size: 50,
            roughness: 0,
            breathiness: 0,
            rate_boost: false,
            symbol_level: SymbolLevel::Some,
            cap_pitch_change: true,
            say_cap_before_capitals: true,
            report_position: true,
            report_description: true,
            report_shortcut: true,
            eci_library: String::new(),
            auto_language: true,
            language: "en".into(),
            download_voices: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct KeyboardConfig {
    pub use_capslock: bool,
    pub use_insert: bool,
    /// macOS only: Control+Option also acts as the Speechyaap key.
    pub use_ctrl_option: bool,
    pub speak_typed_chars: bool,
    pub speak_typed_words: bool,
    pub speak_command_keys: bool,
    pub interrupt_on_keypress: bool,
    /// Extra/overridden bindings: gesture -> command id ("none" to unbind).
    pub bindings: HashMap<String, String>,
}

impl Default for KeyboardConfig {
    fn default() -> Self {
        KeyboardConfig {
            use_capslock: true,
            use_insert: true,
            use_ctrl_option: true,
            speak_typed_chars: true,
            speak_typed_words: false,
            speak_command_keys: false,
            interrupt_on_keypress: true,
            bindings: HashMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BrailleConfig {
    /// "none", "viewer", "brlapi".
    pub display: String,
    pub cells: usize,
    pub tether_to_focus: bool,
    /// "computer", "ueb-g1" or "ueb-g2".
    pub table: String,
    /// Show speech output on the display instead of following the cursors.
    pub show_speech: bool,
}

impl Default for BrailleConfig {
    fn default() -> Self {
        BrailleConfig { display: "none".into(), cells: 40, tether_to_focus: true, table: "computer".into(), show_speech: false }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AgentConfig {
    pub enabled: bool,
    /// "openai", "gemini", "anthropic", "ollama" (local), or "none".
    pub provider: String,
    pub model: String,
    /// Name of the environment variable holding the API key (keys are never
    /// written to the config file).
    pub api_key_env: String,
    /// Base URL override (for Ollama / OpenAI-compatible local servers).
    pub base_url: String,
    /// Ask before every click/keypress the agent wants to perform.
    pub confirm_actions: bool,
    pub max_steps: u32,
    /// Subtitle polling interval in milliseconds.
    pub subtitle_interval_ms: u64,
}

impl Default for AgentConfig {
    fn default() -> Self {
        AgentConfig {
            enabled: true,
            provider: "auto".into(),
            model: String::new(),
            api_key_env: String::new(),
            base_url: String::new(),
            confirm_actions: true,
            max_steps: 12,
            subtitle_interval_ms: 700,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct GeneralConfig {
    pub language: String,
    pub follow_mouse: bool,
    pub announce_startup: bool,
    pub browse_mode_auto: bool,
    /// Arrow keys move through every application (JAWS/NVDA-style reading
    /// over the whole window) wherever the focused control has no use for
    /// them; text fields take the keyboard when reached and give it back
    /// when Up or Down cannot move further.
    pub auto_explore: bool,
    /// Play a sound when Speechyaap switches between reading and typing.
    pub mode_sounds: bool,
    /// Speak progress bars of the foreground application as they advance.
    pub announce_progress_bars: bool,
    pub simple_review: bool,
    pub speech_viewer: bool,
    /// macOS: remap CapsLock to F18 at the HID layer while Speechyaap runs, so it
    /// can be held as a modifier (restored on exit).
    pub remap_capslock: bool,
    /// Play earcons (start, exit, browse/focus mode, OCR and AI progress).
    pub sounds: bool,
    /// A short sound when focus lands in a text field.
    pub text_field_sound: bool,
    /// Read a newly loaded web page from the top automatically (NVDA default).
    pub auto_say_all: bool,
    /// macOS: turn on system "Keyboard navigation" so Tab reaches every
    /// control (buttons, check boxes, pop-ups), as it does on Windows.
    pub mac_keyboard_navigation: bool,
    /// Read new output in terminals (nano, shells) and chat windows
    /// (NVDA's "report dynamic content changes").
    pub report_dynamic_content: bool,
    /// Magnification used when the magnifier is turned on.
    pub magnifier_level: f64,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        GeneralConfig {
            language: "en".into(),
            follow_mouse: false,
            announce_startup: true,
            browse_mode_auto: true,
            auto_explore: true,
            mode_sounds: false,
            announce_progress_bars: true,
            simple_review: true,
            speech_viewer: false,
            remap_capslock: true,
            sounds: true,
            text_field_sound: true,
            auto_say_all: true,
            mac_keyboard_navigation: true,
            report_dynamic_content: true,
            magnifier_level: 2.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AudioConfig {
    /// Sound split: "off", "left" (Speechyaap left, apps right), "right".
    pub sound_split: String,
    /// Audio ducking: "off", "speaking" (lower other apps while Speechyaap
    /// speaks), "always".
    pub ducking: String,
    /// Volume of other apps while ducked, 0.0 to 1.0.
    pub duck_volume: f32,
}

impl Default for AudioConfig {
    fn default() -> Self {
        AudioConfig { sound_split: "off".into(), ducking: "off".into(), duck_volume: 0.3 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct AppProfile {
    pub rate: Option<u8>,
    pub voice: Option<String>,
    pub browse_mode_auto: Option<bool>,
    pub speak_typed_chars: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct Config {
    pub general: GeneralConfig,
    pub speech: SpeechConfig,
    pub keyboard: KeyboardConfig,
    pub braille: BrailleConfig,
    pub audio: AudioConfig,
    pub agent: AgentConfig,
    /// Per-application profiles keyed by app name or bundle id.
    pub profiles: HashMap<String, AppProfile>,
    /// Literal speech dictionary: pattern -> replacement.
    pub dictionary: HashMap<String, String>,
}

impl Config {
    pub fn default_path() -> PathBuf {
        let base = if cfg!(target_os = "windows") {
            std::env::var_os("APPDATA").map(PathBuf::from)
        } else if cfg!(target_os = "macos") {
            std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"))
        } else {
            std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        };
        Self::profile_path(&base.unwrap_or_else(|| PathBuf::from(".")))
    }

    fn profile_path(base: &Path) -> PathBuf {
        let current = base.join("speechyaap").join("speechyaap.toml");
        let legacy = base.join("lumen");
        if !current.is_file() && legacy.is_dir() {
            // Existing voices and add-ons also live beside the old config.
            return legacy.join("lumen.toml");
        }
        current
    }

    /// Load, falling back to defaults on any error (a broken config must
    /// never leave a blind user without speech).
    pub fn load(path: &Path) -> (Config, Option<String>) {
        match std::fs::read_to_string(path) {
            Ok(s) => match toml::from_str::<Config>(&s) {
                Ok(c) => (c.sanitized(), None),
                Err(e) => {
                    // Keep the broken file: the next save would overwrite it.
                    let kept = std::fs::write(sibling(path, "bad"), &s).is_ok();
                    let note = if kept { " Old file kept as config.toml.bad." } else { "" };
                    (Config::default(), Some(format!("configuration error, using defaults.{note} {e}")))
                }
            },
            Err(_) => (Config::default(), None),
        }
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let s = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        let tmp = path.with_extension("toml.tmp");
        {
            use std::io::Write;
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(s.as_bytes())?;
            f.sync_all()?;
        }
        // Keep the last good config as a backup.
        if let Ok(old) = std::fs::read_to_string(path) {
            if toml::from_str::<Config>(&old).is_ok() {
                let _ = std::fs::write(sibling(path, "bak"), old);
            }
        }
        std::fs::rename(tmp, path)
    }

    fn sanitized(mut self) -> Config {
        self.speech.rate = self.speech.rate.min(100);
        self.speech.pitch = self.speech.pitch.min(100);
        self.speech.volume = self.speech.volume.min(100);
        for v in [&mut self.speech.inflection, &mut self.speech.head_size, &mut self.speech.roughness, &mut self.speech.breathiness] {
            *v = (*v).min(100);
        }
        self.braille.cells = self.braille.cells.clamp(1, 160);
        self.agent.max_steps = self.agent.max_steps.clamp(1, 50);
        self
    }

    pub fn profile_for(&self, app: &str) -> Option<&AppProfile> {
        self.profiles.get(app).or_else(|| self.profiles.iter().find(|(k, _)| app.eq_ignore_ascii_case(k)).map(|(_, v)| v))
    }

    /// Speech dictionary. Entries made of letters and digits match whole
    /// words, ignoring case ("nvda" also changes "NVDA" but not "nvdaremote");
    /// any other entry ("C#", "->") is replaced wherever it appears.
    pub fn apply_dictionary(&self, text: &str) -> String {
        if self.dictionary.is_empty() {
            return text.to_string();
        }
        let mut out = text.to_string();
        for (k, v) in &self.dictionary {
            if k.is_empty() {
                continue;
            }
            if k.chars().all(|c| c.is_alphanumeric() || c == '\'' || c == ' ') {
                out = replace_words(&out, k, v);
            } else {
                out = out.replace(k.as_str(), v);
            }
        }
        out
    }
}

/// `speechyaap.toml` -> `speechyaap.toml.<ext>`.
fn sibling(path: &Path, ext: &str) -> PathBuf {
    let mut n = path.as_os_str().to_owned();
    n.push(".");
    n.push(ext);
    PathBuf::from(n)
}

/// Replace whole-word, case-insensitive occurrences of `word` in `text`.
fn replace_words(text: &str, word: &str, with: &str) -> String {
    let lower: Vec<char> = text.chars().flat_map(char::to_lowercase).collect();
    let chars: Vec<char> = text.chars().collect();
    let w: Vec<char> = word.chars().flat_map(char::to_lowercase).collect();
    // Lowercasing can change the length (rare: "İ"); fall back to literal then.
    if lower.len() != chars.len() || w.is_empty() {
        return text.replace(word, with);
    }
    let is_word = |c: Option<&char>| c.is_some_and(|c| c.is_alphanumeric());
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        if lower[i..].starts_with(&w) && !is_word(i.checked_sub(1).and_then(|j| chars.get(j))) && !is_word(chars.get(i + w.len())) {
            out.push_str(with);
            i += w.len();
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("speechyaap-cfg-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn corrupt_load_keeps_bad_copy() {
        let d = tmpdir("bad");
        let p = d.join("speechyaap.toml");
        std::fs::write(&p, "speech = [oops").unwrap();
        let (_, err) = Config::load(&p);
        assert!(err.unwrap().contains("config.toml.bad"));
        assert_eq!(std::fs::read(d.join("speechyaap.toml.bad")).unwrap(), b"speech = [oops");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn save_keeps_backup_of_good_config() {
        let d = tmpdir("bak");
        let p = d.join("speechyaap.toml");
        Config::default().save(&p).unwrap();
        let first = std::fs::read(&p).unwrap();
        let mut c = Config::default();
        c.speech.rate = 7;
        c.save(&p).unwrap();
        assert_eq!(std::fs::read(d.join("speechyaap.toml.bak")).unwrap(), first);
        assert_ne!(std::fs::read(&p).unwrap(), first);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn upgrades_keep_existing_profile_data() {
        let base = std::env::temp_dir().join(format!("speechyaap-profile-{}", std::process::id()));
        let current = base.join("speechyaap/speechyaap.toml");
        let legacy = base.join("lumen/lumen.toml");
        assert_eq!(Config::profile_path(&base), current);
        std::fs::create_dir_all(legacy.parent().unwrap().join("voices")).unwrap();
        assert_eq!(Config::profile_path(&base), legacy);
        std::fs::create_dir_all(current.parent().unwrap()).unwrap();
        std::fs::write(&current, "").unwrap();
        assert_eq!(Config::profile_path(&base), current);
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn roundtrip_and_partial_files() {
        let dir = std::env::temp_dir().join(format!("speechyaap-cfg-{}", std::process::id()));
        let p = dir.join("speechyaap.toml");
        let mut c = Config::default();
        c.speech.rate = 70;
        c.keyboard.bindings.insert("speechyaap+shift+t".into(), "dateTime".into());
        c.save(&p).unwrap();
        let (back, err) = Config::load(&p);
        assert!(err.is_none());
        assert_eq!(back, c);
        // Partial file: unspecified keys take defaults.
        std::fs::write(&p, "[speech]\nrate = 250\n").unwrap();
        let (c2, _) = Config::load(&p);
        assert_eq!(c2.speech.rate, 100, "clamped");
        assert_eq!(c2.speech.volume, 100);
        // Broken file: defaults plus an error message, never a crash.
        std::fs::write(&p, "[speech\nrate=").unwrap();
        let (c3, err) = Config::load(&p);
        assert!(err.is_some());
        assert_eq!(c3, Config::default());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn dictionary() {
        let mut c = Config::default();
        c.dictionary.insert("NVDA".into(), "N V D A".into());
        assert_eq!(c.apply_dictionary("I used NVDA"), "I used N V D A");
        assert_eq!(c.apply_dictionary("nvda, Nvda. nvdaremote"), "N V D A, N V D A. nvdaremote");
        c.dictionary.insert("C#".into(), "C sharp".into());
        assert_eq!(c.apply_dictionary("I write C#"), "I write C sharp");
    }
}
