//! Install an Eloquence / IBM ViaVoice (ECI) engine the user already has into
//! Speechyaap's own folder, so it is Speechyaap's voice without NVDA.
//!
//! The engine is commercial software: Speechyaap never ships or downloads
//! it. This copies the user's own copy, from an NVDA add-on file such as
//! IBMTTS (`.nvda-addon`, a zip), from a folder, or from `eci.dll` itself.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Engines are tens of MB; a file far larger than this is not one.
const MAX_TOTAL: u64 = 400 << 20;

/// `<config folder>/eloquence`: where an installed engine lives.
pub fn engine_dir() -> PathBuf {
    let cfg = speechyaap_core::config::Config::default_path();
    cfg.parent().map(Path::to_path_buf).unwrap_or_default().join("eloquence")
}

/// The installed engine library, if any.
pub fn installed_library() -> Option<PathBuf> {
    library_in(&engine_dir())
}

fn library_names() -> &'static [&'static str] {
    if cfg!(windows) {
        &["eci.dll"]
    } else {
        &["libibmeci.so", "eci.so", "libeci.so"]
    }
}

fn library_in(dir: &Path) -> Option<PathBuf> {
    fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| {
        p.is_file() && p.file_name().is_some_and(|n| library_names().contains(&n.to_string_lossy().to_lowercase().as_str()))
    })
}

/// An Eloquence add-on file in the user's Downloads, Desktop or Documents.
pub fn find_addon_file() -> Option<PathBuf> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)?;
    let mut found: Vec<PathBuf> = vec![];
    for sub in ["Downloads", "Desktop", "Documents"] {
        scan(&home.join(sub), 2, &mut found);
    }
    // The newest one wins.
    found.sort_by_key(|p| fs::metadata(p).and_then(|m| m.modified()).ok());
    found.pop()
}

fn scan(dir: &Path, depth: u32, found: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten().take(2000) {
        let p = e.path();
        let Ok(t) = e.file_type() else { continue };
        if t.is_dir() {
            if depth > 0 {
                scan(&p, depth - 1, found);
            }
        } else if is_eloquence_addon_name(&e.file_name().to_string_lossy()) {
            found.push(p);
        }
    }
}

fn is_eloquence_addon_name(name: &str) -> bool {
    let n = name.to_lowercase();
    n.ends_with(".nvda-addon") && ["ibmtts", "eloquence", "eci", "viavoice"].iter().any(|k| n.contains(k))
}

/// Copy the engine from `src` into [`engine_dir`]; returns the library path.
pub fn install(src: &Path) -> Result<PathBuf, String> {
    install_into(src, &engine_dir())
}

pub fn install_into(src: &Path, dest: &Path) -> Result<PathBuf, String> {
    let parent = dest.parent().ok_or("no folder for the engine")?;
    fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    let tmp = parent.join("eloquence.new");
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let result = if src.is_dir() {
        let lib = find_in_tree(src, 6).ok_or_else(|| format!("no Eloquence engine (eci.dll) in {}", src.display()))?;
        copy_dir_files(lib.parent().unwrap_or(src), &tmp)
    } else if src.file_name().is_some_and(|n| library_names().contains(&n.to_string_lossy().to_lowercase().as_str())) {
        copy_dir_files(src.parent().unwrap_or(Path::new(".")), &tmp)
    } else {
        extract_zip(src, &tmp)
    };
    if let Err(e) = result {
        let _ = fs::remove_dir_all(&tmp);
        return Err(e);
    }
    let Some(lib) = library_in(&tmp) else {
        let _ = fs::remove_dir_all(&tmp);
        return Err("the engine library is missing".into());
    };
    let name = lib.file_name().map(|n| n.to_owned()).unwrap_or_default();
    let _ = fs::remove_dir_all(dest);
    fs::rename(&tmp, dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    Ok(dest.join(name))
}

fn find_in_tree(dir: &Path, depth: u32) -> Option<PathBuf> {
    if let Some(l) = library_in(dir) {
        return Some(l);
    }
    if depth == 0 {
        return None;
    }
    fs::read_dir(dir).ok()?.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).find_map(|e| find_in_tree(&e.path(), depth - 1))
}

fn copy_dir_files(from: &Path, to: &Path) -> Result<(), String> {
    let mut total = 0u64;
    for e in fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))?.flatten() {
        let p = e.path();
        if !p.is_file() {
            continue;
        }
        total += e.metadata().map(|m| m.len()).unwrap_or(0);
        if total > MAX_TOTAL {
            return Err("that folder is far too large to be an Eloquence engine".into());
        }
        fs::copy(&p, to.join(e.file_name())).map_err(|err| format!("{}: {err}", p.display()))?;
    }
    Ok(())
}

/// Extract the folder holding the engine library from a zip (an NVDA
/// add-on). Everything else in the add-on (NVDA's Python driver) is skipped.
fn extract_zip(file: &Path, to: &Path) -> Result<(), String> {
    let f = fs::File::open(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let mut zip = zip::ZipArchive::new(f).map_err(|e| format!("{} is not an add-on file: {e}", file.display()))?;
    // The folder (inside the zip) that holds the library.
    let mut engine_folder: Option<PathBuf> = None;
    for i in 0..zip.len() {
        let Ok(entry) = zip.by_index(i) else { continue };
        let Some(path) = entry.enclosed_name() else { continue };
        if path.file_name().is_some_and(|n| library_names().contains(&n.to_string_lossy().to_lowercase().as_str())) {
            engine_folder = Some(path.parent().map(Path::to_path_buf).unwrap_or_default());
            break;
        }
    }
    let folder = engine_folder.ok_or("this add-on has no Eloquence engine (eci.dll) in it")?;
    let mut total = 0u64;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
        if entry.is_dir() {
            continue;
        }
        let Some(path) = entry.enclosed_name() else { continue };
        if path.parent() != Some(folder.as_path()) {
            continue;
        }
        let Some(name) = path.file_name() else { continue };
        total += entry.size();
        if total > MAX_TOTAL {
            return Err("that add-on is far too large to be an Eloquence engine".into());
        }
        let mut buf = Vec::with_capacity(entry.size() as usize);
        entry.by_ref().take(MAX_TOTAL).read_to_end(&mut buf).map_err(|e| e.to_string())?;
        fs::write(to.join(name), buf).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("sy-eci-install-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn lib_name() -> &'static str {
        library_names()[0]
    }

    #[test]
    fn installs_the_engine_folder_from_an_addon_file() {
        let d = tmp("zip");
        let addon = d.join("IBMTTS-1.0.nvda-addon");
        let mut z = zip::ZipWriter::new(fs::File::create(&addon).unwrap());
        let opt = zip::write::SimpleFileOptions::default();
        for (name, body) in [
            ("manifest.ini", "name = IBMTTS"),
            ("synthDrivers/ibmeci.py", "python"),
            ("synthDrivers/IBMTTS/ENU.SYN", "voice"),
            ("synthDrivers/IBMTTS/ECI.INI", "Path=.\\enu.syn"),
            ("../escape.txt", "never"),
        ] {
            z.start_file(name, opt).unwrap();
            z.write_all(body.as_bytes()).unwrap();
        }
        z.start_file(format!("synthDrivers/IBMTTS/{}", lib_name().to_uppercase()), opt).unwrap();
        z.write_all(b"MZ").unwrap();
        z.finish().unwrap();

        let dest = d.join("cfg").join("eloquence");
        let lib = install_into(&addon, &dest).unwrap();
        assert!(lib.is_file());
        assert_eq!(fs::read_to_string(dest.join("ENU.SYN")).unwrap(), "voice");
        assert!(dest.join("ECI.INI").is_file());
        assert!(!dest.join("ibmeci.py").exists(), "NVDA's driver is not copied");
        assert!(!d.join("cfg").join("escape.txt").exists() && !d.join("escape.txt").exists());
        assert_eq!(library_in(&dest), Some(lib));

        // Installing again replaces the old copy.
        install_into(&addon, &dest).unwrap();
        assert!(!d.join("cfg").join("eloquence.new").exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn installs_from_a_folder_and_refuses_files_without_an_engine() {
        let d = tmp("dir");
        let src = d.join("addons").join("IBMTTS").join("synthDrivers").join("IBMTTS");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join(lib_name()), b"MZ").unwrap();
        fs::write(src.join("ENU.SYN"), b"voice").unwrap();
        let dest = d.join("cfg").join("eloquence");
        install_into(&d.join("addons"), &dest).unwrap();
        assert!(dest.join("ENU.SYN").is_file());

        let bad = d.join("other.nvda-addon");
        let mut z = zip::ZipWriter::new(fs::File::create(&bad).unwrap());
        z.start_file("manifest.ini", zip::write::SimpleFileOptions::default()).unwrap();
        z.finish().unwrap();
        assert!(install_into(&bad, &d.join("cfg2").join("eloquence")).unwrap_err().contains("no Eloquence engine"));
        assert!(install_into(&d.join("missing.nvda-addon"), &d.join("cfg3").join("eloquence")).is_err());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn recognises_eloquence_addon_names() {
        assert!(is_eloquence_addon_name("IBMTTS-26.6.2-by-BHP.NVDA-Addon"));
        assert!(is_eloquence_addon_name("eloquence-10.nvda-addon"));
        assert!(!is_eloquence_addon_name("clock.nvda-addon"));
        assert!(!is_eloquence_addon_name("ibmtts.zip"));
    }
}
