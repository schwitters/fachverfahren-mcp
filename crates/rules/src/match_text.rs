//! Maps a person's wording to the values of an enumeration.

use std::collections::{BTreeSet, HashMap};

use crate::error::Problems;
use crate::source::MatchTextSpec;

/// What happens to unknown wordings.
const HUMAN_DECIDES: &str = "human_decides";
const ASK_AGAIN: &str = "ask_again";

/// Wordings that denote exactly one value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchText {
    values: HashMap<String, String>,
    options: Vec<String>,
    other: Option<String>,
    asks_again: bool,
}

impl MatchText {
    pub(crate) fn compile(
        spec: &MatchTextSpec,
        allowed: &[String],
        location: &str,
        problems: &mut Problems,
    ) -> Self {
        if ![HUMAN_DECIDES, ASK_AGAIN].contains(&spec.unmatched.as_str()) {
            problems.add(
                format!("{location}.unmatched"),
                format!("must be `{HUMAN_DECIDES}` or `{ASK_AGAIN}`"),
            );
        }
        let mut values: HashMap<String, String> = HashMap::new();
        for (value, wordings) in spec.synonyms.iter() {
            let place = format!("{location}.synonyms.{value}");
            if !allowed.iter().any(|candidate| candidate == value) {
                problems.add(&place, "is not one of the values");
            }
            for wording in wordings {
                let key = comparable_text(wording);
                if key.is_empty() {
                    problems.add(&place, format!("{wording:?} has no letters"));
                } else if let Some(other) = values.insert(key, value.to_owned()) {
                    problems.add(&place, format!("{wording:?} already denotes `{other}`"));
                }
            }
        }
        let asks_again = spec.unmatched == ASK_AGAIN;
        let first = || {
            let wordings = spec.synonyms.iter();
            wordings.filter_map(|(_, wordings)| wordings.first().cloned())
        };
        let mut options = match &spec.options {
            Some(options) => {
                let place = format!("{location}.options");
                // Without a way out people would pick what is close.
                if !asks_again && spec.other.is_none() {
                    problems.add(&place, "needs `other`");
                }
                check_options(options, &values, asks_again, &place, problems);
                options.clone()
            }
            None if asks_again => first().collect(),
            None => Vec::new(),
        };
        if let Some(other) = &spec.other {
            let place = format!("{location}.other");
            if !asks_again && spec.options.is_none() {
                problems.add(&place, "needs `options`");
            }
            if values.contains_key(&comparable_text(other)) {
                problems.add(&place, format!("{other:?} already denotes a value"));
            }
            options.push(other.clone());
        }
        Self {
            values,
            options,
            other: spec.other.clone(),
            asks_again,
        }
    }

    /// Wordings a person can choose from. If a human decides about unknown
    /// wordings, these are only the most common ones, or none.
    #[must_use]
    pub fn options(&self) -> &[String] {
        &self.options
    }

    /// The option for everything that is not on offer. If a human decides
    /// about unknown wordings, the person then says it in their own words.
    #[must_use]
    pub fn other(&self) -> Option<&str> {
        self.other.as_deref()
    }

    /// Whether the person is asked once more before a human decides.
    #[must_use]
    pub fn asks_again(&self) -> bool {
        self.asks_again
    }

    /// The value a wording denotes, or `None` if it is not clear.
    #[must_use]
    pub fn find(&self, wording: &str) -> Option<&str> {
        self.values
            .get(&comparable_text(wording))
            .map(String::as_str)
    }
}

/// Every option has to be understood. If the options are all there is, every
/// value has to be on offer.
fn check_options(
    options: &[String],
    values: &HashMap<String, String>,
    is_complete: bool,
    place: &str,
    problems: &mut Problems,
) {
    let mut offered = BTreeSet::new();
    for option in options {
        match values.get(&comparable_text(option)) {
            Some(value) => {
                offered.insert(value);
            }
            None => problems.add(place, format!("{option:?} is none of the synonyms")),
        }
    }
    let missing: BTreeSet<&String> = values
        .values()
        .filter(|one| is_complete && !offered.contains(one))
        .collect();
    for value in missing {
        problems.add(place, format!("has nothing for `{value}`"));
    }
}

/// Drops case, accents, spaces, and punctuation; `ä` equals `ae`, `ß` `ss`.
/// Two texts that differ only in this way count as the same wording.
#[must_use]
pub fn comparable_text(text: &str) -> String {
    let mut normalized = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        match c {
            'ä' => normalized.push_str("ae"),
            'ö' => normalized.push_str("oe"),
            'ü' => normalized.push_str("ue"),
            'ß' => normalized.push_str("ss"),
            'á' | 'à' | 'â' | 'ã' | 'å' => normalized.push('a'),
            'é' | 'è' | 'ê' | 'ë' => normalized.push('e'),
            'í' | 'ì' | 'î' | 'ï' => normalized.push('i'),
            'ó' | 'ò' | 'ô' | 'õ' => normalized.push('o'),
            'ú' | 'ù' | 'û' => normalized.push('u'),
            'ñ' => normalized.push('n'),
            'ç' => normalized.push('c'),
            c if c.is_alphanumeric() => normalized.push(c),
            _ => {}
        }
    }
    normalized
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_are_understood_and_complete() {
        let compile = |text: &str| {
            let spec: MatchTextSpec = yaml_serde::from_str(text).unwrap();
            let mut problems = Problems::default();
            let allowed = ["a".to_owned(), "b".to_owned()];
            let compiled = MatchText::compile(&spec, &allowed, "x", &mut problems);
            (compiled.options, format!("{problems:?}"))
        };
        let synonyms = "synonyms: { a: [Eins, Zwei], b: [Drei] }";
        let (options, _) = compile(&format!("unmatched: ask_again\n{synonyms}"));
        assert_eq!(options, ["Eins", "Drei"]);
        let (options, _) = compile(&format!("unmatched: human_decides\n{synonyms}"));
        assert!(options.is_empty());
        let (options, problems) =
            compile(&format!("unmatched: ask_again\nother: Vier\n{synonyms}"));
        assert_eq!(options, ["Eins", "Drei", "Vier"]);
        assert_eq!(problems, "Problems([])");
        let (_, problems) = compile(&format!("unmatched: ask_again\nother: Zwei\n{synonyms}"));
        assert!(problems.contains("already denotes"), "{problems}");
        let (_, problems) = compile(&format!(
            "unmatched: ask_again\noptions: [Zwei, Vier]\n{synonyms}"
        ));
        assert!(
            problems.contains("Vier") && problems.contains("`b`"),
            "{problems}"
        );
    }

    #[test]
    fn common_options_leave_room_for_others() {
        let compile = |text: &str| {
            let text =
                format!("unmatched: human_decides\nsynonyms: {{ a: [Eins], b: [Drei] }}\n{text}");
            let spec: MatchTextSpec = yaml_serde::from_str(&text).unwrap();
            let mut problems = Problems::default();
            let allowed = ["a".to_owned(), "b".to_owned()];
            let compiled = MatchText::compile(&spec, &allowed, "x", &mut problems);
            (compiled.options, format!("{problems:?}"))
        };
        let (options, problems) = compile("options: [Eins]\nother: Andere");
        assert_eq!(options, ["Eins", "Andere"]);
        assert_eq!(problems, "Problems([])");
        for (text, reason) in [
            ("options: [Eins]", "needs `other`"),
            ("other: Andere", "needs `options`"),
            ("options: [Zwei]\nother: Andere", "none of the synonyms"),
        ] {
            assert!(compile(text).1.contains(reason), "{text}");
        }
    }

    #[test]
    fn spelling_variants_are_equal() {
        for (one, other) in [
            ("Mastín Español", "mastin-espanol"),
            ("Schäferhund", "SCHAEFERHUND"),
            ("Pit Bull", "Pitbull"),
            ("Großer Hund ", "grosser hund"),
        ] {
            assert_eq!(comparable_text(one), comparable_text(other));
        }
        assert_ne!(
            comparable_text("Staffordshire"),
            comparable_text("Staffordshire-Mischling")
        );
    }
}
