//! `config.json`: the same file, format and version as every Flowstate before
//! this one, so nobody has to set anything up again.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::{files, hotkey};

pub const VERSION: i64 = 2;
pub const LANGUAGES: [&str; 3] = ["en", "de", "el"];
pub const THEMES: [&str; 3] = ["system", "light", "dark"];

pub fn defaults() -> Value {
    json!({
        "version": VERSION,
        "hotkey": { "chord": ["Ctrl", "Meta"] },
        "audio": { "deviceId": null },
        "asr": { "languages": LANGUAGES, "unloadAfterMinutes": 15 },
        "llm": {
            "provider": "deepseek",
            "apiKey": "",
            // Empty means "use the provider's own default". Only the custom
            // provider needs both filled in.
            "baseUrl": "",
            "model": "",
            "enabled": true,
            "timeoutMs": 2500,
            "skipUnderWords": 4,
            "removeFillers": true,
        },
        "ui": {
            "theme": "system",
            "windowBounds": null,
            // One-time hints that were already shown, so they never repeat.
            "notices": { "rawTranscript": false },
        },
        "onboarding": { "completed": false },
        "system": { "autostart": true, "startMinimised": true },
        "history": { "retentionDays": 0 },
    })
}

/// Lays `patch` over `base`. Objects are merged, everything else is replaced.
fn merge(base: &mut Value, patch: &Value) {
    match (base, patch) {
        (Value::Object(base), Value::Object(patch)) => {
            for (key, value) in patch {
                merge(base.entry(key).or_insert(Value::Null), value);
            }
        }
        (base, patch) => *base = patch.clone(),
    }
}

pub fn migrate(input: &Value) -> Result<Value, String> {
    let object = input.as_object().ok_or("Flowstate config must contain a JSON object.")?;
    let version = match object.get("version") {
        None => 0,
        Some(value) => value
            .as_i64()
            .filter(|version| *version >= 0)
            .ok_or("Flowstate config has an invalid version.")?,
    };
    if version > VERSION {
        return Err(format!(
            "Flowstate config version {version} is newer than supported version {VERSION}."
        ));
    }
    let mut config = defaults();
    merge(&mut config, input);
    if version < 2 {
        // Anyone who already has a config file has been using the app, so the
        // first-run setup is marked done instead of being shown to them.
        config["onboarding"] = json!({ "completed": true });
    }
    config["version"] = json!(VERSION);
    Ok(config)
}

pub struct Config {
    path: PathBuf,
    value: Value,
}

impl Config {
    pub fn load(directory: &Path) -> Result<Self, String> {
        let path = directory.join("config.json");
        let stored = files::read_json(&path)?;
        let value = migrate(stored.as_ref().unwrap_or(&defaults()))?;
        if stored.as_ref() != Some(&value) {
            files::write_json(&path, &value)?;
        }
        Ok(Self { path, value })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn get(&self) -> &Value {
        &self.value
    }

    /// Nothing changes in memory when it cannot be saved.
    pub fn update(&mut self, patch: &Value) -> Result<&Value, String> {
        let mut next = self.value.clone();
        merge(&mut next, patch);
        let next = migrate(&next)?;
        files::write_json(&self.path, &next)?;
        self.value = next;
        Ok(&self.value)
    }

    pub fn chord(&self) -> Vec<String> {
        strings(&self.value["hotkey"]["chord"])
    }

    pub fn languages(&self) -> Vec<String> {
        strings(&self.value["asr"]["languages"])
    }

    pub fn device(&self) -> Option<String> {
        self.value["audio"]["deviceId"].as_str().map(Into::into)
    }

    pub fn flag(&self, section: &str, name: &str) -> bool {
        self.value[section][name] == true
    }

    pub fn number(&self, section: &str, name: &str) -> i64 {
        self.value[section][name].as_i64().unwrap_or(0)
    }
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.as_str().map(Into::into))
        .collect()
}

/// What the window may see: everything but the API key.
pub fn public(config: &Value) -> Value {
    let mut shown = config.clone();
    if let Some(llm) = shown["llm"].as_object_mut() {
        let key = llm.shift_remove("apiKey");
        let configured = key.is_some_and(|key| key.as_str().is_some_and(|key| !key.trim().is_empty()));
        llm.insert("apiKeyConfigured".into(), json!(configured));
    }
    shown
}

type Section<'a> = &'a Map<String, Value>;

fn section<'a>(value: &'a Value, label: &str, known: &[&str]) -> Result<Section<'a>, String> {
    let object = value.as_object().ok_or(format!("{label} must be an object."))?;
    match object.keys().find(|key| !known.contains(&key.as_str())) {
        Some(key) => Err(format!("{label} contains unsupported key \"{key}\".")),
        None => Ok(object),
    }
}

fn boolean(value: &Value, label: &str) -> Result<Value, String> {
    value.as_bool().map(Value::from).ok_or(format!("{label} must be a boolean."))
}

fn integer(value: &Value, label: &str, from: i64, to: i64) -> Result<Value, String> {
    value
        .as_i64()
        .filter(|number| (from..=to).contains(number))
        .map(Value::from)
        .ok_or(format!("{label} must be an integer from {from} to {to}."))
}

fn text<'a>(value: &'a Value, label: &str, longest: usize) -> Result<&'a str, String> {
    value
        .as_str()
        .filter(|text| text.chars().count() <= longest)
        .ok_or(format!("{label} must be a string of at most {longest} characters."))
}

/// Checks a change the window asks for. The window is never trusted, and it
/// may not touch everything: where the window opens is not its business.
pub fn validate(patch: &Value) -> Result<Value, String> {
    let patch = section(
        patch,
        "Config patch",
        &["hotkey", "audio", "asr", "llm", "ui", "system", "history", "onboarding"],
    )?;
    let mut result = json!({});
    for (name, value) in patch {
        let known: &[&str] = match name.as_str() {
            "hotkey" => &["chord"],
            "audio" => &["deviceId"],
            "asr" => &["languages", "unloadAfterMinutes"],
            "llm" => &[
                "provider",
                "apiKey",
                "baseUrl",
                "model",
                "enabled",
                "timeoutMs",
                "skipUnderWords",
                "removeFillers",
            ],
            "ui" => &["theme"],
            "system" => &["autostart", "startMinimised"],
            "history" => &["retentionDays"],
            _ => &["completed"],
        };
        for (key, value) in section(value, name, known)? {
            let label = format!("{name}.{key}");
            result[name][key] = match label.as_str() {
                "hotkey.chord" => {
                    let chord: Vec<String> = serde_json::from_value(value.clone())
                        .map_err(|_| "A shortcut must be a list of keys.")?;
                    json!(hotkey::validate(&chord)?)
                }
                "audio.deviceId" if value.is_null() => Value::Null,
                "audio.deviceId" => match text(value, &label, 1024)?.trim() {
                    "" => return Err(format!("{label} cannot be empty.")),
                    id => json!(id),
                },
                "asr.languages" => {
                    let chosen = strings(value);
                    let valid = !chosen.is_empty()
                        && value.as_array().map(Vec::len) == Some(chosen.len())
                        && chosen.iter().enumerate().all(|(at, language)| {
                            LANGUAGES.contains(&language.as_str()) && !chosen[..at].contains(language)
                        });
                    if !valid {
                        return Err("asr.languages must contain unique supported language codes.".into());
                    }
                    json!(chosen)
                }
                "asr.unloadAfterMinutes" => integer(value, &label, 0, 1440)?,
                "llm.provider" => {
                    let id = text(value, &label, 64)?;
                    let valid = id.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
                        && id
                            .chars()
                            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
                    if !valid {
                        return Err("llm.provider must be a lowercase provider identifier.".into());
                    }
                    json!(id)
                }
                "llm.apiKey" => json!(text(value, &label, 4096)?),
                "llm.baseUrl" => {
                    let url = text(value, &label, 512)?.trim();
                    let lower = url.to_lowercase();
                    let rest = lower.strip_prefix("https://").or(lower.strip_prefix("http://"));
                    let valid =
                        rest.is_some_and(|rest| !rest.is_empty() && !rest.contains(char::is_whitespace));
                    if !url.is_empty() && !valid {
                        return Err("llm.baseUrl must start with http:// or https://.".into());
                    }
                    json!(url)
                }
                "llm.model" => json!(text(value, &label, 128)?.trim()),
                "llm.timeoutMs" => integer(value, &label, 100, 10_000)?,
                "llm.skipUnderWords" => integer(value, &label, 0, 100)?,
                "ui.theme" => match value.as_str() {
                    Some(theme) if THEMES.contains(&theme) => json!(theme),
                    _ => return Err("ui.theme must be system, light, or dark.".into()),
                },
                "history.retentionDays" => integer(value, &label, 0, 36_500)?,
                _ => boolean(value, &label)?,
            };
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn starts_with_defaults_and_writes_them() {
        let folder = files::test_folder();
        let config = Config::load(&folder).unwrap();
        assert_eq!(config.get()["onboarding"]["completed"], false);
        assert_eq!(files::read_json(&folder.join("config.json")).unwrap().unwrap(), defaults());
    }

    #[test]
    fn keeps_what_an_earlier_version_saved() {
        let folder = files::test_folder();
        let old = json!({
            "version": 1,
            "hotkey": { "chord": ["Alt", "Space"] },
            "llm": { "apiKey": "secret" },
            "somethingNew": 5,
        });
        fs::write(folder.join("config.json"), old.to_string()).unwrap();
        let mut config = Config::load(&folder).unwrap();
        assert_eq!(config.chord(), ["Alt", "Space"]);
        assert_eq!(config.get()["llm"]["apiKey"], "secret");
        assert_eq!(config.get()["llm"]["timeoutMs"], 2500);
        assert_eq!(config.get()["onboarding"]["completed"], true);
        assert_eq!(config.get()["somethingNew"], 5);

        config.update(&json!({ "ui": { "theme": "dark" }, "audio": { "deviceId": "x" } })).unwrap();
        let again = Config::load(&folder).unwrap();
        assert_eq!(again.get(), config.get());
        assert_eq!(again.device().as_deref(), Some("x"));
    }

    #[test]
    fn refuses_damaged_or_newer_files() {
        let folder = files::test_folder();
        fs::write(folder.join("config.json"), "{ nope").unwrap();
        assert!(Config::load(&folder).is_err());
        assert_eq!(fs::read_to_string(folder.join("config.json")).unwrap(), "{ nope");
        assert!(migrate(&json!({ "version": 3 })).is_err());
        assert!(migrate(&json!([])).is_err());
    }

    #[test]
    fn never_shows_the_key() {
        let mut config = defaults();
        config["llm"]["apiKey"] = json!("secret");
        let shown = public(&config);
        assert!(!shown.to_string().contains("secret"));
        assert_eq!(shown["llm"]["apiKeyConfigured"], true);
        assert_eq!(public(&defaults())["llm"]["apiKeyConfigured"], false);
    }

    #[test]
    fn checks_every_change() {
        let good = json!({
            "asr": { "languages": ["de"] },
            "llm": { "baseUrl": " https://x.y/v1 ", "provider": "groq" },
            "hotkey": { "chord": ["win", "ctrl"] },
        });
        let checked = validate(&good).unwrap();
        assert_eq!(checked["llm"]["baseUrl"], "https://x.y/v1");
        assert_eq!(checked["hotkey"]["chord"], json!(["Meta", "Ctrl"]));
        for bad in [
            json!({ "version": 9 }),
            json!({ "ui": { "windowBounds": {} } }),
            json!({ "ui": { "theme": "pink" } }),
            json!({ "asr": { "languages": ["en", "en"] } }),
            json!({ "asr": { "languages": ["en", 5] } }),
            json!({ "asr": { "unloadAfterMinutes": 1.5 } }),
            json!({ "llm": { "baseUrl": "ftp://x" } }),
            json!({ "llm": { "enabled": "yes" } }),
            json!({ "hotkey": { "chord": ["Meta", "L"] } }),
            json!({ "history": { "retentionDays": -1 } }),
            json!([]),
        ] {
            assert!(validate(&bad).is_err(), "{bad}");
        }
    }
}
