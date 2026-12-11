//! Automatic language switching across engines: the user's main voice for
//! their own language, and for every other language the best voice the
//! computer has, made on first use and kept:
//!
//! 1. a natural neural voice for that language, if installed;
//! 2. the system's own voice for it (macOS voices, eSpeak NG on Linux);
//! 3. otherwise the main voice, while the neural voice downloads in the
//!    background (when automatic downloads are on).

use speechyaap_core::LockExt;
use crate::neural::NeuralSynth;
use speechyaap_core::speech::{Synth, VoiceInfo};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

pub struct MultiSynth {
    primary: Box<dyn Synth>,
    /// Engines per language; None = nothing available (yet).
    others: HashMap<String, Option<Box<dyn Synth>>>,
    /// "" = primary.
    current: String,
    rate: u8,
    pitch: u8,
    volume: u8,
    auto_download: bool,
    /// Languages being downloaded, and ones that finished (to retry).
    downloading: Arc<Mutex<HashSet<String>>>,
    finished: Arc<Mutex<HashSet<String>>>,
}

impl MultiSynth {
    pub fn new(primary: Box<dyn Synth>, auto_download: bool) -> Self {
        MultiSynth {
            primary,
            others: HashMap::new(),
            current: String::new(),
            rate: 50,
            pitch: 50,
            volume: 100,
            auto_download,
            downloading: Default::default(),
            finished: Default::default(),
        }
    }

    fn engine(&mut self) -> &mut Box<dyn Synth> {
        if !self.current.is_empty() {
            if let Some(Some(_)) = self.others.get(&self.current) {
                return self.others.get_mut(&self.current).unwrap().as_mut().unwrap();
            }
        }
        &mut self.primary
    }

    fn create(&self, lang: &str) -> Option<Box<dyn Synth>> {
        let mut s: Box<dyn Synth> = match NeuralSynth::for_language(lang) {
            Ok(n) => Box::new(n),
            Err(_) => native_for(lang)?,
        };
        s.set_rate(self.rate);
        s.set_pitch(self.pitch);
        s.set_volume(self.volume);
        log::info!("language {lang}: {} ({}) [{:?}]", s.name(), s.voice(), std::thread::current().name());
        Some(s)
    }

    fn start_download(&self, lang: &str) {
        // Already installed but not usable (no neural engine here): a "download"
        // would finish at once and make set_language rebuild the voice every time.
        if !self.auto_download || crate::voices::package_for(lang).is_none() || crate::voices::is_installed(lang) {
            return;
        }
        if !self.downloading.lock_ok().insert(lang.to_string()) {
            return;
        }
        let (lang, downloading, finished) = (lang.to_string(), self.downloading.clone(), self.finished.clone());
        let _ = std::thread::Builder::new().name(format!("voice-download-{lang}")).spawn(move || {
            match crate::voices::install(&lang) {
                Ok(p) => {
                    log::info!("installed {} voice at {}", speechyaap_core::speech::lang::name(&lang), p.display());
                    finished.lock_ok().insert(lang.clone());
                }
                Err(e) => log::warn!("{e}"),
            }
            downloading.lock_ok().remove(&lang);
        });
    }
}

/// The operating system's own voice for a language.
#[allow(unused_variables)]
fn native_for(lang: &str) -> Option<Box<dyn Synth>> {
    #[cfg(target_os = "macos")]
    {
        return crate::macos::AvSynth::for_language(lang).map(|s| Box::new(s) as Box<dyn Synth>);
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        // eSpeak NG reads ~100 languages, Urdu included.
        let mut e = crate::espeak::Espeak::new()?;
        return e.set_voice(lang).then(|| Box::new(e) as Box<dyn Synth>);
    }
    #[allow(unreachable_code)]
    None
}

impl Synth for MultiSynth {
    fn name(&self) -> &str {
        self.primary.name()
    }
    fn set_param(&mut self, name: &str, value: u8) {
        self.primary.set_param(name, value);
    }
    fn has_param(&self, name: &str) -> bool {
        self.primary.has_param(name)
    }
    fn speak(&mut self, text: &str) {
        self.engine().speak(text);
    }
    fn cancel(&mut self) {
        self.primary.cancel();
        for s in self.others.values_mut().flatten() {
            s.cancel();
        }
    }
    fn is_speaking(&self) -> bool {
        self.primary.is_speaking() || self.others.values().flatten().any(|s| s.is_speaking())
    }
    fn voices(&self) -> Vec<VoiceInfo> {
        self.primary.voices()
    }
    fn set_voice(&mut self, id: &str) -> bool {
        self.primary.set_voice(id)
    }
    fn voice(&self) -> String {
        self.primary.voice()
    }
    fn set_rate(&mut self, r: u8) {
        self.rate = r;
        self.primary.set_rate(r);
        for s in self.others.values_mut().flatten() {
            s.set_rate(r);
        }
    }
    fn set_pitch(&mut self, p: u8) {
        self.pitch = p;
        self.primary.set_pitch(p);
        for s in self.others.values_mut().flatten() {
            s.set_pitch(p);
        }
    }
    fn set_volume(&mut self, v: u8) {
        self.volume = v;
        self.primary.set_volume(v);
        for s in self.others.values_mut().flatten() {
            s.set_volume(v);
        }
    }
    fn pause(&mut self, p: bool) {
        self.engine().pause(p);
    }
    fn set_language(&mut self, lang: &str) -> bool {
        if lang.is_empty() {
            self.current.clear();
            return true;
        }
        // A finished download replaces whatever stood in for the voice.
        if self.finished.lock_ok().remove(lang) {
            self.others.remove(lang);
        }
        if !self.others.contains_key(lang) {
            let s = self.create(lang);
            let neural = s.as_ref().is_some_and(|s| s.name() == "neural");
            if !neural {
                self.start_download(lang);
            }
            self.others.insert(lang.to_string(), s);
        }
        let ok = matches!(self.others.get(lang), Some(Some(_)));
        self.current = if ok { lang.to_string() } else { String::new() };
        ok
    }
}
