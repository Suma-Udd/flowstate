//! Words from programming that a speech model tends to write as ordinary words
//! or in the wrong case. Everything here is unmistakable: no term is also an
//! everyday word, so "react", "rust", "go" and "swift" are left out on purpose.

use crate::apps;
use crate::words::is_word_char;

pub struct CodingWord {
    pub term: &'static str,
    /// Other ways the term comes out. Its own words are always covered.
    pub heard: &'static [&'static str],
    /// Phrases that mean something else in normal talk ("my sequel") and only
    /// count while a coding app is in front.
    pub heard_in_code: &'static [&'static str],
}

const fn word(
    term: &'static str,
    heard: &'static [&'static str],
    heard_in_code: &'static [&'static str],
) -> CodingWord {
    CodingWord {
        term,
        heard,
        heard_in_code,
    }
}

pub const CODING_WORDS: &[CodingWord] = &[
    // Languages and formats
    word("JavaScript", &["java script"], &[]),
    word("TypeScript", &["type script"], &[]),
    word("HTML", &["h t m l"], &[]),
    word("CSS", &["c s s"], &[]),
    word("JSON", &["jay son", "j son", "j s o n"], &[]),
    word("YAML", &["yam l", "y a m l"], &[]),
    word("SQL", &["s q l"], &[]),
    word("GraphQL", &["graph q l", "graph ql"], &[]),
    word("C++", &["c plus plus"], &[]),
    word("C#", &[], &["c sharp"]),
    word("PHP", &["p h p"], &[]),
    word("regex", &["reg ex"], &[]),
    // Tools and editors
    word("GitHub", &["git hub", "get hub"], &[]),
    word("GitLab", &["git lab"], &[]),
    word("VS Code", &["v s code", "vs code", "vscode"], &[]),
    word("IntelliJ", &["intelli j", "intelly j"], &[]),
    word("npm", &["n p m"], &[]),
    word("pnpm", &["p n p m"], &[]),
    word("ESLint", &["es lint", "e s lint"], &[]),
    word("Webpack", &[], &["web pack"]),
    word("PowerShell", &["power shell"], &[]),
    word("WebSocket", &["web socket"], &[]),
    word("localhost", &[], &["local host"]),
    word("kubectl", &["cube control", "kube control", "cube c t l", "kube c t l"], &[]),
    word("Kubernetes", &["cooper netties", "cuber netties", "kuber netes", "cubernetes"], &[]),
    word("nginx", &[], &["engine x", "engine ex"]),
    // Frameworks and libraries
    word("Node.js", &["node js", "node j s", "node dot js"], &[]),
    word("Next.js", &["next js", "next j s", "next dot js"], &[]),
    word("Vue.js", &["view js", "vue js", "view dot js", "vue dot js"], &[]),
    word("Three.js", &["three js", "three j s", "three dot js"], &[]),
    word("FastAPI", &["fast a p i", "fast api"], &[]),
    word("Tailwind CSS", &["tail wind css", "tailwind c s s"], &[]),
    word("PyTorch", &["pie torch", "pi torch", "py torch"], &[]),
    word("NumPy", &["num pie", "num pi", "numb pie", "num py"], &[]),
    word("TensorFlow", &["tensor flow"], &[]),
    word("OpenAI", &["open a i", "open ai"], &[]),
    // Data and services
    word("PostgreSQL", &["postgres q l", "post gres q l", "postgre sql"], &[]),
    word("Postgres", &["post gres", "post gress"], &[]),
    word("MySQL", &["my s q l", "my sql"], &["my sequel"]),
    word("SQLite", &["sequel lite", "sequel light", "s q lite", "sql lite"], &[]),
    word("MongoDB", &["mongo d b", "mongo db"], &[]),
    word("Redis", &["reddis"], &["red is"]),
    word("Supabase", &["supa base"], &["super base"]),
    word("Firebase", &[], &["fire base"]),
    word("OAuth", &["o auth", "oh auth"], &[]),
    word("API", &["a p i"], &[]),
    word("APIs", &["a p is", "a p i s"], &[]),
    word("REST API", &["rest api", "rest a p i"], &[]),
    word("SSH", &["s s h"], &[]),
    word("SDK", &["s d k"], &[]),
    word("CLI", &["c l i"], &[]),
];

/// A web address, path or name such as github.com, @types/node or my_sql is
/// already exact, so only words that stand on their own are touched.
fn stands_alone(before: Option<char>, after: &[char]) -> bool {
    let joins = |c: char| is_word_char(c) || matches!(c, '_' | '/' | '\\' | '@' | ':' | '#' | '-');
    if before.is_some_and(|c| joins(c) || c == '.') {
        return false;
    }
    match after {
        ['.', next, ..] => !is_word_char(*next),
        [next, ..] => !joins(*next) && *next != '+',
        [] => true,
    }
}

/// Where a phrase that starts at the front of `text` ends. Its words may be
/// apart by any mix of spaces and hyphens.
fn match_length(text: &[char], phrase: &str) -> Option<usize> {
    let same = |a: char, b: char| a == b || a.to_lowercase().eq(b.to_lowercase());
    let mut at = 0;
    for expected in phrase.chars() {
        if expected == ' ' {
            let gap = text[at..]
                .iter()
                .take_while(|c| c.is_whitespace() || **c == '-')
                .count();
            if gap == 0 {
                return None;
            }
            at += gap;
        } else {
            if !text.get(at).is_some_and(|c| same(*c, expected)) {
                return None;
            }
            at += 1;
        }
    }
    Some(at)
}

/// Writes programming words the way they are spelled. In a terminal a command
/// is case-sensitive ("npm install typescript"), so only terms that are lower
/// case anyway are used there.
pub fn fix_coding_words(text: &str, executable: &str) -> String {
    let in_terminal = apps::is_terminal(executable);
    let in_code = in_terminal || apps::is_editor(executable);
    let mut phrases: Vec<(&str, &str)> = CODING_WORDS
        .iter()
        .filter(|word| !in_terminal || word.term == word.term.to_lowercase())
        .flat_map(|word| {
            let extra: &[&str] = if in_code { word.heard_in_code } else { &[] };
            std::iter::once(&word.term)
                .chain(word.heard)
                .chain(extra)
                .map(|phrase| (*phrase, word.term))
        })
        .collect();
    // Longer phrases first, so "postgres q l" is not taken for "Postgres".
    phrases.sort_by_key(|(phrase, _)| std::cmp::Reverse(phrase.len()));

    let mut chars: Vec<char> = text.chars().collect();
    for (phrase, term) in phrases {
        let mut at = 0;
        while at < chars.len() {
            let before = at.checked_sub(1).map(|index| chars[index]);
            match match_length(&chars[at..], phrase) {
                Some(length) if stands_alone(before, &chars[at + length..]) => {
                    chars.splice(at..at + length, term.chars());
                    at += term.chars().count();
                }
                _ => at += 1,
            }
        }
    }
    chars.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_coding_words_properly() {
        let fix = |text: &str| fix_coding_words(text, "notepad.exe");
        assert_eq!(fix("we use type script and git hub."), "we use TypeScript and GitHub.");
        assert_eq!(fix("postgres q l is not post gres"), "PostgreSQL is not Postgres");
        assert_eq!(fix("next js, node dot js"), "Next.js, Node.js");
        assert_eq!(fix("c plus plus and rest api"), "C++ and REST API");
        assert_eq!(fix("an api, many apis"), "an API, many APIs");
    }

    #[test]
    fn leaves_exact_names_alone() {
        for text in ["see github.com/x", "@types/json", "my_sql", "json-schema", "capital", "my sequel"] {
            assert_eq!(fix_coding_words(text, "notepad.exe"), text);
        }
        assert_eq!(fix_coding_words("github.", ""), "GitHub.");
    }

    #[test]
    fn depends_on_the_app() {
        assert_eq!(fix_coding_words("my sequel", "Code.exe"), "MySQL");
        assert_eq!(
            fix_coding_words("n p m install typescript", "WindowsTerminal.exe"),
            "npm install typescript"
        );
    }
}
