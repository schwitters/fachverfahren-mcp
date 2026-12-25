//! Maps a person's wording to the values of an enumeration.

use std::collections::HashMap;

use crate::error::Problems;
use crate::source::MatchTextSpec;

/// What happens to unknown wordings.
const HUMAN_DECIDES: &str = "human_decides";
const ASK_AGAIN: &str = "ask_again";

/// Wordings that denote exactly one value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchText {
    values: HashMap<String, String>,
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
        Self {
            values,
            asks_again: spec.unmatched == ASK_AGAIN,
        }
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
    use super::comparable_text;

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
