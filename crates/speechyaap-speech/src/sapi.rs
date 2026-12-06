//! SAPI 5 driver (Windows).

use speechyaap_core::speech::{Synth, VoiceInfo};
use windows::core::PCWSTR;
use windows::Win32::Media::Speech::{ISpVoice, SpVoice, SPF_ASYNC, SPF_IS_NOT_XML, SPF_PURGEBEFORESPEAK, SPVOICESTATUS};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};

pub struct Sapi {
    voice: Option<ISpVoice>,
    rate: u8,
    volume: u8,
}

// Used only on the speech thread, which initialises COM as MTA.
unsafe impl Send for Sapi {}

impl Sapi {
    pub fn new() -> Option<Self> {
        Some(Sapi { voice: None, rate: 50, volume: 100 })
    }

    fn v(&mut self) -> Option<&ISpVoice> {
        if self.voice.is_none() {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                self.voice = CoCreateInstance(&SpVoice, None, CLSCTX_ALL).ok();
                if let Some(v) = &self.voice {
                    let _ = v.SetRate(self.rate as i32 / 5 - 10);
                    let _ = v.SetVolume(self.volume as u16);
                }
            }
        }
        self.voice.as_ref()
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

impl Synth for Sapi {
    fn name(&self) -> &str {
        "sapi5"
    }
    fn speak(&mut self, text: &str) {
        let w = wide(text);
        if let Some(v) = self.v() {
            unsafe {
                let flags = (SPF_ASYNC.0 | SPF_IS_NOT_XML.0) as u32;
                let _ = v.Speak(PCWSTR(w.as_ptr()), flags, None);
            }
        }
    }
    fn cancel(&mut self) {
        let empty = wide("");
        if let Some(v) = self.v() {
            unsafe {
                let flags = (SPF_ASYNC.0 | SPF_PURGEBEFORESPEAK.0 | SPF_IS_NOT_XML.0) as u32;
                let _ = v.Speak(PCWSTR(empty.as_ptr()), flags, None);
            }
        }
    }
    fn is_speaking(&self) -> bool {
        let Some(v) = self.voice.as_ref() else { return false };
        let mut st = SPVOICESTATUS::default();
        unsafe {
            if v.GetStatus(&mut st, std::ptr::null_mut()).is_ok() {
                // SPRS_IS_SPEAKING = 2
                return st.dwRunningState & 2 != 0;
            }
        }
        false
    }
    fn voices(&self) -> Vec<VoiceInfo> {
        vec![VoiceInfo { id: "default".into(), name: "System default".into(), language: String::new() }]
    }
    fn set_rate(&mut self, r: u8) {
        self.rate = r;
        if let Some(v) = self.v() {
            unsafe {
                let _ = v.SetRate(r as i32 / 5 - 10);
            }
        }
    }
    fn set_volume(&mut self, vol: u8) {
        self.volume = vol;
        if let Some(v) = self.v() {
            unsafe {
                let _ = v.SetVolume(vol as u16);
            }
        }
    }
}
