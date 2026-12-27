//! The words the user wants spelled their way: `dictionary.json`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{config, files, time};

const LONGEST: usize = 200;
const PROMPT_LIMIT: usize = 2000;
const WARN_AT_TERMS: usize = 60;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Term {
    pub id: String,
    pub term: String,
    pub sounds_like: Option<String>,
    pub lang: Option<String>,
    pub added_at: String,
    pub corrections: u64,
}

fn too_long(text: &str) -> bool {
    text.chars().count() > LONGEST
}

fn validate(input: &Value) -> Result<(String, Option<String>, Option<String>), String> {
    if !input.is_object() {
        return Err("A dictionary term must be an object.".into());
    }
    let term = input["term"].as_str().unwrap_or("").trim();
    if term.is_empty() {
        return Err("A dictionary term needs a spelling.".into());
    }
    if too_long(term) {
        return Err(format!("A dictionary term must be {LONGEST} characters or fewer."));
    }
    let sounds_like = match &input["soundsLike"] {
        Value::Null => None,
        Value::String(text) if too_long(text.trim()) => {
            return Err(format!("The \"sounds like\" hint must be {LONGEST} characters or fewer."));
        }
        Value::String(text) => Some(text.trim().to_string()).filter(|text| !text.is_empty()),
        _ => return Err("soundsLike must be a string.".into()),
    };
    let lang = match &input["lang"] {
        Value::Null => None,
        Value::String(lang) if lang.is_empty() => None,
        Value::String(lang) if config::LANGUAGES.contains(&lang.as_str()) => Some(lang.clone()),
        _ => return Err(format!("lang must be one of {}, or omitted.", config::LANGUAGES.join(", "))),
    };
    Ok((term.into(), sounds_like, lang))
}

/// How an entry looks in the cleanup prompt.
pub fn prompt_line(term: &str, sounds_like: Option<&str>) -> String {
    match sounds_like {
        Some(heard) if !heard.is_empty() => format!("- {} (may be heard as {})", json!(term), json!(heard)),
        _ => format!("- {}", json!(term)),
    }
}

pub struct Dictionary {
    path: PathBuf,
    terms: Vec<Term>,
}

impl Dictionary {
    pub fn load(directory: &Path) -> Result<Self, String> {
        let path = directory.join("dictionary.json");
        let mut store = Self { path, terms: Vec::new() };
        let Some(stored) = files::read_json(&store.path)? else {
            store.save()?;
            return Ok(store);
        };
        let list = stored["terms"]
            .as_array()
            .ok_or("Dictionary file is corrupt: missing a terms array.")?;
        for entry in list {
            let (term, sounds_like, lang) = validate(entry)?;
            store.terms.push(Term {
                id: entry["id"]
                    .as_str()
                    .filter(|id| !id.is_empty())
                    .ok_or("Dictionary file is corrupt: a term has no id.")?
                    .into(),
                term,
                sounds_like,
                lang,
                added_at: entry["addedAt"].as_str().map_or_else(time::today, Into::into),
                corrections: entry["corrections"].as_u64().unwrap_or(0),
            });
        }
        Ok(store)
    }

    fn save(&self) -> Result<(), String> {
        files::write_json(&self.path, &self.export())
    }

    /// Changes the list and saves it. A failed save undoes the change.
    fn change<T>(&mut self, edit: impl FnOnce(&mut Vec<Term>) -> Result<T, String>) -> Result<T, String> {
        let before = self.terms.clone();
        let result = edit(&mut self.terms).and_then(|value| {
            if self.terms != before {
                self.save()?;
            }
            Ok(value)
        });
        if result.is_err() {
            self.terms = before;
        }
        result
    }

    pub fn terms(&self) -> &[Term] {
        &self.terms
    }

    pub fn export(&self) -> Value {
        json!({ "version": 1, "terms": self.terms })
    }

    /// The list and how much of the cleanup prompt it takes.
    pub fn view(&self) -> Value {
        let lines: Vec<String> = self
            .terms
            .iter()
            .map(|term| prompt_line(&term.term, term.sounds_like.as_deref()))
            .collect();
        json!({
            "terms": self.terms,
            "promptBudget": {
                "terms": self.terms.len(),
                "chars": lines.join("\n").chars().count(),
                "capChars": PROMPT_LIMIT,
                "warnAtTerms": WARN_AT_TERMS,
            },
        })
    }

    pub fn add(&mut self, input: &Value) -> Result<(), String> {
        let new = validate(input)?;
        self.change(|terms| push(terms, new))
    }

    pub fn update(&mut self, id: &str, input: &Value) -> Result<(), String> {
        let (term, sounds_like, lang) = validate(input)?;
        self.change(|terms| {
            if terms.iter().any(|other| other.id != id && same(&other.term, &term)) {
                return Err(format!("\"{term}\" is already in the dictionary."));
            }
            let entry = terms
                .iter_mut()
                .find(|entry| entry.id == id)
                .ok_or("That dictionary term no longer exists.")?;
            (entry.term, entry.sounds_like, entry.lang) = (term, sounds_like, lang);
            Ok(())
        })
    }

    pub fn remove(&mut self, id: &str) -> Result<bool, String> {
        self.change(|terms| {
            let before = terms.len();
            terms.retain(|entry| entry.id != id);
            Ok(terms.len() != before)
        })
    }

    pub fn record_corrections(&mut self, ids: &[String]) -> Result<(), String> {
        self.change(|terms| {
            for entry in terms {
                entry.corrections += ids.iter().filter(|id| **id == entry.id).count() as u64;
            }
            Ok(())
        })
    }

    /// How many entries were added and how many were skipped.
    pub fn import(&mut self, data: &Value) -> Result<(usize, usize), String> {
        let list = data
            .as_array()
            .or(data["terms"].as_array())
            .ok_or("Dictionary import data must be an export (an object with a \"terms\" array) or a bare array.")?;
        self.change(|terms| {
            let added = list
                .iter()
                .filter(|entry| validate(entry).is_ok_and(|new| push(terms, new).is_ok()))
                .count();
            Ok((added, list.len() - added))
        })
    }
}

fn same(left: &str, right: &str) -> bool {
    left.to_lowercase() == right.to_lowercase()
}

fn push(terms: &mut Vec<Term>, new: (String, Option<String>, Option<String>)) -> Result<(), String> {
    let (term, sounds_like, lang) = new;
    if terms.iter().any(|other| same(&other.term, &term)) {
        return Err(format!("\"{term}\" is already in the dictionary."));
    }
    terms.push(Term {
        id: time::new_id(),
        term,
        sounds_like,
        lang,
        added_at: time::today(),
        corrections: 0,
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_changes_and_removes() {
        let folder = files::test_folder();
        let mut store = Dictionary::load(&folder).unwrap();
        store.add(&json!({ "term": " DeepSeek ", "soundsLike": "deep C", "lang": "" })).unwrap();
        assert!(store.add(&json!({ "term": "deepseek" })).is_err());
        assert!(store.add(&json!({ "term": "  " })).is_err());
        assert!(store.add(&json!({ "term": "x", "lang": "fr" })).is_err());
        let id = store.terms()[0].id.clone();
        store.record_corrections(&[id.clone(), id.clone()]).unwrap();
        store.update(&id, &json!({ "term": "DeepSeek API" })).unwrap();

        let again = Dictionary::load(&folder).unwrap();
        assert_eq!(again.terms(), store.terms());
        assert_eq!(again.terms()[0].corrections, 2);
        assert_eq!(again.terms()[0].sounds_like, None);
        assert!(store.remove(&id).unwrap());
        assert!(!store.remove(&id).unwrap());
        assert!(store.update(&id, &json!({ "term": "x" })).is_err());
    }

    #[test]
    fn imports_what_is_usable() {
        let mut store = Dictionary::load(&files::test_folder()).unwrap();
        let file = json!({ "version": 1, "terms": [{ "term": "A1" }, { "term": "a1" }, { "nope": 1 }, { "term": "B2" }] });
        assert_eq!(store.import(&file).unwrap(), (2, 2));
        assert_eq!(store.import(&json!([{ "term": "C3" }])).unwrap(), (1, 0));
        assert!(store.import(&json!({ "x": 1 })).is_err());
        assert_eq!(store.view()["promptBudget"]["chars"], "- \"A1\"\n- \"B2\"\n- \"C3\"".len());
    }
}
