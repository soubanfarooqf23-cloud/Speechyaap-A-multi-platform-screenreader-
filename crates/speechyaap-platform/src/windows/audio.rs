//! Other applications' audio sessions (NVDA's audio ducking and sound
//! split): volume and left/right channel levels of every render session
//! except Speechyaap's own.

use super::uia::ensure_com;
use windows::core::Interface;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

pub fn set_other_apps(volume: f32, left: f32, right: f32) -> Result<(), String> {
    ensure_com();
    let me = std::process::id();
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|e| e.to_string())?;
        let dev = en.GetDefaultAudioEndpoint(eRender, eConsole).map_err(|e| e.to_string())?;
        let mgr: IAudioSessionManager2 = dev.Activate(CLSCTX_ALL, None).map_err(|e| e.to_string())?;
        let sessions = mgr.GetSessionEnumerator().map_err(|e| e.to_string())?;
        for i in 0..sessions.GetCount().unwrap_or(0) {
            let Ok(ctl) = sessions.GetSession(i) else { continue };
            let Ok(ctl2) = ctl.cast::<IAudioSessionControl2>() else { continue };
            // System sounds (S_OK here) and Speechyaap itself are left alone.
            if ctl2.IsSystemSoundsSession().0 == 0 || ctl2.GetProcessId().unwrap_or(0) == me {
                continue;
            }
            if let Ok(v) = ctl.cast::<ISimpleAudioVolume>() {
                let _ = v.SetMasterVolume(volume.clamp(0.0, 1.0), std::ptr::null());
            }
            if let Ok(ch) = ctl.cast::<IChannelAudioVolume>() {
                if ch.GetChannelCount().unwrap_or(0) >= 2 {
                    let _ = ch.SetChannelVolume(0, left.clamp(0.0, 1.0), std::ptr::null());
                    let _ = ch.SetChannelVolume(1, right.clamp(0.0, 1.0), std::ptr::null());
                }
            }
        }
    }
    Ok(())
}
