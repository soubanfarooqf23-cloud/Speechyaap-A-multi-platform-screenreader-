//! Speechyaap screen reader core.
//!
//! Everything here is platform independent and unit tested. OS specifics
//! live in `speechyaap-platform`; synthesizers in `speechyaap-speech`.

pub mod addons;
pub mod braille;
pub mod browse;
pub mod commands;
pub mod config;
pub mod events;
pub mod keymap;
pub mod keys;
pub mod model;
pub mod platform;
pub mod router;
pub mod speech;
pub mod sync;
pub mod table;
pub mod text;

pub use sync::LockExt;

pub const NAME: &str = "Speechyaap";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
