//! Phrases that expand into longer text: `snippets.json`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{apps, files, time};

const LONGEST_TRIGGER: usize = 200;
const LONGEST_EXPANSION: usize = 4000;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snippet {
    pub id: String,
    pub trigger: String,
    pub expansion: String,
    pub app_scope: Option<String>,
    pub created_at: String,
    pub uses: u64,
    pub last_used: Option<String>,
}

fn field(input: &Value, name: &str, what: &str, longest: usize) -> Result<String, String> {
    let text = input[name].as_str().unwrap_or("").trim();
    if text.is_empty() {
        return Err(format!("A snippet needs {what}."));
    }
    if text.chars().count() > longest {
        return Err(format!("A snippet {name} must be {longest} characters or fewer."));
    }
    Ok(text.into())
}

/// A new snippet from what someone typed, not yet with an id.
fn validate(input: &Value) -> Result<Snippet, String> {
    if !input.is_object() {
        return Err("A snippet must be an object.".into());
    }
    let app_scope = match &input["appScope"] {
        Value::Null => None,
        Value::String(scope) if scope.is_empty() => None,
        Value::String(scope) => Some(apps::executable_name(scope))
            .filter(|scope| scope.ends_with(".exe"))
            .ok_or("appScope must be an executable name ending in \".exe\", or omitted.")?
            .into(),
        _ => return Err("appScope must be a string.".into()),
    };
    Ok(Snippet {
        trigger: field(input, "trigger", "a trigger phrase", LONGEST_TRIGGER)?,
        expansion: field(input, "expansion", "an expansion", LONGEST_EXPANSION)?,
        app_scope,
        created_at: time::today(),
        ..Snippet::default()
    })
}

/// Two snippets may share a phrase when they are for different apps.
fn clash(left: &Snippet, right: &Snippet) -> bool {
    left.app_scope == right.app_scope && left.trigger.to_lowercase() == right.trigger.to_lowercase()
}

fn taken(snippet: &Snippet) -> String {
    format!("\"{}\" already has a snippet in that scope.", snippet.trigger)
}

pub struct Snippets {
    path: PathBuf,
    list: Vec<Snippet>,
}

impl Snippets {
    pub fn load(directory: &Path) -> Result<Self, String> {
        let path = directory.join("snippets.json");
        let mut store = Self { path, list: Vec::new() };
        let Some(stored) = files::read_json(&store.path)? else {
            store.save()?;
            return Ok(store);
        };
        let list = stored["snippets"]
            .as_array()
            .ok_or("Snippets file is corrupt: missing a snippets array.")?;
        for entry in list {
            let mut snippet = validate(entry)?;
            snippet.id = entry["id"]
                .as_str()
                .filter(|id| !id.is_empty())
                .ok_or("Snippets file is corrupt: an entry has no id.")?
                .into();
            if let Some(created) = entry["createdAt"].as_str() {
                snippet.created_at = created.into();
            }
            snippet.uses = entry["uses"].as_u64().unwrap_or(0);
            snippet.last_used = entry["lastUsed"].as_str().map(Into::into);
            store.list.push(snippet);
        }
        Ok(store)
    }

    fn save(&self) -> Result<(), String> {
        files::write_json(&self.path, &self.export())
    }

    /// Changes the list and saves it. A failed save undoes the change.
    fn change<T>(&mut self, edit: impl FnOnce(&mut Vec<Snippet>) -> Result<T, String>) -> Result<T, String> {
        let before = self.list.clone();
        let result = edit(&mut self.list).and_then(|value| {
            if self.list != before {
                self.save()?;
            }
            Ok(value)
        });
        if result.is_err() {
            self.list = before;
        }
        result
    }

    pub fn list(&self) -> &[Snippet] {
        &self.list
    }

    pub fn export(&self) -> Value {
        json!({ "version": 1, "snippets": self.list })
    }

    pub fn view(&self) -> Value {
        json!({ "snippets": self.list, "conflicts": conflicts(&self.list) })
    }

    pub fn add(&mut self, input: &Value) -> Result<(), String> {
        let new = validate(input)?;
        self.change(|list| push(list, new))
    }

    pub fn update(&mut self, id: &str, input: &Value) -> Result<(), String> {
        let new = validate(input)?;
        self.change(|list| {
            if list.iter().any(|other| other.id != id && clash(other, &new)) {
                return Err(taken(&new));
            }
            let entry = list
                .iter_mut()
                .find(|entry| entry.id == id)
                .ok_or("That snippet no longer exists.")?;
            (entry.trigger, entry.expansion, entry.app_scope) = (new.trigger, new.expansion, new.app_scope);
            Ok(())
        })
    }

    pub fn remove(&mut self, id: &str) -> Result<bool, String> {
        self.change(|list| {
            let before = list.len();
            list.retain(|entry| entry.id != id);
            Ok(list.len() != before)
        })
    }

    pub fn record_uses(&mut self, ids: &[String]) -> Result<(), String> {
        self.change(|list| {
            for entry in list {
                let count = ids.iter().filter(|id| **id == entry.id).count() as u64;
                if count > 0 {
                    entry.uses += count;
                    entry.last_used = Some(time::today());
                }
            }
            Ok(())
        })
    }

    /// How many entries were added and how many were skipped.
    pub fn import(&mut self, data: &Value) -> Result<(usize, usize), String> {
        let entries = data
            .as_array()
            .or(data["snippets"].as_array())
            .ok_or("Snippets import data must be an export (an object with a \"snippets\" array) or a bare array.")?;
        self.change(|list| {
            let added = entries
                .iter()
                .filter(|entry| validate(entry).is_ok_and(|new| push(list, new).is_ok()))
                .count();
            Ok((added, entries.len() - added))
        })
    }
}

fn push(list: &mut Vec<Snippet>, new: Snippet) -> Result<(), String> {
    if list.iter().any(|other| clash(other, &new)) {
        return Err(taken(&new));
    }
    list.push(Snippet {
        id: time::new_id(),
        ..new
    });
    Ok(())
}

/// Phrases that start with another phrase. The longest one wins, which is
/// worth telling the user.
fn conflicts(list: &[Snippet]) -> Vec<Value> {
    let mut found = Vec::new();
    for (at, a) in list.iter().enumerate() {
        for b in &list[at + 1..] {
            // Two different apps never compete.
            if a.app_scope.is_some() && b.app_scope.is_some() && a.app_scope != b.app_scope {
                continue;
            }
            let (left, right) = (a.trigger.to_lowercase(), b.trigger.to_lowercase());
            if left.len() == right.len() {
                continue;
            }
            let (short, long) = if left.len() < right.len() { (a, b) } else { (b, a) };
            if !long.trigger.to_lowercase().starts_with(&short.trigger.to_lowercase()) {
                continue;
            }
            found.push(json!({
                "kind": "prefix",
                "triggers": [short.trigger, long.trigger],
                "message": format!(
                    "\"{}\" is a prefix of \"{}\". Longest match wins, so the shorter trigger only fires when the longer one does not.",
                    short.trigger, long.trigger
                ),
            }));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_snippets_per_app() {
        let folder = files::test_folder();
        let mut store = Snippets::load(&folder).unwrap();
        store.add(&json!({ "trigger": "my mail", "expansion": "a@b.c" })).unwrap();
        store.add(&json!({ "trigger": "My mail", "expansion": "x", "appScope": r"C:\x\Code.exe" })).unwrap();
        assert!(store.add(&json!({ "trigger": "MY MAIL", "expansion": "y" })).is_err());
        assert!(store.add(&json!({ "trigger": "a", "expansion": "y", "appScope": "word" })).is_err());
        assert_eq!(store.list()[1].app_scope.as_deref(), Some("code.exe"));

        let id = store.list()[0].id.clone();
        store.record_uses(&[id.clone()]).unwrap();
        let again = Snippets::load(&folder).unwrap();
        assert_eq!(again.list(), store.list());
        assert_eq!(again.list()[0].uses, 1);
        assert!(store.remove(&id).unwrap());
    }

    #[test]
    fn reports_overlapping_phrases() {
        let mut store = Snippets::load(&files::test_folder()).unwrap();
        for (trigger, scope) in [("sign", ""), ("sign off", ""), ("sign off", "code.exe"), ("other", "")] {
            store.add(&json!({ "trigger": trigger, "expansion": "x", "appScope": scope })).unwrap();
        }
        let view = store.view();
        assert_eq!(view["conflicts"].as_array().unwrap().len(), 2);
        assert_eq!(view["conflicts"][0]["triggers"], json!(["sign", "sign off"]));
    }
}
