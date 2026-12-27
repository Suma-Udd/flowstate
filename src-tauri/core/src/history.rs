//! Every dictation, in a SQLite database that never leaves the PC. The file
//! and its layout are the ones the earlier versions made.

use std::path::Path;

use rusqlite::types::Value as Sql;
use rusqlite::{named_params, params_from_iter, Connection, OptionalExtension, Row};
use serde_json::{json, Value};

use crate::providers::Usage;
use crate::words::fold;
use crate::{apps, insights, time, words};

const DAY_MS: i64 = 86_400_000;
const LONGEST_QUERY: usize = 500;
const MOST_TERMS: usize = 16;
const MOST_RESULTS: i64 = 10_000;

/// Never edit a shipped step, somebody's database has already run it. Add a
/// new one instead.
const MIGRATIONS: [(&str, &str); 2] = [
    (
        "dictations-and-fts",
        "
        CREATE TABLE dictations (
          seq INTEGER PRIMARY KEY,
          id TEXT NOT NULL UNIQUE,
          created_at INTEGER NOT NULL,
          raw_text TEXT NOT NULL,
          snippet_text TEXT,
          llm_text TEXT,
          dictionary_text TEXT,
          final_text TEXT NOT NULL,
          cleaned_text TEXT NOT NULL,
          raw_search TEXT NOT NULL,
          cleaned_search TEXT NOT NULL,
          language TEXT,
          app_exe TEXT,
          window_title TEXT,
          duration_ms INTEGER,
          word_count INTEGER NOT NULL,
          wpm REAL,
          vad_ms REAL,
          asr_ms REAL,
          llm_ms REAL,
          inject_ms REAL,
          total_ms REAL,
          llm_input_tokens INTEGER,
          llm_output_tokens INTEGER,
          llm_tokens INTEGER,
          llm_provider TEXT,
          llm_model TEXT,
          cleanup_applied INTEGER NOT NULL CHECK (cleanup_applied IN (0, 1)),
          cleanup_reason TEXT,
          paste_status TEXT NOT NULL DEFAULT 'pending'
            CHECK (paste_status IN ('pending', 'pasted', 'failed')),
          paste_code TEXT
        );
        CREATE INDEX dictations_created_at ON dictations (created_at);
        CREATE INDEX dictations_language ON dictations (language, created_at);
        CREATE INDEX dictations_app ON dictations (app_exe, created_at);
        CREATE VIRTUAL TABLE dictations_fts USING fts5(
          raw_search,
          cleaned_search,
          content = 'dictations',
          content_rowid = 'seq',
          tokenize = 'unicode61 remove_diacritics 2'
        );
        CREATE TRIGGER dictations_fts_insert AFTER INSERT ON dictations BEGIN
          INSERT INTO dictations_fts (rowid, raw_search, cleaned_search)
          VALUES (new.seq, new.raw_search, new.cleaned_search);
        END;
        CREATE TRIGGER dictations_fts_delete AFTER DELETE ON dictations BEGIN
          INSERT INTO dictations_fts (dictations_fts, rowid, raw_search, cleaned_search)
          VALUES ('delete', old.seq, old.raw_search, old.cleaned_search);
        END;
        CREATE TRIGGER dictations_fts_update
        AFTER UPDATE OF raw_search, cleaned_search ON dictations BEGIN
          INSERT INTO dictations_fts (dictations_fts, rowid, raw_search, cleaned_search)
          VALUES ('delete', old.seq, old.raw_search, old.cleaned_search);
          INSERT INTO dictations_fts (rowid, raw_search, cleaned_search)
          VALUES (new.seq, new.raw_search, new.cleaned_search);
        END;",
    ),
    (
        "fix-counts",
        "
        ALTER TABLE dictations ADD COLUMN words_changed INTEGER NOT NULL DEFAULT 0;
        ALTER TABLE dictations ADD COLUMN dict_corrections INTEGER NOT NULL DEFAULT 0;",
    ),
];

/// One dictation, with its text after every stage.
#[derive(Default)]
pub struct Entry {
    pub id: String,
    pub created_at: i64,
    pub raw: String,
    pub snippets: String,
    pub llm: String,
    pub dictionary: String,
    /// "" when it is not known.
    pub language: String,
    pub exe: Option<String>,
    pub title: Option<String>,
    pub duration_ms: i64,
    pub vad_ms: f64,
    pub asr_ms: f64,
    pub llm_ms: f64,
    pub usage: Usage,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub cleanup_applied: bool,
    pub cleanup_reason: String,
}

#[derive(Default)]
pub struct Filters {
    pub language: Option<String>,
    pub app: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

pub struct History {
    db: Connection,
    retention_days: i64,
    last_retention: i64,
}

/// The index folds Latin accents itself but leaves Greek ones, so the text is
/// folded before it is indexed.
fn fold_for_search(text: &str) -> String {
    fold(text).replace('ß', "ss").replace('ς', "σ")
}

/// Every word is quoted, so nothing typed can be search syntax, and matches
/// words that start with it.
fn match_expression(query: &str) -> Option<String> {
    let folded = fold_for_search(query);
    let terms: Vec<String> = words::tokens(&folded)
        .into_iter()
        .take(MOST_TERMS)
        .map(|term| format!("\"{term}\"*"))
        .collect();
    (!terms.is_empty()).then(|| terms.join(" "))
}

fn text(error: rusqlite::Error) -> String {
    format!("The history could not be used: {error}")
}

fn migrate(db: &mut Connection) -> rusqlite::Result<Result<(), String>> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_version (
          version INTEGER PRIMARY KEY,
          name TEXT NOT NULL,
          applied_at INTEGER NOT NULL
        )",
    )?;
    let from: usize = db.query_row("SELECT COALESCE(MAX(version), 0) FROM schema_version", [], |row| row.get(0))?;
    if from > MIGRATIONS.len() {
        return Ok(Err("The history was made by a newer version of Flowstate.".into()));
    }
    for (index, (name, sql)) in MIGRATIONS.iter().enumerate().skip(from) {
        let step = db.transaction()?;
        step.execute_batch(sql)?;
        if *name == "fix-counts" {
            count_old_fixes(&step)?;
        }
        step.execute(
            "INSERT INTO schema_version (version, name, applied_at) VALUES (?, ?, ?)",
            (index + 1, name, time::now_ms()),
        )?;
        step.commit()?;
    }
    Ok(Ok(()))
}

fn count_old_fixes(db: &Connection) -> rusqlite::Result<()> {
    let mut rows = db.prepare(
        "SELECT seq, raw_text, snippet_text, llm_text, dictionary_text, cleaned_text FROM dictations",
    )?;
    let mut update = db.prepare("UPDATE dictations SET words_changed = ?, dict_corrections = ? WHERE seq = ?")?;
    let mut rows = rows.query([])?;
    while let Some(row) = rows.next()? {
        let raw: String = row.get(1)?;
        let snippets: Option<String> = row.get(2)?;
        let llm: Option<String> = row.get(3)?;
        let dictionary: Option<String> = row.get(4)?;
        let cleaned: String = row.get(5)?;
        let base = snippets.as_deref().unwrap_or(&raw);
        let corrected = dictionary.map_or(0, |after| {
            insights::words_changed(llm.as_deref().unwrap_or(base), &after)
        });
        update.execute((insights::words_changed(base, &cleaned), corrected, row.get::<_, i64>(0)?))?;
    }
    Ok(())
}

fn entry(row: &Row) -> rusqlite::Result<Value> {
    let get = |name: &str| -> rusqlite::Result<Value> {
        Ok(match row.get::<_, Sql>(name)? {
            Sql::Integer(number) => json!(number),
            Sql::Real(number) => json!(number),
            Sql::Text(text) => json!(text),
            _ => Value::Null,
        })
    };
    let exe: Option<String> = row.get("app_exe")?;
    Ok(json!({
        "id": get("id")?,
        "at": time::iso(row.get("created_at")?),
        "app": { "exe": exe, "label": exe.as_deref().filter(|exe| !exe.is_empty()).map(apps::label) },
        "windowTitle": get("window_title")?,
        "lang": get("language")?,
        "words": get("word_count")?,
        "durationMs": get("duration_ms")?,
        "wpm": get("wpm")?,
        "vadMs": get("vad_ms")?,
        "asrMs": get("asr_ms")?,
        "llmMs": get("llm_ms")?,
        "injectMs": get("inject_ms")?,
        "totalMs": get("total_ms")?,
        "llmTokens": get("llm_tokens")?,
        "llmInputTokens": get("llm_input_tokens")?,
        "llmOutputTokens": get("llm_output_tokens")?,
        "llmProvider": get("llm_provider")?,
        "llmModel": get("llm_model")?,
        "cleanupApplied": row.get::<_, i64>("cleanup_applied")? == 1,
        "cleanupReason": get("cleanup_reason")?,
        "pasteStatus": get("paste_status")?,
        "pasteCode": get("paste_code")?,
        "raw": get("raw_text")?,
        "cleaned": get("cleaned_text")?,
        "text": get("final_text")?,
        "stages": {
            "raw": get("raw_text")?,
            "snippets": get("snippet_text")?,
            "llm": get("llm_text")?,
            "dictionary": get("dictionary_text")?,
            "final": get("final_text")?,
        },
    }))
}

impl History {
    pub fn open(file: &Path, retention_days: i64) -> Result<Self, String> {
        if let Some(directory) = file.parent() {
            std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
        }
        let mut db = Connection::open(file).map_err(text)?;
        // Moving the write-ahead log into the database can wait for the disk,
        // so it happens after the paste (see `outcome`), never before it.
        db.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA busy_timeout = 2000;
             PRAGMA wal_autocheckpoint = 0;",
        )
        .map_err(text)?;
        migrate(&mut db).map_err(text)??;
        let mut history = Self {
            db,
            retention_days,
            last_retention: 0,
        };
        let _ = history.apply_retention();
        Ok(history)
    }

    /// Called before the paste, so a paste that fails never loses the words.
    pub fn add(&self, entry: &Entry) -> Result<(), String> {
        let count = words::count(&entry.dictionary) as i64;
        let minutes = entry.duration_ms as f64 / 60_000.0;
        let wpm = (count > 0 && minutes > 0.0).then(|| (count as f64 / minutes * 10.0).round() / 10.0);
        self.db
            .prepare_cached(
                "INSERT INTO dictations (
                  id, created_at, raw_text, snippet_text, llm_text, dictionary_text, final_text, cleaned_text,
                  raw_search, cleaned_search, language, app_exe, window_title, duration_ms, word_count, wpm,
                  vad_ms, asr_ms, llm_ms, llm_input_tokens, llm_output_tokens, llm_tokens, llm_provider,
                  llm_model, cleanup_applied, cleanup_reason, words_changed, dict_corrections
                ) VALUES (
                  :id, :created_at, :raw, :snippets, :llm, :dictionary, :dictionary, :dictionary,
                  :raw_search, :cleaned_search, :language, :exe, :title, :duration, :count, :wpm,
                  :vad, :asr, :llm_ms, :input, :output, :total, :provider,
                  :model, :applied, :reason, :changed, :corrected
                ) ON CONFLICT (id) DO NOTHING",
            )
            .and_then(|mut insert| {
                insert.execute(named_params! {
                    ":id": entry.id,
                    ":created_at": entry.created_at,
                    ":raw": entry.raw,
                    ":snippets": entry.snippets,
                    ":llm": entry.llm,
                    ":dictionary": entry.dictionary,
                    ":raw_search": fold_for_search(&entry.raw),
                    ":cleaned_search": fold_for_search(&entry.dictionary),
                    ":language": entry.language,
                    ":exe": entry.exe,
                    ":title": entry.title,
                    ":duration": entry.duration_ms,
                    ":count": count,
                    ":wpm": wpm,
                    ":vad": entry.vad_ms,
                    ":asr": entry.asr_ms,
                    ":llm_ms": entry.llm_ms,
                    ":input": entry.usage.input as i64,
                    ":output": entry.usage.output as i64,
                    ":total": entry.usage.total as i64,
                    ":provider": entry.provider,
                    ":model": entry.model,
                    ":applied": entry.cleanup_applied,
                    ":reason": entry.cleanup_reason,
                    ":changed": insights::words_changed(&entry.snippets, &entry.dictionary),
                    ":corrected": insights::words_changed(&entry.llm, &entry.dictionary),
                })
            })
            .map(|_| ())
            .map_err(text)
    }

    /// Whether the text landed, and why not. Also the moment for the slower
    /// housekeeping, because the text is already where it belongs.
    pub fn outcome(&mut self, id: &str, code: Option<&str>, ok: bool, inject_ms: f64, total_ms: f64) -> Result<(), String> {
        self.db
            .execute(
                "UPDATE dictations SET paste_status = ?, paste_code = ?, inject_ms = ?, total_ms = ? WHERE id = ?",
                (if ok { "pasted" } else { "failed" }, code, inject_ms, total_ms, id),
            )
            .map_err(text)?;
        let _ = self.checkpoint("PASSIVE");
        if time::now_ms() - self.last_retention >= DAY_MS {
            self.apply_retention()?;
        }
        Ok(())
    }

    fn checkpoint(&self, kind: &str) -> rusqlite::Result<()> {
        self.db.query_row(&format!("PRAGMA wal_checkpoint({kind})"), [], |_| Ok(()))
    }

    pub fn recent(&self, count: i64) -> Result<Vec<Value>, String> {
        self.search(
            "",
            &Filters {
                limit: Some(count),
                ..Filters::default()
            },
        )
    }

    /// Newest first. An empty query lists everything the filters allow.
    pub fn search(&self, query: &str, filters: &Filters) -> Result<Vec<Value>, String> {
        if query.chars().count() > LONGEST_QUERY {
            return Err("That search is too long.".into());
        }
        let mut sql = String::from("SELECT * FROM dictations WHERE 1");
        let mut values: Vec<Sql> = Vec::new();
        if let Some(expression) = match_expression(query) {
            sql.push_str(" AND seq IN (SELECT rowid FROM dictations_fts WHERE dictations_fts MATCH ?)");
            values.push(expression.into());
        }
        if let Some(language) = &filters.language {
            sql.push_str(" AND language = ?");
            values.push(language.clone().into());
        }
        if let Some(app) = &filters.app {
            sql.push_str(" AND app_exe = ? COLLATE NOCASE");
            values.push(app.clone().into());
        }
        sql.push_str(" ORDER BY created_at DESC, seq DESC LIMIT ? OFFSET ?");
        values.push(filters.limit.unwrap_or(50).clamp(0, MOST_RESULTS).into());
        values.push(filters.offset.unwrap_or(0).max(0).into());
        self.db
            .prepare(&sql)
            .and_then(|mut found| found.query_map(params_from_iter(values), entry)?.collect())
            .map_err(text)
    }

    /// Only the languages and apps that are really in there.
    pub fn facets(&self) -> Result<Value, String> {
        let read = || -> rusqlite::Result<Value> {
            let total: i64 = self.db.query_row("SELECT COUNT(*) FROM dictations", [], |row| row.get(0))?;
            let languages: Vec<String> = self
                .db
                .prepare("SELECT DISTINCT language FROM dictations WHERE language IS NOT NULL ORDER BY language")?
                .query_map([], |row| row.get(0))?
                .collect::<Result<_, _>>()?;
            let found: Vec<String> = self
                .db
                .prepare(
                    "SELECT app_exe FROM dictations WHERE app_exe IS NOT NULL
                     GROUP BY app_exe COLLATE NOCASE ORDER BY COUNT(*) DESC",
                )?
                .query_map([], |row| row.get(0))?
                .collect::<Result<_, _>>()?;
            let apps: Vec<Value> = found
                .iter()
                .map(|exe| json!({ "exe": exe, "label": apps::label(exe) }))
                .collect();
            Ok(json!({ "total": total, "languages": languages, "apps": apps }))
        };
        read().map_err(text)
    }

    pub fn get(&self, id: &str) -> Result<Option<Value>, String> {
        self.db
            .query_row("SELECT * FROM dictations WHERE id = ?", [id], entry)
            .optional()
            .map_err(text)
    }

    pub fn delete(&self, id: &str) -> Result<bool, String> {
        self.db
            .execute("DELETE FROM dictations WHERE id = ?", [id])
            .map(|removed| removed > 0)
            .map_err(text)
    }

    pub fn clear(&self) -> Result<usize, String> {
        let clear = || {
            let removed = self.db.execute("DELETE FROM dictations", [])?;
            self.db
                .execute("INSERT INTO dictations_fts (dictations_fts) VALUES ('rebuild')", [])?;
            self.compact()?;
            Ok(removed)
        };
        clear().map_err(text)
    }

    /// Also makes sure deleted words don't stay behind in the file.
    fn compact(&self) -> rusqlite::Result<()> {
        self.checkpoint("TRUNCATE")?;
        self.db.execute_batch("VACUUM")?;
        self.checkpoint("TRUNCATE")
    }

    /// 0 days keeps everything.
    pub fn set_retention(&mut self, days: i64) -> Result<(), String> {
        self.retention_days = days;
        self.apply_retention()
    }

    fn apply_retention(&mut self) -> Result<(), String> {
        self.last_retention = time::now_ms();
        if self.retention_days <= 0 {
            return Ok(());
        }
        let limit = time::now_ms() - self.retention_days * DAY_MS;
        self.db
            .execute("DELETE FROM dictations WHERE created_at < ?", [limit])
            .and_then(|removed| if removed > 0 { self.compact() } else { Ok(()) })
            .map_err(text)
    }

    pub fn summary(&self, period: &str) -> Result<Value, String> {
        let period = insights::period(period)?;
        insights::summary(&self.db, period).map_err(text)
    }

    pub fn by_app(&self, period: &str) -> Result<Value, String> {
        let period = insights::period(period)?;
        insights::by_app(&self.db, period).map_err(text)
    }

    pub fn by_language(&self, period: &str) -> Result<Value, String> {
        let period = insights::period(period)?;
        insights::by_language(&self.db, period).map_err(text)
    }

    pub fn streak(&self) -> Result<Value, String> {
        insights::streak(&self.db).map_err(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::test_folder;

    fn said(id: &str, words: &str, language: &str, exe: &str, created_at: i64) -> Entry {
        Entry {
            id: id.into(),
            created_at,
            raw: words.into(),
            snippets: words.into(),
            llm: words.into(),
            dictionary: words.into(),
            language: language.into(),
            exe: Some(exe.into()),
            duration_ms: 6000,
            ..Entry::default()
        }
    }

    fn filled() -> History {
        let history = History::open(&test_folder().join("flowstate.db"), 0).unwrap();
        let now = time::now_ms();
        history.add(&said("1", "Guten Morgen aus München", "de", "Code.exe", now - 3000)).unwrap();
        history.add(&said("2", "Καλημέρα Ελλάς", "el", "chrome.exe", now - 2000)).unwrap();
        history.add(&said("3", "Good morning, great street", "en", "code.exe", now - 1000)).unwrap();
        history
    }

    fn ids(found: Vec<Value>) -> String {
        found.iter().map(|entry| entry["id"].as_str().unwrap()).collect()
    }

    #[test]
    fn searches_without_accents_and_by_start_of_word() {
        let history = filled();
        let find = |query: &str| ids(history.search(query, &Filters::default()).unwrap());
        assert_eq!(find(""), "321");
        assert_eq!(find("munch"), "1");
        assert_eq!(find("καλημερα ελλας"), "2");
        assert_eq!(find("morgen"), "1");
        assert_eq!(find("mor"), "31");
        assert_eq!(find("\" OR *"), "");
        assert_eq!(find("-- ("), "321");
        assert!(history.search(&"a".repeat(501), &Filters::default()).is_err());
    }

    #[test]
    fn filters_and_lists_what_exists() {
        let history = filled();
        let apps = Filters { app: Some("CODE.EXE".into()), ..Filters::default() };
        assert_eq!(ids(history.search("", &apps).unwrap()), "31");
        let german = Filters { language: Some("de".into()), ..Filters::default() };
        assert_eq!(ids(history.search("", &german).unwrap()), "1");
        let page = Filters { limit: Some(1), offset: Some(1), ..Filters::default() };
        assert_eq!(ids(history.search("", &page).unwrap()), "2");
        let facets = history.facets().unwrap();
        assert_eq!(facets["total"], 3);
        assert_eq!(facets["languages"], json!(["de", "el", "en"]));
        assert_eq!(facets["apps"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn remembers_how_the_paste_went() {
        let mut history = filled();
        history.outcome("3", Some("target-not-foreground"), false, 4.5, 900.0).unwrap();
        let entry = history.get("3").unwrap().unwrap();
        assert_eq!(entry["pasteStatus"], "failed");
        assert_eq!(entry["pasteCode"], "target-not-foreground");
        assert_eq!(entry["wpm"], 40.0);
        assert_eq!(entry["app"], json!({ "exe": "code.exe", "label": "code" }));
        assert!(history.delete("3").unwrap());
        assert!(!history.delete("3").unwrap());
        assert_eq!(history.search("street", &Filters::default()).unwrap().len(), 0);
        assert_eq!(history.clear().unwrap(), 2);
    }

    #[test]
    fn old_rows_expire() {
        let mut history = filled();
        history.add(&said("old", "long ago", "en", "a.exe", time::now_ms() - 40 * DAY_MS)).unwrap();
        history.set_retention(0).unwrap();
        assert_eq!(history.recent(10).unwrap().len(), 4);
        history.set_retention(30).unwrap();
        assert_eq!(history.recent(10).unwrap().len(), 3);
    }

    #[test]
    fn opens_and_upgrades_the_first_layout() {
        let file = test_folder().join("flowstate.db");
        {
            let db = Connection::open(&file).unwrap();
            db.execute_batch(MIGRATIONS[0].1).unwrap();
            db.execute_batch(
                "CREATE TABLE schema_version (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL);
                 INSERT INTO schema_version VALUES (1, 'dictations-and-fts', 0);
                 INSERT INTO dictations (id, created_at, raw_text, final_text, cleaned_text, raw_search,
                   cleaned_search, word_count, cleanup_applied)
                 VALUES ('x', 5, 'send it now', 'Send it now.', 'Send it now.', 'send it now', 'send it now.', 3, 1);",
            )
            .unwrap();
        }
        let history = History::open(&file, 0).unwrap();
        assert_eq!(history.recent(5).unwrap().len(), 1);
        assert_eq!(history.summary("all").unwrap()["fixes"]["wordsChanged"], 2);
        drop(history);
        Connection::open(&file)
            .unwrap()
            .execute("INSERT INTO schema_version VALUES (9, 'later', 0)", [])
            .unwrap();
        assert!(History::open(&file, 0).is_err());
    }
}
