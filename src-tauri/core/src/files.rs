//! Safe reading and writing of the JSON files in the data folder.

use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::Path;

use serde_json::Value;
use uuid::Uuid;

/// Writes a temporary file and moves it into place, so a crash leaves the old
/// file and never half of the new one.
pub fn write_json(path: &Path, value: &Value) -> Result<(), String> {
    let directory = path.parent().ok_or("The file has no folder.")?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let temporary = directory.join(format!(".{name}.{}.tmp", Uuid::new_v4()));
    let write = || -> std::io::Result<()> {
        fs::create_dir_all(directory)?;
        let mut file = File::create(&temporary)?;
        file.write_all(serde_json::to_string_pretty(value)?.as_bytes())?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)
    };
    write().map_err(|error| {
        let _ = fs::remove_file(&temporary);
        format!("{name} could not be saved: {error}")
    })
}

/// `None` when the file does not exist yet.
pub fn read_json(path: &Path) -> Result<Option<Value>, String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    match fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(text.trim_start_matches('\u{feff}'))
            .map(Some)
            .map_err(|error| format!("{name} is damaged: {error}")),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("{name} could not be read: {error}")),
    }
}

#[cfg(test)]
pub(crate) fn test_folder() -> std::path::PathBuf {
    let folder = std::env::temp_dir().join(format!("flowstate-test-{}", Uuid::new_v4()));
    fs::create_dir_all(&folder).unwrap();
    folder
}
