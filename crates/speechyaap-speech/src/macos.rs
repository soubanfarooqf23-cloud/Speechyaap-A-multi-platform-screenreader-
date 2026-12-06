//! AVSpeechSynthesizer driver. macOS 13+ ships the real Eloquence engine as
//! system voices (`com.apple.eloquence.*`), so this is Speechyaap's default
//! Eloquence path on the Mac with zero extra installs.

use speechyaap_core::speech::{Synth, VoiceInfo};
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::{AnyObject, Bool};
use objc2::{class, msg_send};
use std::ffi::{c_char, CStr, CString};

#[link(name = "AVFoundation", kind = "framework")]
extern "C" {}
#[link(name = "Foundation", kind = "framework")]
extern "C" {}

fn ns(s: &str) -> Retained<AnyObject> {
    let c = CString::new(s.replace('\0', " ")).unwrap();
    unsafe { msg_send![class!(NSString), stringWithUTF8String: c.as_ptr()] }
}

fn rs(obj: &AnyObject) -> String {
    unsafe {
        let p: *const c_char = msg_send![obj, UTF8String];
        if p.is_null() {
            String::new()
        } else {
            CStr::from_ptr(p).to_string_lossy().into_owned()
        }
    }
}

pub struct AvSynth {
    synth: Retained<AnyObject>,
    voice: Option<Retained<AnyObject>>,
    voice_id: String,
    rate: u8,
    pitch: u8,
    volume: u8,
}

// The synthesizer object is created and then used only on the speech thread
// that owns this driver; AVSpeechSynthesizer is safe to drive from one thread.
unsafe impl Send for AvSynth {}

pub const PREFERRED_ELOQUENCE: &str = "com.apple.eloquence.en-US.Reed";

impl AvSynth {
    pub fn new() -> Option<Self> {
        autoreleasepool(|_| {
            let synth: Option<Retained<AnyObject>> = unsafe { msg_send![class!(AVSpeechSynthesizer), new] };
            let synth = synth?;
            let mut s = AvSynth { synth, voice: None, voice_id: String::new(), rate: 50, pitch: 50, volume: 100 };
            // Default to Eloquence: Reed in the user's English locale, else any Eloquence voice.
            let lang = std::env::var("LANG").unwrap_or_default().replace('_', "-");
            let lang = lang.split('.').next().unwrap_or("en-US").to_string();
            let voices = s.voices();
            let pick = voices
                .iter()
                .find(|v| v.id.contains("eloquence") && v.language == lang && v.name == "Reed")
                .or_else(|| voices.iter().find(|v| v.id == PREFERRED_ELOQUENCE))
                .or_else(|| voices.iter().find(|v| v.id.contains("eloquence")))
                .map(|v| v.id.clone());
            if let Some(id) = pick {
                s.set_voice(&id);
            }
            Some(s)
        })
    }

    /// A system voice for `lang` ("fr", "hi"): Eloquence first (screen
    /// reader users know it), then enhanced/premium voices, then any.
    pub fn for_language(lang: &str) -> Option<Self> {
        let mut s = AvSynth::new()?;
        let voices = s.voices();
        let of_lang: Vec<_> = voices.iter().filter(|v| v.language.split(['-', '_']).next().is_some_and(|l| l.eq_ignore_ascii_case(lang))).collect();
        let pick = of_lang
            .iter()
            .find(|v| v.id.contains("eloquence"))
            .or_else(|| of_lang.iter().find(|v| v.id.contains("premium") || v.id.contains("enhanced")))
            .or_else(|| of_lang.iter().find(|v| !v.id.contains("speech.synthesis.voice")))
            .or(of_lang.first())?;
        let id = pick.id.clone();
        s.set_voice(&id).then_some(s)
    }

    pub fn has_eloquence() -> bool {
        AvSynth::new().map(|s| s.voices().iter().any(|v| v.id.contains("eloquence"))).unwrap_or(false)
    }
}

impl Synth for AvSynth {
    fn name(&self) -> &str {
        if self.voice_id.contains("eloquence") {
            "eloquence"
        } else {
            "avspeech"
        }
    }

    fn speak(&mut self, text: &str) {
        autoreleasepool(|_| unsafe {
            let s = ns(text);
            let utt: Retained<AnyObject> = msg_send![class!(AVSpeechUtterance), speechUtteranceWithString: &*s];
            // NVDA 0..100 → AVSpeech 0.0..1.0 (0.5 = normal). Eloquence is
            // famous for intelligibility at speed, so the top of the range is fast.
            let rate = self.rate as f32 / 100.0;
            let pitch = 0.5 + (self.pitch as f32 / 100.0) * 1.5;
            let _: () = msg_send![&utt, setRate: rate];
            let _: () = msg_send![&utt, setPitchMultiplier: pitch];
            let _: () = msg_send![&utt, setVolume: self.volume as f32 / 100.0];
            let _: () = msg_send![&utt, setPreUtteranceDelay: 0.0f64];
            let _: () = msg_send![&utt, setPostUtteranceDelay: 0.0f64];
            if let Some(v) = &self.voice {
                let _: () = msg_send![&utt, setVoice: &**v];
            }
            let _: () = msg_send![&self.synth, speakUtterance: &*utt];
        });
    }

    fn cancel(&mut self) {
        unsafe {
            // AVSpeechBoundaryImmediate = 0
            let _: Bool = msg_send![&self.synth, stopSpeakingAtBoundary: 0isize];
        }
    }

    fn is_speaking(&self) -> bool {
        unsafe {
            let b: Bool = msg_send![&self.synth, isSpeaking];
            b.as_bool()
        }
    }

    fn pause(&mut self, paused: bool) {
        unsafe {
            if paused {
                let _: Bool = msg_send![&self.synth, pauseSpeakingAtBoundary: 0isize];
            } else {
                let _: Bool = msg_send![&self.synth, continueSpeaking];
            }
        }
    }

    fn voices(&self) -> Vec<VoiceInfo> {
        autoreleasepool(|_| unsafe {
            let arr: Retained<AnyObject> = msg_send![class!(AVSpeechSynthesisVoice), speechVoices];
            let n: usize = msg_send![&arr, count];
            let mut out = Vec::with_capacity(n);
            for i in 0..n {
                let v: Retained<AnyObject> = msg_send![&arr, objectAtIndex: i];
                let id: Retained<AnyObject> = msg_send![&v, identifier];
                let name: Retained<AnyObject> = msg_send![&v, name];
                let lang: Retained<AnyObject> = msg_send![&v, language];
                out.push(VoiceInfo { id: rs(&id), name: rs(&name), language: rs(&lang) });
            }
            out
        })
    }

    fn set_voice(&mut self, id: &str) -> bool {
        autoreleasepool(|_| unsafe {
            let s = ns(id);
            let v: Option<Retained<AnyObject>> = msg_send![class!(AVSpeechSynthesisVoice), voiceWithIdentifier: &*s];
            match v {
                Some(v) => {
                    self.voice = Some(v);
                    self.voice_id = id.to_string();
                    true
                }
                None => false,
            }
        })
    }

    fn voice(&self) -> String {
        self.voice_id.clone()
    }
    fn set_rate(&mut self, r: u8) {
        self.rate = r;
    }
    fn set_pitch(&mut self, p: u8) {
        self.pitch = p;
    }
    fn set_volume(&mut self, v: u8) {
        self.volume = v;
    }
}
