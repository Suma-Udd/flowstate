//! What happens to the words between hearing and pasting: snippets, coding
//! words, the cleanup service, then the user's own spellings.

use crate::coding::fix_coding_words;
use crate::dictionary::Term;
use crate::snippets::Snippet;
use crate::words::{self, char_distance, comparable};
use crate::apps;

const SHORTEST_SPLIT_TERM: usize = 5;
const MOST_SPLIT_WORDS: usize = 4;

pub struct Options<'a> {
    pub snippets: &'a [Snippet],
    pub terms: &'a [Term],
    pub language: &'a str,
    pub executable: &'a str,
}

pub struct Outcome<C> {
    pub raw: String,
    pub snippets: String,
    pub llm: String,
    /// The finished text.
    pub dictionary: String,
    pub used_snippets: Vec<String>,
    pub used_terms: Vec<String>,
    pub cleanup: C,
}

/// Where a phrase is in the text. Commas and pauses between its words don't
/// matter, but it has to be whole words.
fn find_phrase(text: &str, phrase: &str) -> Vec<(usize, usize)> {
    let phrase = phrase.to_lowercase();
    let wanted = words::tokens(&phrase);
    let spans = words::spans(text);
    let said: Vec<String> = spans.iter().map(|(from, to)| text[*from..*to].to_lowercase()).collect();
    let mut found = Vec::new();
    let mut at = 0;
    while !wanted.is_empty() && at + wanted.len() <= said.len() {
        if said[at..at + wanted.len()].iter().zip(&wanted).all(|(said, wanted)| said == wanted) {
            found.push((spans[at].0, spans[at + wanted.len() - 1].1));
            at += wanted.len();
        } else {
            at += 1;
        }
    }
    found
}

struct Swap<'a> {
    from: usize,
    to: usize,
    id: &'a str,
    text: &'a str,
}

fn apply(text: &str, swaps: &[Swap]) -> String {
    let mut result = String::new();
    let mut at = 0;
    for swap in swaps {
        result.push_str(&text[at..swap.from]);
        result.push_str(swap.text);
        at = swap.to;
    }
    result + &text[at..]
}

/// The longest trigger wins, and what is put in is never searched again.
fn expand_snippets(text: &str, snippets: &[Snippet], executable: &str) -> (String, Vec<String>) {
    let mut found: Vec<Swap> = snippets
        .iter()
        .filter(|snippet| {
            snippet
                .app_scope
                .as_deref()
                .is_none_or(|app| apps::executable_name(app) == apps::executable_name(executable))
        })
        .flat_map(|snippet| {
            find_phrase(text, &snippet.trigger).into_iter().map(|(from, to)| Swap {
                from,
                to,
                id: &snippet.id,
                text: &snippet.expansion,
            })
        })
        .collect();
    found.sort_by_key(|swap| (swap.from, std::cmp::Reverse(swap.to)));
    let mut end = 0;
    found.retain(|swap| {
        let free = swap.from >= end;
        if free {
            end = swap.to;
        }
        free
    });
    (apply(text, &found), found.iter().map(|swap| swap.id.to_string()).collect())
}

/// "flow state" -> "Flowstate". The letters are all there, so putting them
/// together is not a guess. A comma or full stop between them means it is not
/// one name.
fn join_split_term(text: &str, entry: &Term) -> (String, usize) {
    let name = entry.term.trim();
    let wanted = comparable(name);
    if wanted.chars().count() < SHORTEST_SPLIT_TERM || words::tokens(name).len() > 1 {
        return (text.into(), 0);
    }
    let only_gap = |gap: &str| {
        gap.chars()
            .all(|c| c.is_whitespace() || matches!(c, '-' | '\u{2010}'..='\u{2015}'))
    };
    let spans = words::spans(text);
    let mut swaps = Vec::new();
    let mut first = 0;
    while first < spans.len() {
        let mut next = first + 1;
        for last in first + 1..spans.len().min(first + MOST_SPLIT_WORDS) {
            if !only_gap(&text[spans[last - 1].1..spans[last].0]) {
                break;
            }
            let (from, to) = (spans[first].0, spans[last].1);
            if comparable(&text[from..to]) == wanted {
                swaps.push(Swap { from, to, id: &entry.id, text: name });
                next = last + 1;
                break;
            }
        }
        first = next;
    }
    (apply(text, &swaps), swaps.len())
}

fn allowed_edits(length: usize) -> usize {
    match length {
        0..=4 => 1,
        5..=8 => 2,
        9..=14 => 3,
        _ => 4,
    }
}

/// Puts a name back that cleanup spelled differently, but only as often as it
/// was really said.
fn repair_term(text: &str, entry: &Term, source: &str, raw: &str) -> (String, usize) {
    let name = entry.term.trim();
    let wanted = comparable(name);
    if wanted.is_empty() {
        return (text.into(), 0);
    }
    let mut said_as = vec![name];
    said_as.extend(entry.sounds_like.as_deref().map(str::trim).filter(|heard| !heard.is_empty()));
    let said: usize = said_as.iter().map(|phrase| find_phrase(source, phrase).len()).sum();
    let correct = find_phrase(text, name)
        .into_iter()
        .filter(|(from, _)| text[*from..].starts_with(name))
        .count();
    let needed = said.saturating_sub(correct);
    if needed == 0 {
        return (text.into(), 0);
    }

    let mut sizes: Vec<usize> = said_as
        .iter()
        .map(|phrase| words::tokens(phrase).len())
        .filter(|count| *count > 0)
        .flat_map(|count| [count, count - 1, count + 1])
        .filter(|count| *count > 0)
        .collect();
    sizes.sort_unstable();
    sizes.dedup();
    let spellings: Vec<String> = said_as.iter().map(|phrase| comparable(phrase)).collect();
    let limit = allowed_edits(wanted.chars().count());
    let spans = words::spans(text);
    let mut candidates: Vec<(usize, usize, usize)> = Vec::new();
    for first in 0..spans.len() {
        for size in &sizes {
            let Some(last) = spans.get(first + size - 1) else {
                continue;
            };
            let (from, to) = (spans[first].0, last.1);
            let part = &text[from..to];
            let letters = comparable(part);
            if letters.is_empty() || part == name || text[from..].starts_with(name) {
                continue;
            }
            // Exactly how it was heard is replaced however far the spelling
            // is. Anything else has to be close, and must not be a word that
            // was really said.
            let heard = spellings.contains(&letters);
            let edits = if heard { 0 } else { char_distance(&letters, &wanted) };
            if edits <= limit && (heard || find_phrase(raw, part).is_empty()) {
                candidates.push((edits, from, to));
            }
        }
    }
    candidates.sort_by_key(|(edits, from, to)| (*edits, *from, std::cmp::Reverse(*to)));
    let mut swaps: Vec<Swap> = Vec::new();
    for (_, from, to) in candidates {
        if swaps.len() < needed && swaps.iter().all(|other| to <= other.from || from >= other.to) {
            swaps.push(Swap { from, to, id: &entry.id, text: name });
        }
    }
    swaps.sort_by_key(|swap| swap.from);
    (apply(text, &swaps), swaps.len())
}

fn repair_dictionary(text: &str, options: &Options, source: &str, raw: &str) -> (String, Vec<String>) {
    let mut text = text.to_string();
    let mut used = Vec::new();
    for entry in options.terms {
        if entry.lang.as_deref().is_some_and(|lang| !options.language.is_empty() && lang != options.language) {
            continue;
        }
        let (joined, first) = join_split_term(&text, entry);
        let (repaired, second) = repair_term(&joined, entry, source, raw);
        text = repaired;
        used.extend(std::iter::repeat_n(entry.id.clone(), first + second));
    }
    (text, used)
}

/// `cleanup` returns the text to go on with and whatever else it knows.
pub fn run<C>(raw: &str, options: &Options, cleanup: impl FnOnce(&str) -> (String, C)) -> Outcome<C> {
    let heard = expand_snippets(raw, options.snippets, options.executable);
    let fixed = expand_snippets(
        &fix_coding_words(raw, options.executable),
        options.snippets,
        options.executable,
    );
    // A trigger saved the way it is heard ("git hub link") has to keep working.
    let (snippets, used_snippets) = if fixed.1.len() >= heard.1.len() { fixed } else { heard };
    let (llm, cleanup) = cleanup(&snippets);
    let (dictionary, used_terms) = repair_dictionary(&llm, options, &snippets, raw);
    Outcome {
        raw: raw.into(),
        snippets,
        llm,
        dictionary,
        used_snippets,
        used_terms,
        cleanup,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snippet(id: &str, trigger: &str, expansion: &str, app: Option<&str>) -> Snippet {
        Snippet {
            id: id.into(),
            trigger: trigger.into(),
            expansion: expansion.into(),
            app_scope: app.map(Into::into),
            created_at: String::new(),
            uses: 0,
            last_used: None,
        }
    }

    fn term(term: &str, heard: Option<&str>) -> Term {
        Term {
            id: term.into(),
            term: term.into(),
            sounds_like: heard.map(Into::into),
            lang: None,
            added_at: String::new(),
            corrections: 0,
        }
    }

    fn repair(text: &str, terms: &[Term], source: &str) -> (String, Vec<String>) {
        let options = Options { snippets: &[], terms, language: "en", executable: "" };
        repair_dictionary(text, &options, source, source)
    }

    #[test]
    fn the_longest_trigger_wins() {
        let snippets = [
            snippet("short", "status update", "SHORT", None),
            snippet("long", "status update template", "LONG", None),
        ];
        let text = "Use STATUS, update template; leave homework status updater alone.";
        let (expanded, used) = expand_snippets(text, &snippets, "");
        assert_eq!(expanded, "Use LONG; leave homework status updater alone.");
        assert_eq!(used, ["long"]);
    }

    #[test]
    fn snippets_keep_to_their_app_and_never_chain() {
        let snippets = [
            snippet("a", "work signoff", "second trigger", Some("Code.exe")),
            snippet("b", "second trigger", "no", None),
        ];
        assert_eq!(expand_snippets("Work signoff.", &snippets, r"C:\Apps\Code.exe").0, "second trigger.");
        assert_eq!(expand_snippets("Work signoff.", &snippets, "notepad.exe").0, "Work signoff.");
    }

    #[test]
    fn repairs_a_name_that_was_said() {
        let terms = [term("Samuel", None)];
        for cleaned in ["Samul approved it.", "samuel approved it."] {
            assert_eq!(repair(cleaned, &terms, "Samuel approved it.").0, "Samuel approved it.");
        }
        let other = "Please invite Summer tomorrow.";
        assert_eq!(repair(other, &terms, other), (other.into(), vec![]));
    }

    #[test]
    fn repairs_what_it_sounds_like() {
        let text = "It's running the deep C KPI anyways.";
        let (fixed, used) = repair(text, &[term("DeepSeek API", Some("deep C KPI"))], text);
        assert_eq!(fixed, "It's running the DeepSeek API anyways.");
        assert_eq!(used, ["DeepSeek API"]);
    }

    #[test]
    fn joins_a_name_heard_in_pieces() {
        let terms = [term("Flowstate", None), term("Itis", None)];
        let text = "I opened flow state, and Flow-State works. It is fine.";
        let (joined, used) = repair(text, &terms, text);
        assert_eq!(joined, "I opened Flowstate, and Flowstate works. It is fine.");
        assert_eq!(used, ["Flowstate", "Flowstate"]);
        let apart = "Go with the flow. State your name.";
        assert_eq!(repair(apart, &terms, apart).0, apart);
    }

    #[test]
    fn runs_every_stage_in_order() {
        let snippets = [snippet("r", "release shortcut", "the release checklist", None)];
        let terms = [term("Samuel", None)];
        let options = Options { snippets: &snippets, terms: &terms, language: "en", executable: "Code.exe" };
        let done = run("Use release shortcut for Samuel.", &options, |text| {
            assert_eq!(text, "Use the release checklist for Samuel.");
            ("Use the release checklist for Samul.".into(), ())
        });
        assert_eq!(done.dictionary, "Use the release checklist for Samuel.");
        assert_eq!((done.used_snippets.len(), done.used_terms.len()), (1, 1));
    }

    #[test]
    fn coding_words_are_fixed_before_cleanup() {
        let options = Options { snippets: &[], terms: &[], language: "en", executable: "" };
        let done = run("I use pie torch", &options, |text| (format!("{text}."), ()));
        assert_eq!(done.dictionary, "I use PyTorch.");
        assert_eq!(done.raw, "I use pie torch");
        let snippets = [snippet("gh", "git hub link", "https://example.test/me", None)];
        let options = Options { snippets: &snippets, ..options };
        let done = run("send my git hub link", &options, |text| (text.into(), ()));
        assert_eq!(done.dictionary, "send my https://example.test/me");
    }
}
