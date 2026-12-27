//! `logs\flowstate.log` and the short list of recent errors in Settings. Never
//! the API key and, except for a rejected cleanup, never what was said.

use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::{json, Value};

use crate::time;

const KEEP: usize = 20;

pub struct ErrorLog {
    directory: PathBuf,
    recent: Mutex<VecDeque<Value>>,
}

impl ErrorLog {
    pub fn new(directory: PathBuf) -> Self {
        Self {
            directory,
            recent: Mutex::default(),
        }
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    fn write(&self, at: &str, message: &str) {
        // Logging must never break the thing it is trying to explain.
        let _ = fs::create_dir_all(&self.directory);
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.directory.join("flowstate.log"));
        if let Ok(mut file) = file {
            let _ = writeln!(file, "{at} {}", message.replace(['\r', '\n'], " "));
        }
    }

    /// An error the user may want to know about.
    pub fn error(&self, message: &str) {
        let message: String = message.chars().take(500).collect();
        let at = time::iso(time::now_ms());
        self.write(&at, &message);
        if let Ok(mut recent) = self.recent.lock() {
            recent.push_front(json!({ "at": at, "message": message }));
            recent.truncate(KEEP);
        }
    }

    /// Only for the log file.
    pub fn note(&self, message: &str) {
        let message: String = message.chars().take(1500).collect();
        self.write(&time::iso(time::now_ms()), &message);
    }

    pub fn recent(&self) -> Vec<Value> {
        self.recent.lock().map_or_else(|_| Vec::new(), |list| list.iter().cloned().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_errors_and_notes() {
        let folder = crate::files::test_folder().join("logs");
        let log = ErrorLog::new(folder.clone());
        for index in 0..25 {
            log.error(&format!("problem\n{index}"));
        }
        log.note("only in the file");
        assert_eq!(log.recent().len(), KEEP);
        assert_eq!(log.recent()[0]["message"], "problem\n24");
        let text = fs::read_to_string(folder.join("flowstate.log")).unwrap();
        assert_eq!(text.lines().count(), 26);
        assert!(text.ends_with("only in the file\n"));
    }
}
