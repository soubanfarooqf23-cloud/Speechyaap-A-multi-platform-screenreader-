//! Natural (neural) voices for other languages: a catalog of Piper voices,
//! downloaded once into the user's voices folder when first needed.
//!
//! Urdu has no Piper voice. Spoken Urdu and Hindi are one language
//! (Hindustani), so the Urdu voice is the Hindi voice with its phonemizer
//! switched to eSpeak NG's Urdu rules, which read Urdu script.

use speechyaap_core::LockExt;
use std::path::{Path, PathBuf};

const BASE: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models";

/// Language → Piper voice package (without the "vits-piper-" prefix).
pub const CATALOG: &[(&str, &str)] = &[
    ("en", "en_US-lessac-medium"),
    ("fr", "fr_FR-siwis-medium"),
    ("es", "es_ES-sharvard-medium"),
    ("de", "de_DE-thorsten-medium"),
    ("it", "it_IT-paola-medium"),
    ("pt", "pt_BR-faber-medium"),
    ("ru", "ru_RU-irina-medium"),
    ("uk", "uk_UA-ukrainian_tts-medium"),
    ("pl", "pl_PL-gosia-medium"),
    ("tr", "tr_TR-fettah-medium"),
    ("ar", "ar_JO-kareem-medium"),
    ("fa", "fa_IR-gyro-medium"),
    ("hi", "hi_IN-rohan-medium"),
    ("ur", "ur_PK-rohan-medium"),
    ("ne", "ne_NP-google-medium"),
    ("vi", "vi_VN-vais1000-medium"),
    ("sw", "sw_CD-lanfrica-medium"),
    ("zh", "zh_CN-huayan-medium"),
];

pub fn package_for(lang: &str) -> Option<&'static str> {
    CATALOG.iter().find(|(l, _)| *l == lang).map(|(_, p)| *p)
}

/// Where downloaded voices live (next to speechyaap.toml).
/// The natural voice for `lang` is already on disk.
pub fn is_installed(lang: &str) -> bool {
    package_for(lang).is_some_and(|pkg| user_voice_dir().join(pkg).join("tokens.txt").is_file())
}

pub fn user_voice_dir() -> PathBuf {
    speechyaap_core::config::Config::default_path().parent().map(Path::to_path_buf).unwrap_or_default().join("voices")
}

/// The language of a voice folder name ("fr_FR-siwis-medium" → "fr").
pub fn lang_of(voice_name: &str) -> String {
    voice_name.split(['_', '-']).next().unwrap_or("").to_lowercase()
}

fn run(cmd: &str, args: &[&str]) -> Result<(), String> {
    let st = std::process::Command::new(cmd).args(args).status().map_err(|e| format!("{cmd}: {e}"))?;
    if st.success() {
        Ok(())
    } else {
        Err(format!("{cmd} failed ({st})"))
    }
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let p = e.path();
        if p.is_dir() {
            copy_dir(&p, &to.join(e.file_name()))?;
        } else {
            std::fs::copy(&p, to.join(e.file_name()))?;
        }
    }
    Ok(())
}

/// Switch a Piper model's eSpeak voice (`voice` metadata) in place. The
/// value must be the same length, which keeps the protobuf valid.
pub fn patch_espeak_voice(model: &Path, from: &str, to: &str) -> Result<(), String> {
    if from.len() != to.len() {
        return Err("voice codes must have the same length".into());
    }
    let mut b = std::fs::read(model).map_err(|e| e.to_string())?;
    let mut key = vec![0x0a, 5];
    key.extend_from_slice(b"voice");
    key.push(0x12);
    key.push(from.len() as u8);
    key.extend_from_slice(from.as_bytes());
    let i = b.windows(key.len()).rposition(|w| w == key.as_slice()).ok_or("voice metadata not found in the model")?;
    let at = i + key.len() - from.len();
    b[at..at + to.len()].copy_from_slice(to.as_bytes());
    std::fs::write(model, b).map_err(|e| e.to_string())
}

/// Download and install the voice for `lang` (blocking; run it on a worker
/// thread). Returns the installed voice folder.
pub fn install(lang: &str) -> Result<PathBuf, String> {
    // One download per voice at a time, process-wide.
    static BUSY: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    loop {
        let mut b = BUSY.lock_ok();
        if !b.iter().any(|l| l == lang) {
            b.push(lang.to_string());
            break;
        }
        drop(b);
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    let r = install_inner(lang);
    BUSY.lock_ok().retain(|l| l != lang);
    r
}

fn install_inner(lang: &str) -> Result<PathBuf, String> {
    let pkg = package_for(lang).ok_or_else(|| format!("no natural voice is available for {}", speechyaap_core::speech::lang::name(lang)))?;
    let dest_root = user_voice_dir();
    let dest = dest_root.join(pkg);
    if dest.join("tokens.txt").is_file() {
        return Ok(dest);
    }
    if lang == "ur" {
        // Urdu: the Hindi voice, reading Urdu script with Urdu rules.
        let hi = install("hi")?;
        let tmp = dest_root.join(format!(".{pkg}.partial-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        copy_dir(&hi, &tmp).map_err(|e| e.to_string())?;
        let model = std::fs::read_dir(&tmp).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "onnx")).ok_or("no model in the Hindi voice")?;
        patch_espeak_voice(&model, "hi", "ur")?;
        if !tmp.join("espeak-ng-data").join("ur_dict").is_file() {
            return Err("the Urdu pronunciation dictionary is missing".into());
        }
        std::fs::rename(&tmp, &dest).map_err(|e| e.to_string())?;
        return Ok(dest);
    }
    std::fs::create_dir_all(&dest_root).map_err(|e| e.to_string())?;
    // Leftovers of downloads cut short (Speechyaap quit mid-download).
    if let Ok(rd) = std::fs::read_dir(&dest_root) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            let stale = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age.as_secs() > 600);
            if (n.starts_with(&format!(".download-{pkg}")) || n.starts_with(&format!(".{pkg}.partial"))) && stale {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
    let work = dest_root.join(format!(".download-{pkg}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    // The compact (int8) build is a third of the size and sounds the same
    // to the ear; Chinese ships only the full one.
    let mut fetched = None;
    for suffix in ["-int8", ""] {
        let name = format!("vits-piper-{pkg}{suffix}");
        let archive = work.join(format!("{name}.tar.bz2"));
        let url = format!("{BASE}/{name}.tar.bz2");
        let curl = if cfg!(windows) { "curl.exe" } else { "curl" };
        if run(curl, &["-fsSL", "--retry", "2", "-o", &archive.to_string_lossy(), &url]).is_ok() {
            fetched = Some((name, archive));
            break;
        }
    }
    let (name, archive) = fetched.ok_or_else(|| format!("could not download the {} voice; check the internet connection", speechyaap_core::speech::lang::name(lang)))?;
    let tar = if cfg!(windows) { "tar.exe" } else { "tar" };
    run(tar, &["xjf", &archive.to_string_lossy(), "-C", &work.to_string_lossy()])?;
    let src = work.join(&name);
    let tmp = dest_root.join(format!(".{pkg}.partial-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    for e in std::fs::read_dir(&src).map_err(|e| e.to_string())?.flatten() {
        let p = e.path();
        let f = e.file_name().to_string_lossy().into_owned();
        if p.is_dir() && f == "espeak-ng-data" {
            copy_dir(&p, &tmp.join(f)).map_err(|e| e.to_string())?;
        } else if f.ends_with(".onnx") || f == "tokens.txt" || f == "MODEL_CARD" {
            std::fs::copy(&p, tmp.join(&f)).map_err(|e| e.to_string())?;
        }
    }
    let _ = std::fs::remove_dir_all(&dest);
    std::fs::rename(&tmp, &dest).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(&work);
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_and_patch() {
        assert_eq!(package_for("ur"), Some("ur_PK-rohan-medium"));
        assert_eq!(lang_of("fr_FR-siwis-medium"), "fr");
        let dir = std::env::temp_dir().join(format!("speechyaap-patch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let m = dir.join("m.onnx");
        let mut b = b"junk\x0a\x08language\x12\x05Hindi".to_vec();
        b.extend_from_slice(b"\x0a\x05voice\x12\x02hi\x72more");
        std::fs::write(&m, &b).unwrap();
        patch_espeak_voice(&m, "hi", "ur").unwrap();
        let out = std::fs::read(&m).unwrap();
        assert!(out.windows(11).any(|w| w == b"\x0a\x05voice\x12\x02ur"));
        assert_eq!(out.len(), b.len());
        let _ = std::fs::remove_dir_all(dir);
    }
}
