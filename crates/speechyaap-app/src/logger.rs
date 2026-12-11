//! Tiny logger: stderr plus a rotating file (no extra dependencies).

use speechyaap_core::LockExt;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

const MAX_LOG: u64 = 2_000_000;

/// The live log file and the bytes in it.
struct LogFile {
    file: File,
    size: u64,
    dir: PathBuf,
}

impl LogFile {
    fn write(&mut self, line: &str) {
        let _ = self.file.write_all(line.as_bytes());
        self.size += line.len() as u64;
        if self.size > MAX_LOG {
            self.rotate();
        }
    }
    fn rotate(&mut self) {
        let path = self.dir.join("speechyaap.log");
        let _ = std::fs::rename(&path, self.dir.join("speechyaap-old.log"));
        if let Ok(f) = OpenOptions::new().create(true).append(true).open(&path) {
            self.file = f;
        }
        self.size = 0;
    }
}

struct Logger {
    file: Mutex<Option<LogFile>>,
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
            f.write(&line);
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
    if std::fs::metadata(&path).map(|m| m.len() > MAX_LOG).unwrap_or(false) {
        let _ = std::fs::rename(&path, dir.join("speechyaap-old.log"));
    }
    let file = OpenOptions::new().create(true).append(true).open(&path).ok().map(|file| {
        let size = file.metadata().map(|m| m.len()).unwrap_or(0);
        LogFile { file, size, dir: dir.clone() }
    });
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotates_when_over_limit() {
        let dir = std::env::temp_dir().join(format!("speechyaap-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = OpenOptions::new().create(true).append(true).open(dir.join("speechyaap.log")).unwrap();
        let mut lf = LogFile { file, size: 0, dir: dir.clone() };
        let line = "x".repeat(99) + "\n";
        for _ in 0..25_000 {
            lf.write(&line);
        }
        assert!(std::fs::metadata(dir.join("speechyaap.log")).unwrap().len() < MAX_LOG);
        assert!(dir.join("speechyaap-old.log").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
