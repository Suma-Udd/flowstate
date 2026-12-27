//! The one document of the Scratchpad: `scratchpad.json`.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::{files, time};

const LONGEST: usize = 2_000_000;

pub struct Scratchpad {
    path: PathBuf,
    text: String,
    updated_at: Option<String>,
}

impl Scratchpad {
    pub fn load(directory: &Path) -> Self {
        let path = directory.join("scratchpad.json");
        let stored = files::read_json(&path).unwrap_or_else(|_| {
            // A damaged file must not stop the app. It is put aside, so the
            // draft can still be recovered by hand.
            let _ = fs::rename(&path, directory.join("scratchpad.json.corrupt"));
            None
        });
        let read = |name: &str| stored.as_ref().and_then(|file| file[name].as_str()).map(Into::into);
        Self {
            path,
            text: read("text").unwrap_or_default(),
            updated_at: read("updatedAt"),
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn view(&self) -> Value {
        json!({ "text": self.text, "updatedAt": self.updated_at })
    }

    pub fn set(&mut self, text: &str) -> Result<Value, String> {
        if text.len() > LONGEST {
            return Err(format!("Scratchpad text must be {LONGEST} characters or fewer."));
        }
        let now = time::iso(time::now_ms());
        files::write_json(&self.path, &json!({ "version": 1, "text": text, "updatedAt": now }))?;
        self.text = text.into();
        self.updated_at = Some(now.clone());
        Ok(json!({ "updatedAt": now }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_text_and_puts_a_damaged_file_aside() {
        let folder = files::test_folder();
        Scratchpad::load(&folder).set("Grüße").unwrap();
        assert_eq!(Scratchpad::load(&folder).text(), "Grüße");
        fs::write(folder.join("scratchpad.json"), "{ broken").unwrap();
        assert_eq!(Scratchpad::load(&folder).text(), "");
        assert!(folder.join("scratchpad.json.corrupt").exists());
    }
}
