//! Reads unambiguous German answers, so that the model need not convert them.
//!
//! Everything that leaves room for doubt is returned as `None`; the server
//! then asks again.

use chrono::NaiveDate;
use fachverfahren_expr::dates;

/// Without their endings.
const ORDINALS: [(&str, u32); 10] = [
    ("erst", 1),
    ("zweit", 2),
    ("dritt", 3),
    ("viert", 4),
    ("fünft", 5),
    ("sechst", 6),
    ("siebt", 7),
    ("acht", 8),
    ("neunt", 9),
    ("zehnt", 10),
];

const ORDINAL_OPENINGS: [&str; 13] = [
    "es", "sie", "er", "ist", "wäre", "das", "der", "die", "unser", "unsere", "mein", "meine",
    "dann",
];

const NUMBER_WORDS: [(&str, u32); 22] = [
    // As in `zu dritt`.
    ("zweit", 2),
    ("dritt", 3),
    ("viert", 4),
    ("fünft", 5),
    ("sechst", 6),
    ("null", 0),
    ("ein", 1),
    ("eine", 1),
    ("einen", 1),
    ("einer", 1),
    ("eins", 1),
    ("zwei", 2),
    ("drei", 3),
    ("vier", 4),
    ("fünf", 5),
    ("sechs", 6),
    ("sieben", 7),
    ("acht", 8),
    ("neun", 9),
    ("zehn", 10),
    ("elf", 11),
    ("zwölf", 12),
];

const MONTHS: [&str; 12] = [
    "januar",
    "februar",
    "märz",
    "april",
    "mai",
    "juni",
    "juli",
    "august",
    "september",
    "oktober",
    "november",
    "dezember",
];

/// Words that make a date next to them inexact, or something other than the
/// day asked for.
const DOUBTS: [&str; 33] = [
    "etwa",
    "circa",
    "ca",
    "zirka",
    "ungefähr",
    "rund",
    "um",
    "gegen",
    "anfang",
    "mitte",
    "ende",
    "vor",
    "nach",
    "bis",
    "zwischen",
    "oder",
    "und",
    "nicht",
    "kein",
    "keine",
    "spätestens",
    "frühestens",
    "kurz",
    "vielleicht",
    "vermutlich",
    "wahrscheinlich",
    "wohl",
    "glaube",
    "denke",
    "schätze",
    "müsste",
    "könnte",
    "aber",
];

/// What people say before a number.
const NUMBER_INTRODUCTIONS: [&str; 15] = [
    "es",
    "das",
    "sind",
    "ist",
    "hat",
    "waren",
    "etwa",
    "rund",
    "circa",
    "ca",
    "ungefähr",
    "genau",
    "insgesamt",
    "zusammen",
    "fläche",
];

/// The same for numbers.
const NUMBER_DOUBTS: [&str; 16] = [
    "paar",
    "mehr",
    "mehrere",
    "mindestens",
    "höchstens",
    "über",
    "unter",
    "fast",
    "einige",
    "viele",
    "menge",
    "etliche",
    "noch",
    "weitere",
    "weiteren",
    "weiterer",
];

const ARTICLES: [&str; 15] = [
    "ein", "eine", "einen", "der", "die", "das", "den", "mein", "meine", "meinen", "meinem",
    "unser", "unsere", "unseren", "unserem",
];

/// `Das zweite.` or `Es ist das dritte Kind`, as an answer to `Das wievielte
/// Kind ist es?`. Nothing with more words, as they could be about another one.
pub(crate) fn ordinal(text: &str) -> Option<u32> {
    let words = words(text);
    let is_opening = |word: &&String| ORDINAL_OPENINGS.contains(&word.as_str());
    let mut rest = words.iter().skip_while(is_opening);
    let word = rest.next()?;
    let stem = ["en", "er", "es", "e"]
        .iter()
        .find_map(|ending| word.strip_suffix(ending))?;
    let (_, number) = ORDINALS.iter().find(|(name, _)| *name == stem)?;
    let is_doubt = |word: &&String| is_number_doubt(word) || number_word(word).is_some();
    let noun = rest.next();
    (rest.next().is_none() && noun.filter(is_doubt).is_none()).then_some(*number)
}

/// `sieben` or `7`; anything unclear is none.
pub(crate) fn number_word(word: &str) -> Option<u32> {
    let named = NUMBER_WORDS.iter().find(|(name, _)| *name == word);
    named.map_or_else(|| word.parse().ok(), |(_, number)| Some(*number))
}

/// `zwei` or `anderthalb` as a decimal number.
pub(crate) fn amount_word(word: &str) -> Option<String> {
    let halves = match word {
        "anderthalb" | "eineinhalb" => Some("1.5"),
        "zweieinhalb" => Some("2.5"),
        "dreieinhalb" => Some("3.5"),
        _ => None,
    };
    let whole = || number_word(word).map(|number| number.to_string());
    halves.map(str::to_owned).or_else(whole)
}

/// Whether a number after this word is what the person was asked for, and not
/// part of a name such as `Lange Gasse 9`.
pub(crate) fn introduces_number(word: &str) -> bool {
    NUMBER_INTRODUCTIONS.contains(&word)
}

pub(crate) fn is_number_doubt(word: &str) -> bool {
    DOUBTS.contains(&word) || NUMBER_DOUBTS.contains(&word)
}

pub(crate) fn is_date_doubt(word: &str) -> bool {
    DOUBTS.contains(&word)
}

/// The number of a month by its name.
pub(crate) fn month(word: &str) -> Option<usize> {
    let word = word
        .trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase();
    let index = MONTHS.iter().position(|name| *name == word)?;
    index.checked_add(1)
}

/// A date at the beginning of the words, and how many of them it takes.
pub(crate) fn leading_date(words: &[&str]) -> Option<(NaiveDate, usize)> {
    if let [day, name, year, ..] = words
        && let Some(month) = month(name)
    {
        return day_of(day, &month.to_string(), year).map(|date| (date, 3));
    }
    numeric_date(words.first()?).map(|date| (date, 1))
}

pub(crate) fn words(text: &str) -> Vec<String> {
    text.split(|c: char| c.is_whitespace() || matches!(c, ',' | '!' | ';'))
        .map(|word| word.trim_end_matches('.').to_lowercase())
        .filter(|word| !word.is_empty())
        .collect()
}

/// `Ja, privat.` is true; an answer with both words is unclear.
pub(crate) fn truth(text: &str) -> Option<bool> {
    let words = words(text);
    let has = |options: [&str; 2]| words.iter().any(|word| options.contains(&word.as_str()));
    match (has(["ja", "true"]), has(["nein", "false"])) {
        (true, false) => Some(true),
        (false, true) => Some(false),
        (true, true) | (false, false) => None,
    }
}

/// Whether somebody agrees to a statement. `Ja, aber …` does not count: what
/// follows is a correction.
pub(crate) fn agreement(text: &str) -> Option<bool> {
    let words = words(text);
    let has = |options: &[&str]| words.iter().any(|word| options.contains(&word.as_str()));
    let but = [
        "nein",
        "false",
        "nicht",
        "falsch",
        "aber",
        "außer",
        "ausser",
        "allerdings",
        "jedoch",
        "doch",
    ];
    if has(&but) {
        return Some(false);
    }
    has(&[
        "ja", "true", "stimmt", "richtig", "korrekt", "genau", "passt",
    ])
    .then_some(true)
}

/// `Ja, genau.`, but not `Ja, und der Hund ist blind.`
pub(crate) fn is_plain_yes(text: &str) -> bool {
    const FILLERS: [&str; 12] = [
        "das", "es", "alles", "so", "ist", "ganz", "gut", "ok", "okay", "bitte", "danke", "vielen",
    ];
    let is_yes = |word: &String| FILLERS.contains(&word.as_str()) || agreement(word) == Some(true);
    agreement(text) == Some(true) && words(text).iter().all(is_yes)
}

/// `Es stimmt doch alles.`, but not `Das stimmt alles nicht.`
pub(crate) fn all_correct(text: &str) -> bool {
    let words = words(text);
    let has = |options: &[&str]| words.iter().any(|word| options.contains(&word.as_str()));
    has(&["alles"]) && !has(&["nein", "nicht", "falsch", "außer", "ausser", "bis"])
}

/// `Nur den einen.` is 1, `Für 2026.` is 2026. Nothing with two numbers.
pub(crate) fn whole_number(text: &str) -> Option<u32> {
    // `Zwei, das Dach und der Hof.`: the rest only lists what was counted.
    if let Some((number, rest)) = text.split_once(", ") {
        let is_list = words(rest).iter().all(|word| {
            let is_number = NUMBER_WORDS.iter().any(|(name, _)| name == word)
                || word.contains(|c: char| c.is_ascii_digit());
            word == "und" || !is_number && !is_number_doubt(word)
        });
        if is_list && let Some(number) = whole_number(number) {
            return Some(number);
        }
    }
    let words = words(text);
    let is_doubt = |word: &&str| DOUBTS.contains(word) || NUMBER_DOUBTS.contains(word);
    if words.iter().map(String::as_str).any(|word| is_doubt(&word)) {
        return None;
    }
    let mut found = None;
    for word in &words {
        let named = NUMBER_WORDS.iter().find(|(name, _)| name == word);
        let number = match named {
            Some((_, number)) => *number,
            // `2.026` or `2026/27` is a number, but not a clear one.
            None if word.contains(|c: char| c.is_ascii_digit()) => word.parse().ok()?,
            None => continue,
        };
        if found.replace(number).is_some() {
            return None;
        }
    }
    found
}

/// `Der Hund ist am 1. Mai 2020 geboren.` and `1.5.2020`, but not
/// `Mitte Mai 2020` and nothing with two dates or further numbers.
pub(crate) fn date(text: &str) -> Option<NaiveDate> {
    let words = words(text);
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    if words.iter().any(|word| DOUBTS.contains(word)) {
        return None;
    }
    let has_digit = |word: &&str| word.contains(|c: char| c.is_ascii_digit());
    let first = words.iter().position(has_digit)?;
    let (date, rest) = match words.get(first..)? {
        [day, month, year, rest @ ..] if MONTHS.contains(month) => {
            let month = MONTHS.iter().position(|name| name == month)?;
            (day_of(day, &month.checked_add(1)?.to_string(), year)?, rest)
        }
        [single, rest @ ..] => (numeric_date(single)?, rest),
        [] => return None,
    };
    (!rest.iter().any(has_digit)).then_some(date)
}

/// `1.5.2020` or `2020-05-01`.
fn numeric_date(text: &str) -> Option<NaiveDate> {
    if let Some(date) = dates::parse_iso(text) {
        return Some(date);
    }
    let parts: Vec<&str> = text.split('.').collect();
    let [day, month, year] = parts.as_slice() else {
        return None;
    };
    day_of(day, month, year)
}

fn day_of(day: &str, month: &str, year: &str) -> Option<NaiveDate> {
    // Two digits could mean either century.
    if year.len() != 4 {
        return None;
    }
    let (day, month): (u32, u32) = (day.parse().ok()?, month.parse().ok()?);
    dates::parse_iso(&format!("{year}-{month:02}-{day:02}"))
}

/// The only one of the names that occurs as a word, unless something is denied.
pub(crate) fn mentioned<'a>(text: &str, names: &'a [String]) -> Option<&'a str> {
    let words = words(text);
    let is_denied = |word: &String| ["nicht", "kein", "oder"].contains(&word.as_str());
    if words.iter().any(is_denied) {
        return None;
    }
    let mut found = names
        .iter()
        .filter(|name| words.contains(&name.to_lowercase()));
    let name = found.next()?;
    found.next().is_none().then_some(name)
}

/// `Ein Labrador.` names the same as `Labrador`.
pub(crate) fn bare_name(text: &str) -> &str {
    let text = text.trim().trim_end_matches(['.', '!']);
    match text.split_once(' ') {
        Some((first, rest)) if ARTICLES.contains(&first.to_lowercase().as_str()) => rest.trim(),
        _ => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_single_name_in_a_sentence_is_found() {
        let names = ["keine", "assistenzhund", "jagdhund"].map(str::to_owned);
        let found = |text| mentioned(text, &names);
        assert_eq!(found("Ja, als Assistenzhund."), Some("assistenzhund"));
        for text in [
            "Assistenzhund oder Jagdhund",
            "kein Jagdhund",
            "Ja",
            "Jagdhunde",
        ] {
            assert_eq!(found(text), None, "{text}");
        }
    }

    #[test]
    fn agreement_with_a_correction_is_none() {
        for text in ["Ja.", "Stimmt", "Ja, sonst stimmt alles.", "true"] {
            assert_eq!(agreement(text), Some(true), "{text}");
        }
        for text in ["Nein", "Ja, aber er ist tot", "Das stimmt nicht."] {
            assert_eq!(agreement(text), Some(false), "{text}");
        }
        assert_eq!(agreement("Er ist gestorben."), None);
        assert!(is_plain_yes("Ja, das stimmt so."));
        for text in ["Ja, und er ist blind.", "Ja, aber", "Gut", ""] {
            assert!(!is_plain_yes(text), "{text}");
        }
        assert!(all_correct("Es stimmt doch alles."));
        assert!(!all_correct("Das stimmt alles nicht."));
    }

    #[test]
    fn clear_answers_are_read() {
        for text in [
            "Seit dem 1. Mai 2020.",
            "1.5.2020",
            "01.05.2020",
            "2020-05-01",
            "am 1. mai 2020",
            "Der Pudel ist am 1. Mai 2020 geboren.",
        ] {
            assert_eq!(date(text), NaiveDate::from_ymd_opt(2020, 5, 1), "{text}");
        }
        assert_eq!(truth("Ja, privat."), Some(true));
        assert_eq!(truth("Nein, als Verein"), Some(false));
        for text in ["Nur einen.", "Nur den einen.", "1", "Ich halte einen Hund"] {
            assert_eq!(whole_number(text), Some(1), "{text}");
        }
        assert_eq!(whole_number("Für 2026."), Some(2026));
        for (text, number) in [
            ("Das zweite.", Some(2)),
            ("Es ist unser drittes Kind", Some(3)),
            ("Erstes", Some(1)),
            ("Das zweite oder dritte", None),
            ("Das zweite, vielleicht", None),
            ("Das zweite fängt später an", None),
            ("Das letzte", None),
        ] {
            assert_eq!(ordinal(text), number, "{text}");
        }
        assert_eq!(whole_number("Wir sind zu dritt."), Some(3));
        assert_eq!(whole_number("Zwei, das Dach und der Hof."), Some(2));
        for text in [
            "Zwei, bald drei",
            "Zwei, vielleicht mehr",
            "Dach und Hof, zwei oder so",
        ] {
            assert_eq!(whole_number(text), None, "{text}");
        }
        assert_eq!(bare_name("Ein Labrador."), "Labrador");
    }

    #[test]
    fn doubtful_answers_are_not_guessed() {
        for text in [
            "Mitte Mai 2020",
            "etwa 1. Mai 2020",
            "Mai 2020",
            "1. Mai",
            "1.5.20",
            "31.2.2020",
            "1. Mai 2020 oder 2. Mai 2020",
            "Am 1. Mai 2020, geimpft am 2. Mai 2020",
            "kurz nach dem 1. Mai 2020",
            "Anfang des Jahres 2020",
            "",
        ] {
            assert_eq!(date(text), None, "{text}");
        }
        assert_eq!(truth("Ja und nein"), None);
        assert_eq!(truth("Ich wohne dort"), None);
        for text in [
            "zwei oder drei",
            "2.026",
            "2026/27",
            "ein paar",
            "noch einen",
            "-1",
            "keine",
            "einen Pudel und einen Labrador",
            "einen Pudel, einen Labrador",
        ] {
            assert_eq!(whole_number(text), None, "{text}");
        }
    }
}
