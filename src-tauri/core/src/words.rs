//! Words, folding and edit distance, shared by the text pipeline, the cleanup
//! guard and the history search.

use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

pub fn is_word_char(c: char) -> bool {
    c.is_alphanumeric()
}

/// Byte ranges of every run of letters and digits.
pub fn spans(text: &str) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut start = None;
    for (at, c) in text.char_indices() {
        match (is_word_char(c), start) {
            (true, None) => start = Some(at),
            (false, Some(from)) => {
                found.push((from, at));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(from) = start {
        found.push((from, text.len()));
    }
    found
}

pub fn tokens(text: &str) -> Vec<&str> {
    spans(text).into_iter().map(|(from, to)| &text[from..to]).collect()
}

/// Words as a reader counts them: "don't" and "Wi-Fi" are one word each.
pub fn count(text: &str) -> usize {
    let spans = spans(text);
    let joined = spans
        .windows(2)
        .filter(|pair| {
            let mut gap = text[pair[0].1..pair[1].0].chars();
            matches!(gap.next(), Some('\'' | '\u{2019}' | '-' | '\u{2010}'..='\u{2015}'))
                && gap.next().is_none()
        })
        .count();
    spans.len() - joined
}

/// Lower case without accents, for comparing and searching.
pub fn fold(text: &str) -> String {
    text.nfkd()
        .filter(|c| !is_combining_mark(*c))
        .collect::<String>()
        .to_lowercase()
}

/// Only the letters and digits, folded: "Deep-Seek" and "deep seek" are equal.
pub fn comparable(text: &str) -> String {
    fold(text).chars().filter(|c| is_word_char(*c)).collect()
}

/// How many single changes turn `left` into `right`.
pub fn distance<T: PartialEq>(left: &[T], right: &[T]) -> usize {
    let mut previous: Vec<usize> = (0..=right.len()).collect();
    for (row, a) in left.iter().enumerate() {
        let mut current = vec![row + 1];
        for (column, b) in right.iter().enumerate() {
            let changed = previous[column] + usize::from(a != b);
            current.push(changed.min(previous[column + 1] + 1).min(current[column] + 1));
        }
        previous = current;
    }
    previous[right.len()]
}

pub fn char_distance(left: &str, right: &str) -> usize {
    let (left, right): (Vec<char>, Vec<char>) = (left.chars().collect(), right.chars().collect());
    distance(&left, &right)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_words_in_three_languages() {
        assert_eq!(count("don't use Wi-Fi, please"), 4);
        assert_eq!(count("Größe über 3 Dinge"), 4);
        assert_eq!(count("καλημέρα σου"), 2);
        assert_eq!(count(" , - "), 0);
    }

    #[test]
    fn folds_accents() {
        assert_eq!(fold("München"), "munchen");
        assert_eq!(fold("Καλημέρα"), "καλημερα");
        assert_eq!(comparable("Deep-Seek API!"), "deepseekapi");
    }

    #[test]
    fn measures_edits() {
        assert_eq!(char_distance("kitten", "sitting"), 3);
        assert_eq!(char_distance("", "abc"), 3);
        assert_eq!(distance(&["a", "b"], &["a", "c", "b"]), 1);
    }
}
