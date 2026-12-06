//! OS backends. `create()` returns the backend for the running OS.

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(windows)]
pub mod windows;

pub mod brlapi;
pub mod png_util;
pub mod sounds;

/// Bumped when earcon designs change, so cached WAV files are regenerated.
pub const SOUND_VERSION: u32 = 1;

use speechyaap_core::config::Config;
use speechyaap_core::platform::Platform;

pub fn create(cfg: &Config) -> Box<dyn Platform> {
    #[cfg(target_os = "macos")]
    {
        if cfg.general.mac_keyboard_navigation {
            macos::system::enable_keyboard_navigation();
        }
        Box::new(macos::MacPlatform::new(cfg.general.remap_capslock))
    }
    #[cfg(windows)]
    {
        let _ = cfg;
        Box::new(windows::WinPlatform::new())
    }
    #[cfg(target_os = "linux")]
    {
        let _ = cfg;
        Box::new(linux::LinuxPlatform::new())
    }
}
