//! The numbers on the Insights page and Home. All of them are counted from
//! the history, nothing is estimated. A day is a day on the PC's own clock.

use rusqlite::Connection;
use serde_json::{json, Value};

use crate::{apps, words};

const HEATMAP_DAYS: i64 = 90;
const GAUGE_FLOOR: f64 = 200.0;
const GAUGE_STEP: f64 = 50.0;
const MOST_CELLS: usize = 4_000_000;

const DAY: &str = "strftime('%Y-%m-%d', created_at / 1000, 'unixepoch', 'localtime')";

#[derive(Clone, Copy)]
pub struct Period {
    key: &'static str,
    label: &'static str,
    days: Option<i64>,
}

pub fn period(key: &str) -> Result<Period, String> {
    [
        ("today", "Today", Some(1)),
        ("last7", "Last 7 days", Some(7)),
        ("last30", "Last 30 days", Some(30)),
        ("all", "All time", None),
    ]
    .into_iter()
    .find(|(known, ..)| *known == key)
    .map(|(key, label, days)| Period { key, label, days })
    .ok_or_else(|| "That period is not known.".into())
}

/// How many words were replaced, added or removed. The shared start and end
/// are skipped first, so a long dictation with one fix costs almost nothing.
pub fn words_changed(from: &str, to: &str) -> usize {
    let (from, to): (Vec<&str>, Vec<&str>) = (from.split_whitespace().collect(), to.split_whitespace().collect());
    let start = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let (from, to) = (&from[start..], &to[start..]);
    let end = from.iter().rev().zip(to.iter().rev()).take_while(|(a, b)| a == b).count();
    let (from, to) = (&from[..from.len() - end], &to[..to.len() - end]);
    if from.len() * to.len() > MOST_CELLS {
        return from.len().max(to.len());
    }
    words::distance(from, to)
}

fn round1(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

/// The start of a day on the PC's clock, `back` days ago.
fn day_start(db: &Connection, back: i64) -> rusqlite::Result<i64> {
    db.query_row(
        "SELECT CAST(strftime('%s', 'now', 'localtime', 'start of day', ?, 'utc') AS INTEGER) * 1000",
        [format!("-{back} days")],
        |row| row.get(0),
    )
}

fn start(db: &Connection, period: Period) -> rusqlite::Result<i64> {
    period.days.map_or(Ok(0), |days| day_start(db, days - 1))
}

pub fn summary(db: &Connection, period: Period) -> rusqlite::Result<Value> {
    let from = start(db, period)?;
    let totals = |from: i64| -> rusqlite::Result<[i64; 5]> {
        db.query_row(
            "SELECT COUNT(*), COALESCE(SUM(word_count), 0), COALESCE(SUM(words_changed), 0),
                    COALESCE(SUM(dict_corrections), 0), COALESCE(SUM(words_changed > 0), 0)
             FROM dictations WHERE created_at >= ?",
            [from],
            |row| Ok([row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?]),
        )
    };
    let [dictations, words, changed, corrected, touched] = totals(from)?;
    let [all_dictations, all_words, ..] = totals(0)?;
    let speeds: Vec<f64> = db
        .prepare("SELECT wpm FROM dictations WHERE created_at >= ? AND wpm IS NOT NULL ORDER BY wpm")?
        .query_map([from], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    let count = speeds.len();
    let median = (count > 0).then(|| round1((speeds[(count - 1) / 2] + speeds[count / 2]) / 2.0));
    let scale = median.map_or(GAUGE_FLOOR, |speed| {
        (((speed / GAUGE_STEP).floor() + 1.0) * GAUGE_STEP).max(GAUGE_FLOOR)
    });
    Ok(json!({
        "period": { "key": period.key, "label": period.label, "days": period.days },
        "wpm": { "median": median, "percentile": null, "sampleSize": count, "scaleMax": scale as i64 },
        "fixes": { "wordsChanged": changed, "dictionaryCorrections": corrected, "dictationsTouched": touched },
        "words": { "period": words, "allTime": all_words },
        "dictations": { "period": dictations, "allTime": all_dictations },
    }))
}

fn grouped(db: &Connection, sql: &str, from: i64) -> rusqlite::Result<Vec<(Option<String>, i64, f64)>> {
    let rows: Vec<(Option<String>, i64)> = db
        .prepare(sql)?
        .query_map([from], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let total: i64 = rows.iter().map(|(_, count)| count).sum();
    Ok(rows
        .into_iter()
        .map(|(name, count)| (name, count, round1(count as f64 / total as f64 * 100.0)))
        .collect())
}

pub fn by_app(db: &Connection, period: Period) -> rusqlite::Result<Value> {
    let rows = grouped(
        db,
        "SELECT MIN(app_exe) AS exe, COUNT(*) AS n FROM dictations WHERE created_at >= ?
         GROUP BY LOWER(COALESCE(app_exe, '')) ORDER BY n DESC, exe IS NULL, LOWER(exe)",
        start(db, period)?,
    )?;
    Ok(rows
        .into_iter()
        .map(|(exe, count, percent)| {
            let (label, category) = apps::known_app(exe.as_deref());
            json!({ "exe": exe, "label": label, "category": category, "dictations": count, "percent": percent })
        })
        .collect())
}

pub fn by_language(db: &Connection, period: Period) -> rusqlite::Result<Value> {
    let rows = grouped(
        db,
        "SELECT language, COUNT(*) AS n FROM dictations WHERE created_at >= ? AND language IS NOT NULL
         GROUP BY language ORDER BY n DESC, language",
        start(db, period)?,
    )?;
    Ok(rows
        .into_iter()
        .map(|(code, count, percent)| {
            let code = code.unwrap_or_default();
            let label = match code.as_str() {
                "en" => "English",
                "de" => "Deutsch",
                "el" => "Ελληνικά",
                other => other,
            };
            json!({ "code": code, "label": label, "dictations": count, "percent": percent })
        })
        .collect())
}

/// Days in a row with a dictation. Today may still come, so a streak that
/// reached yesterday is alive.
pub fn streak(db: &Connection) -> rusqlite::Result<Value> {
    let runs: Vec<(i64, i64)> = db
        .prepare(&format!(
            "WITH d AS (SELECT DISTINCT {DAY} AS day FROM dictations),
                  g AS (SELECT day, julianday(day) - ROW_NUMBER() OVER (ORDER BY day) AS run FROM d)
             SELECT COUNT(*), CAST(julianday(date('now', 'localtime')) - julianday(MAX(day)) AS INTEGER)
             FROM g GROUP BY run ORDER BY MAX(day)"
        ))?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let longest = runs.iter().map(|(length, _)| *length).max().unwrap_or(0);
    let current = runs
        .last()
        .filter(|(_, days_ago)| (0..=1).contains(days_ago))
        .map_or(0, |(length, _)| *length);
    let days: Vec<(String, i64)> = db
        .prepare(&format!(
            "WITH RECURSIVE back(n) AS (SELECT ?1 UNION ALL SELECT n - 1 FROM back WHERE n > 0),
                  counts AS (SELECT {DAY} AS day, COUNT(*) AS n FROM dictations WHERE created_at >= ?2 GROUP BY day)
             SELECT date('now', 'localtime', '-' || back.n || ' days') AS day, COALESCE(counts.n, 0)
             FROM back LEFT JOIN counts ON counts.day = date('now', 'localtime', '-' || back.n || ' days')
             ORDER BY day"
        ))?
        .query_map([HEATMAP_DAYS - 1, day_start(db, HEATMAP_DAYS - 1)?], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    Ok(json!({
        "current": current,
        "longest": longest,
        "activeDays": days.iter().filter(|(_, count)| *count > 0).count(),
        "windowDays": HEATMAP_DAYS,
        "days": days.iter().map(|(date, count)| json!({ "date": date, "count": count })).collect::<Vec<_>>(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::test_folder;
    use crate::history::{Entry, History};
    use crate::time::now_ms;

    const DAY_MS: i64 = 86_400_000;

    fn history(entries: &[(i64, &str, i64)]) -> History {
        let history = History::open(&test_folder().join("flowstate.db"), 0).unwrap();
        for (index, (days_ago, exe, duration_ms)) in entries.iter().enumerate() {
            history
                .add(&Entry {
                    id: index.to_string(),
                    created_at: now_ms() - days_ago * DAY_MS,
                    raw: "um hello there you".into(),
                    snippets: "um hello there you".into(),
                    llm: "Hello there you".into(),
                    dictionary: "Hello there you".into(),
                    language: "en".into(),
                    exe: (!exe.is_empty()).then(|| exe.to_string()),
                    duration_ms: *duration_ms,
                    ..Entry::default()
                })
                .unwrap();
        }
        history
    }

    #[test]
    fn counts_changed_words() {
        assert_eq!(words_changed("a b c", "a b c"), 0);
        assert_eq!(words_changed("a b c", "a x c"), 1);
        assert_eq!(words_changed("a b c", "a c"), 1);
        assert_eq!(words_changed("", "a c"), 2);
    }

    #[test]
    fn nothing_said_means_zeroes() {
        let empty = history(&[]);
        let summary = empty.summary("last30").unwrap();
        assert_eq!(summary["wpm"], json!({ "median": null, "percentile": null, "sampleSize": 0, "scaleMax": 200 }));
        assert_eq!(empty.by_app("all").unwrap(), json!([]));
        assert_eq!(empty.streak().unwrap()["current"], 0);
        assert!(empty.summary("year").is_err());
    }

    #[test]
    fn sums_a_period() {
        let used = history(&[(0, "Code.exe", 1000), (0, "code.exe", 600), (3, "", 0), (100, "x.exe", 3000)]);
        let today = used.summary("today").unwrap();
        assert_eq!(today["dictations"], json!({ "period": 2, "allTime": 4 }));
        assert_eq!(today["words"]["period"], 6);
        assert_eq!(today["wpm"]["median"], 240.0);
        assert_eq!(today["wpm"]["scaleMax"], 250);
        assert_eq!(today["fixes"]["wordsChanged"], 4);
        let week = used.by_app("last7").unwrap();
        assert_eq!(week[0]["label"], "Visual Studio Code");
        assert_eq!(week[0]["percent"], 66.7);
        assert_eq!(week[1]["label"], "Unknown app");
        assert_eq!(used.by_language("all").unwrap()[0]["label"], "English");
    }

    #[test]
    fn follows_the_streak() {
        let days = history(&[(1, "", 0), (2, "", 0), (4, "", 0), (5, "", 0), (6, "", 0)]);
        let streak = days.streak().unwrap();
        assert_eq!((streak["current"].as_i64(), streak["longest"].as_i64()), (Some(2), Some(3)));
        assert_eq!(streak["days"].as_array().unwrap().len(), 90);
        assert_eq!(streak["activeDays"], 5);
        assert_eq!(history(&[(2, "", 0)]).streak().unwrap()["current"], 0);
    }
}
