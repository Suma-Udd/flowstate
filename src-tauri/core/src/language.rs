//! Which language a transcript is in. The speech model has to be told the
//! language and never reports one, so it is read back from the words it wrote.

const GERMAN: &str =
    "der die das den dem des ein eine einen einem einer eines und oder aber sondern denn doch \
    ist sind bin bist seid war waren wäre sein haben habe hast hat hatte hatten werden wird \
    wurde wurden ich du sie es wir ihr mich mir dich dir uns euch ihm ihn ihnen mein meine \
    meinen meinem dein deine unser unsere euer nicht kein keine keinen ja nein auch noch \
    schon nur sehr mal jetzt heute morgen gestern hier dort wie wer wo warum wann welche \
    welcher dass weil wenn ob als auf aus bei mit nach von zu zum zur für über unter vor \
    durch gegen ohne zwischen kann kannst können muss müssen soll sollte will willst möchte \
    gibt geht gehen machen mache macht gut bitte danke hallo dann alles etwas viel mehr ganz \
    gerade immer eigentlich vielleicht natürlich genau einfach wirklich heißt sagen";

const ENGLISH: &str =
    "the a and or but is are am were be been being have has had do does did done i you he she \
    it we they me my your his her its our their them him us this that these those what which \
    who whom how why when where can could would should shall may might must not no yes of to \
    on at for with from by about if just now right there here then than some any all more \
    very really too up out get got going know think like want need make see hear say said \
    hello hey thanks thank please let don't i'm it's that's can't won't isn't you're we're \
    they're gonna wanna into over again because only maybe something everything nothing today \
    tomorrow yesterday sentence testing";

const MIN_EVIDENCE_SHARE: f32 = 0.15;
const MAX_FOREIGN_SHARE: f32 = 0.15;

/// English first: told English, the model still writes clear German as German,
/// which is noticed and redone. The other way round it is not noticeable.
const ORDER: [&str; 3] = ["en", "de", "el"];

fn is_greek(c: char) -> bool {
    matches!(c, '\u{0370}'..='\u{03ff}' | '\u{1f00}'..='\u{1fff}')
}

struct Evidence {
    words: usize,
    en: usize,
    de: usize,
    el: usize,
}

fn evidence(text: &str) -> Evidence {
    let mut found = Evidence {
        words: 0,
        en: 0,
        de: 0,
        el: 0,
    };
    let lower = text.to_lowercase();
    for word in lower.split(|c: char| !c.is_alphabetic() && c != '\'') {
        if word.is_empty() {
            continue;
        }
        found.words += 1;
        found.de += GERMAN.split_whitespace().any(|known| known == word) as usize;
        found.en += ENGLISH.split_whitespace().any(|known| known == word) as usize;
        found.de += word.contains(['ä', 'ö', 'ü', 'ß']) as usize;
        found.el += word.contains(is_greek) as usize;
    }
    found
}

/// "en", "de", "el", or "" when it is not clear.
pub fn infer(text: &str) -> &'static str {
    let letters = text.chars().filter(|c| c.is_alphabetic()).count();
    let greek = text.chars().filter(|c| is_greek(*c)).count();
    if letters > 0 && greek * 2 > letters {
        return "el";
    }
    let found = evidence(text);
    if found.de == found.en {
        return "";
    }
    let (winner, score) = if found.de > found.en {
        ("de", found.de)
    } else {
        ("en", found.en)
    };
    let needed = (found.words as f32 * MIN_EVIDENCE_SHARE).ceil().max(1.0);
    if (score as f32) < needed {
        return "";
    }
    winner
}

fn fit(text: &str, language: &str) -> (f32, f32) {
    let found = evidence(text);
    let own = match language {
        "de" => found.de,
        "el" => found.el,
        _ => found.en,
    } as f32;
    let known = (found.en + found.de + found.el) as f32;
    let foreign = known - own;
    (
        (own - foreign) / found.words.max(1) as f32,
        foreign / known.max(1.0),
    )
}

/// Decodes in the first language that is on. When the words that come back are
/// not clearly in it, the others are tried and the best fit wins.
pub fn decode_best(enabled: &[&str], mut decode: impl FnMut(&str) -> String) -> (String, &'static str) {
    let mut best: Option<(String, &'static str, f32)> = None;
    let mut remaining: Vec<&str> = ORDER.into_iter().filter(|language| enabled.contains(language)).collect();
    while !remaining.is_empty() {
        let language = remaining.remove(0);
        let text = decode(language);
        if text.is_empty() {
            break;
        }
        let lang = infer(&text);
        let (score, foreign) = fit(&text, language);
        if lang == language && foreign <= MAX_FOREIGN_SHARE {
            return (text, lang);
        }
        if best.is_none() {
            remaining.sort_by_key(|other| *other != lang);
        }
        if best.as_ref().is_none_or(|(_, _, current)| score > *current) {
            best = Some((text, lang, score));
        }
    }
    best.map(|(text, lang, _)| (text, lang)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_language() {
        assert_eq!(infer("Can you please send me the file today?"), "en");
        assert_eq!(infer("Kannst du mir bitte die Datei schicken?"), "de");
        assert_eq!(infer("Καλημέρα, τι κάνεις σήμερα;"), "el");
        assert_eq!(infer("Kubernetes Docker"), "");
    }

    #[test]
    fn clear_english_is_decoded_once() {
        let mut calls = 0;
        let (text, lang) = decode_best(&ORDER, |_| {
            calls += 1;
            "this is just the test".into()
        });
        assert_eq!((text.as_str(), lang, calls), ("this is just the test", "en", 1));
    }

    #[test]
    fn german_is_noticed_and_redone() {
        let mut asked = Vec::new();
        let (text, lang) = decode_best(&ORDER, |language| {
            asked.push(language.to_string());
            "Kannst du mir bitte die Datei schicken?".into()
        });
        assert_eq!(asked, ["en", "de"]);
        assert_eq!(lang, "de");
        assert!(text.starts_with("Kannst"));
    }

    #[test]
    fn only_languages_that_are_on_are_tried() {
        let mut asked = Vec::new();
        decode_best(&["el", "de"], |language| {
            asked.push(language.to_string());
            "Kubernetes Docker".into()
        });
        assert_eq!(asked, ["de", "el"]);
    }

    #[test]
    fn silence_stays_empty() {
        assert_eq!(decode_best(&ORDER, |_| String::new()), (String::new(), ""));
    }
}
