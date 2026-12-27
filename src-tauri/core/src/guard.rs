//! The last line of defence against invented text. The prompt tells the model
//! to edit, never to answer, but it can still reply. A cleanup is accepted
//! only when it is recognisably the same words. A rejection means the raw
//! transcript is pasted, which is always safe.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use crate::coding::CODING_WORDS;
use crate::words::{self, char_distance};

const MIN_SHARED_WORDS: f64 = 0.7;
const MIN_LENGTH_RATIO: f64 = 0.4;
const MAX_LENGTH_RATIO: f64 = 1.3;
const MIN_NOVEL_WORD_LENGTH: usize = 4;
/// Fixes change a letter or two ("mir" -> "mich"); a reply changes the words.
const MAX_WORD_EDITS: usize = 2;
const MAX_HEARD_WORDS: usize = 3;

/// Words that carry grammar and not content, so cleanup may add them.
const GRAMMAR_WORDS: &str = "
  being been have having does that this these those with from into than
  then when which will would should could their there they them were
  dass einen einem einer eine sein sind wird wurde haben habe wenn dann
  auch noch schon dieser diese dieses";

/// Spoken numbers may become digits, but only when a number was said.
const NUMBER_WORDS: &str = "
  zero one two three four five six seven eight nine ten eleven twelve
  thirteen fourteen fifteen sixteen seventeen eighteen nineteen twenty
  thirty forty fifty sixty seventy eighty ninety hundred thousand million
  billion first second third fourth fifth sixth seventh eighth ninth tenth
  null eins zwei drei vier fünf sechs sieben acht neun zehn elf zwölf
  zwanzig dreißig vierzig fünfzig hundert tausend";

/// What an assistant says and a dictation rarely does. Each one is a list of
/// words in a row; `|` separates choices for one word.
const ASSISTANT_PHRASES: [&str; 11] = [
    "i'm sorry",
    "i can't|cannot",
    "i am unable to",
    "i will not",
    "i won't",
    "as an ai",
    "the text|transcript you|you've",
    "the text|transcript that you",
    "here's the cleaned|edited|corrected|revised",
    "here is the cleaned|edited|corrected|revised",
    "please share|provide",
];

fn in_list(list: &str, word: &str) -> bool {
    list.split_whitespace().any(|entry| entry == word)
}

fn within_edits(left: &str, right: &str, limit: usize) -> bool {
    left.chars().count().abs_diff(right.chars().count()) <= limit && char_distance(left, right) <= limit
}

/// "typing" -> "typed", "Satz" -> "Sätze".
fn shares_stem(left: &str, right: &str) -> bool {
    let (a, b) = (left.chars().count(), right.chars().count());
    a >= 5 && b >= 5 && a.abs_diff(b) <= 3 && left.chars().take(3).eq(right.chars().take(3))
}

fn lower_words(text: &str) -> Vec<String> {
    let lower = text.to_lowercase();
    words::tokens(&lower).into_iter().map(Into::into).collect()
}

/// Words with their apostrophes: `joined` keeps "what's" or makes it "whats".
fn apostrophe_words(text: &str, keep: bool) -> Vec<String> {
    let lower = text.to_lowercase().replace('\u{2019}', "'");
    let mut found: Vec<String> = Vec::new();
    let mut end = 0;
    for (from, to) in words::spans(&lower) {
        if !found.is_empty() && &lower[end..from] == "'" {
            let last = found.last_mut().expect("checked above");
            if keep {
                last.push('\'');
            }
            last.push_str(&lower[from..to]);
        } else {
            found.push(lower[from..to].into());
        }
        end = to;
    }
    found
}

fn assistant_phrase(said: &[String], phrase: &str) -> bool {
    let wanted: Vec<Vec<&str>> = phrase.split(' ').map(|word| word.split('|').collect()).collect();
    said.windows(wanted.len())
        .any(|part| part.iter().zip(&wanted).all(|(word, choices)| choices.contains(&word.as_str())))
}

/// Every coding word and the ways it can sound, without spaces.
fn coding_vocabulary() -> &'static HashMap<String, Vec<String>> {
    static VOCABULARY: OnceLock<HashMap<String, Vec<String>>> = OnceLock::new();
    VOCABULARY.get_or_init(|| {
        let mut map: HashMap<String, Vec<String>> = HashMap::new();
        for word in CODING_WORDS {
            let spellings = std::iter::once(&word.term)
                .chain(word.heard)
                .chain(word.heard_in_code)
                .map(|phrase| lower_words(phrase).concat());
            let spellings: Vec<String> = spellings.collect();
            for part in lower_words(word.term) {
                map.entry(part).or_default().extend(spellings.iter().cloned());
            }
        }
        map
    })
}

/// "pie torched" -> "PyTorch" is a repair, but only when something close to it
/// was really said.
fn sounds_like_coding_word(word: &str, source: &[String]) -> bool {
    let Some(spellings) = coding_vocabulary().get(word) else {
        return false;
    };
    (0..source.len()).any(|first| {
        let mut heard = String::new();
        source[first..].iter().take(MAX_HEARD_WORDS).any(|spoken| {
            heard.push_str(spoken);
            spellings
                .iter()
                .any(|spelling| within_edits(spelling, &heard, spelling.chars().count() / 4))
        })
    })
}

#[derive(Debug, PartialEq)]
pub struct Rejection {
    pub reason: &'static str,
    /// The words that gave it away, for the local log.
    pub words: Vec<String>,
}

pub fn check(raw: &str, cleaned: &str, dictionary: &[&str]) -> Result<(), Rejection> {
    let reject = |reason, mut words: Vec<String>| {
        let mut seen = HashSet::new();
        words.retain(|word| seen.insert(word.clone()));
        Err(Rejection { reason, words })
    };
    let (source, output) = (lower_words(raw), lower_words(cleaned));
    if source.is_empty() || output.is_empty() {
        return reject("empty", Vec::new());
    }

    // A phrase is only suspicious when the user did not say it themselves.
    let (said, written) = (apostrophe_words(raw, true), apostrophe_words(cleaned, true));
    for phrase in ASSISTANT_PHRASES {
        if assistant_phrase(&written, phrase) && !assistant_phrase(&said, phrase) {
            return reject("assistant-reply", vec![phrase.into()]);
        }
    }

    let ratio = output.len() as f64 / source.len() as f64;
    if !(MIN_LENGTH_RATIO..=MAX_LENGTH_RATIO).contains(&ratio) {
        return reject("length-changed", Vec::new());
    }

    // Dictionary spellings are words the user chose, so the model may write
    // them even when something else was heard ("deep C" -> DeepSeek).
    let mut vocabulary: HashSet<String> = source.iter().cloned().collect();
    vocabulary.extend(dictionary.iter().flat_map(|term| lower_words(term)));
    // "flow state" -> "Flowstate", also across "what's ever" -> "whatever".
    let compact = apostrophe_words(raw, false);
    let joined: Vec<String> = source
        .windows(2)
        .chain(compact.windows(2))
        .map(|pair| pair.concat())
        .collect();
    let has_digit = |word: &str| word.chars().any(char::is_numeric);
    let number_said = source.iter().any(|word| has_digit(word) || in_list(NUMBER_WORDS, word));
    let was_said = |word: &String| {
        vocabulary.contains(word)
            || joined.iter().any(|pair| within_edits(word, pair, 1))
            || source
                .iter()
                .any(|spoken| within_edits(word, spoken, MAX_WORD_EDITS) || shares_stem(word, spoken))
            || sounds_like_coding_word(word, &source)
    };
    let unsaid: Vec<String> = output.iter().filter(|word| !was_said(word)).cloned().collect();
    if ((output.len() - unsaid.len()) as f64) / (output.len() as f64) < MIN_SHARED_WORDS {
        return reject("words-changed", unsaid);
    }

    // One new real word ("Paris" in an answered question) is enough. Short
    // words are allowed, because cleanup adds them ("a", "to", "OK").
    let novel: Vec<String> = unsaid
        .into_iter()
        .filter(|word| {
            word.chars().count() >= MIN_NOVEL_WORD_LENGTH
                && !in_list(GRAMMAR_WORDS, word)
                && !(number_said && has_digit(word))
        })
        .collect();
    if novel.is_empty() {
        Ok(())
    } else {
        reject("new-word", novel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHATBOT: (&str, &str) = (
        "Ora tour eletría por eso perdonas que no se ponen o tema. Tiene que.",
        "I'm sorry, but the text you've provided appears to be in Spanish, not English. \
         The detected input language is English (en), so I can only edit English text.",
    );

    #[test]
    fn replies_and_translations_are_rejected() {
        for (raw, cleaned) in [
            CHATBOT,
            ("what is the capital of france", "The capital of France is Paris."),
            ("ich denke wir sollten morgen anfangen", "I think we should start tomorrow."),
            ("send the report to paul", "Send the report to Paul. Best regards, Samuel"),
            ("what year is it", "It is 2025."),
            ("what's ever the capital of france", "The capital is Paris."),
            ("what is two plus two", "Two plus two is 4, obviously."),
            ("wie spät ist es", "What time is it?"),
            ("thanks for the update", "Thanks for the update. Kind regards, Samuel"),
            ("where do people host git projects", "People host projects on GitHub."),
            ("which database should i use", "Which database should I use? PostgreSQL"),
            ("hello", ""),
        ] {
            assert!(check(raw, cleaned, &["DeepSeek", "Flowstate"]).is_err(), "{cleaned}");
        }
    }

    #[test]
    fn real_cleanups_are_accepted() {
        for (raw, cleaned) in [
            ("Hello, kannst du mir hören?", "Hallo, kannst du mich hören?"),
            (
                "doesn't matter, like right now all of these messages in this session are only typing them by the flow state up. So there's no problem.",
                "It doesn't matter. Right now, all of these messages in this session are only being typed by Flowstate, so there's no problem.",
            ),
            ("um so basically i was thinking we could like meet at five", "So I was thinking we could meet at five."),
            ("i'm gonna send it tomorrow", "I'm going to send it tomorrow."),
            ("um i'm sorry i was late", "I'm sorry I was late."),
            (
                "Also make sure to select what you think is the best. Or what's ever else you might think.",
                "Also make sure to select what you think is the best. Or whatever else you might think.",
            ),
            ("the release is in twenty twenty five", "The release is in 2025."),
            ("meet me on the twenty first", "Meet me on the 21st."),
            ("train it with pie torches today", "Train it with PyTorch today."),
            ("deploy it on cubernetties now", "Deploy it on Kubernetes now."),
        ] {
            assert_eq!(check(raw, cleaned, &[]), Ok(()), "{cleaned}");
        }
    }

    #[test]
    fn a_dictionary_spelling_is_not_invented() {
        let (raw, cleaned) = ("It's running the deep C KPI anyways.", "It's running the DeepSeek API anyways.");
        assert_eq!(check(raw, cleaned, &[]).unwrap_err().reason, "new-word");
        assert_eq!(check(raw, cleaned, &["DeepSeek API"]), Ok(()));
    }

    #[test]
    fn names_the_words_that_gave_it_away() {
        let answer = check("what is the capital of france", "The capital of France is Paris.", &[]);
        assert_eq!(answer.unwrap_err(), Rejection { reason: "new-word", words: vec!["paris".into()] });
        let reply = check("send it over", "I\u{2019}m sorry, but I can't do that. Please share the text.", &[]);
        assert_eq!(reply.unwrap_err().reason, "assistant-reply");
    }
}
