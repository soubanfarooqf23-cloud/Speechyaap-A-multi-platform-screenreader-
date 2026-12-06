//! Add-ons (NVDA's addonHandler, simplified and safe to share).
//!
//! An add-on is a folder in `<config dir>/addons/` holding `addon.toml`:
//!
//! ```toml
//! name = "Weather"
//! description = "Speaks the local weather"
//!
//! [[command]]
//! gesture = "speechyaap+alt+w"
//! description = "Speak the weather"
//! run = "curl -s 'wttr.in?format=3'"   # stdout is spoken
//!
//! [[command]]
//! gesture = "speechyaap+alt+s"
//! description = "Save in nano"
//! apps = ["Terminal", "gnome-terminal-server"]
//! keys = ["control+o", "enter"]          # sent to the app
//! say = "saved"                           # spoken
//! ```
//!
//! A command may `say` text, `run` a shell command (its output is spoken),
//! send `keys`, or any mix. `apps` limits it to those applications.

use crate::keys::Gesture;
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct AddonCommand {
    pub gesture: String,
    pub description: String,
    pub say: String,
    pub run: String,
    pub keys: Vec<String>,
    pub apps: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Addon {
    pub name: String,
    pub description: String,
    pub version: String,
    #[serde(rename = "command")]
    pub commands: Vec<AddonCommand>,
    #[serde(skip)]
    pub dir: PathBuf,
}

/// One bound command, flattened for the router.
#[derive(Debug, Clone)]
pub struct Bound {
    pub addon: String,
    pub gesture: Gesture,
    pub cmd: AddonCommand,
    pub dir: PathBuf,
}

pub fn addons_dir(config_path: &Path) -> PathBuf {
    config_path.parent().map(Path::to_path_buf).unwrap_or_default().join("addons")
}

/// Load every add-on. Returns the add-ons, their bound commands, and
/// human-readable errors (bad TOML, bad gestures).
pub fn load(dir: &Path) -> (Vec<Addon>, Vec<Bound>, Vec<String>) {
    let mut addons = vec![];
    let mut bound = vec![];
    let mut errors = vec![];
    let Ok(rd) = std::fs::read_dir(dir) else { return (addons, bound, errors) };
    let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.join("addon.toml").is_file()).collect();
    dirs.sort();
    for d in dirs {
        let text = match std::fs::read_to_string(d.join("addon.toml")) {
            Ok(t) => t,
            Err(e) => {
                errors.push(format!("{}: {e}", d.display()));
                continue;
            }
        };
        let mut a: Addon = match toml::from_str(&text) {
            Ok(a) => a,
            Err(e) => {
                errors.push(format!("{}: {e}", d.display()));
                continue;
            }
        };
        if a.name.is_empty() {
            a.name = d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        }
        a.dir = d.clone();
        for c in &a.commands {
            match c.gesture.parse::<Gesture>() {
                Ok(g) => bound.push(Bound { addon: a.name.clone(), gesture: g, cmd: c.clone(), dir: d.clone() }),
                Err(e) => errors.push(format!("{}: {e}", a.name)),
            }
        }
        addons.push(a);
    }
    (addons, bound, errors)
}

impl AddonCommand {
    pub fn applies_to(&self, app: &str) -> bool {
        self.apps.is_empty() || self.apps.iter().any(|a| a.eq_ignore_ascii_case(app))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_addons() {
        let dir = std::env::temp_dir().join(format!("speechyaap-addons-{}", std::process::id()));
        let a = dir.join("weather");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::write(
            a.join("addon.toml"),
            "name = \"Weather\"\n[[command]]\ngesture = \"speechyaap+alt+w\"\nsay = \"sunny\"\n[[command]]\ngesture = \"bogus+++\"\n",
        )
        .unwrap();
        let (addons, bound, errors) = load(&dir);
        assert_eq!(addons.len(), 1);
        assert_eq!(bound.len(), 1);
        assert_eq!(bound[0].cmd.say, "sunny");
        assert_eq!(errors.len(), 1);
        assert!(bound[0].cmd.applies_to("anything"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
