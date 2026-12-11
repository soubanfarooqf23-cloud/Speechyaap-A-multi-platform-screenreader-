//! Tiny logger: stderr plus a rotating file (no extra dependencies).

use speechyaap_core::LockExt;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

struct Logger {
    file: Mutex<Option<File>>,
    level: log::LevelFilter,
}

impl log::Log for Logger {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= self.level
    }
    fn log(&self, r: &log::Record) {
        if !self.enabled(r.metadata()) {
            return;
        }
        let line = format!("{} {:<5} {}: {}\n", chrono::Local::now().format("%H:%M:%S%.3f"), r.level(), r.target(), r.args());
        eprint!("{line}");
        if let Some(f) = self.file.lock_ok().as_mut() {
            let _ = f.write_all(line.as_bytes());
        }
    }
    fn flush(&self) {}
}

pub fn log_dir() -> PathBuf {
    speechyaap_core::config::Config::default_path().parent().map(|p| p.join("logs")).unwrap_or_else(|| PathBuf::from("."))
}

pub fn init(verbose: bool) {
    let dir = log_dir();
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("speechyaap.log");
    // Keep one previous log, like NVDA's nvda-old.log.
    if std::fs::metadata(&path).map(|m| m.len() > 2_000_000).unwrap_or(false) {
        let _ = std::fs::rename(&path, dir.join("speechyaap-old.log"));
    }
    let file = OpenOptions::new().create(true).append(true).open(path).ok();
    let level = match std::env::var("SPEECHYAAP_LOG").or_else(|_| std::env::var("LUMEN_LOG")).as_deref() {
        Ok("debug") => log::LevelFilter::Debug,
        Ok("trace") => log::LevelFilter::Trace,
        _ if verbose => log::LevelFilter::Debug,
        _ => log::LevelFilter::Info,
    };
    let logger = Box::leak(Box::new(Logger { file: Mutex::new(file), level }));
    let _ = log::set_logger(logger);
    log::set_max_level(level);
}
