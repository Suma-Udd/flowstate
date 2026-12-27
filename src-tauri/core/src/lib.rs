//! Everything in Flowstate that needs no Windows: settings, the stores, the
//! history database, the text pipeline and the update check. It builds and is
//! tested on any system.

pub mod apps;
pub mod coding;
pub mod config;
pub mod dictionary;
pub mod error_log;
pub mod files;
pub mod guard;
pub mod history;
pub mod hotkey;
pub mod insights;
pub mod language;
pub mod loudness;
pub mod model;
pub mod pipeline;
pub mod prompt;
pub mod providers;
pub mod scratchpad;
pub mod snippets;
pub mod time;
pub mod update;
pub mod window;
pub mod words;
