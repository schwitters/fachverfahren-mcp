//! What the server may take from free text for an input.

use crate::error::Problems;
use crate::field_type::FieldType;
use crate::match_text::comparable_text;
use crate::source::{Channel, FieldSpec, FromTextSpec};

/// Stands for the value in a statement.
const PLACEHOLDER: &str = "{}";

/// Allows the server to look for an input in what a person writes.
///
/// Whatever it finds, the person has to confirm.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FromText {
    statement: String,
    cues: Vec<String>,
    unless: Vec<String>,
    several_wordings: bool,
}

impl FromText {
    pub(crate) fn compile(
        spec: &FieldSpec,
        kind: Option<&FieldType>,
        location: &str,
        problems: &mut Problems,
    ) -> Option<Self> {
        let place = format!("{location}.from_text");
        let FromTextSpec {
            statement,
            cues,
            unless,
            several_wordings,
        } = spec.from_text.as_ref()?;
        if statement.matches(PLACEHOLDER).count() != 1 {
            problems.add(&place, "`statement` needs `{}` exactly once");
        }
        if !spec.channel.contains(&Channel::Citizen) {
            problems.add(&place, "is only for the channel `citizen`");
        }
        // Times and the wordings of `match_text` speak for themselves.
        let needs_cues = match kind {
            None | Some(FieldType::Date { .. } | FieldType::Quantity { integer: true, .. }) => true,
            Some(FieldType::Time) => false,
            Some(FieldType::Enum(one)) if one.match_text.is_some() => false,
            Some(_) => {
                problems.add(
                    &place,
                    "is only for dates, times, whole numbers, lists, and `match_text`",
                );
                return None;
            }
        };
        if needs_cues == cues.is_empty() {
            problems.add(
                &place,
                "dates, numbers, and lists need `cues`; times and `match_text` take none",
            );
        }
        let comparable =
            |words: &[String]| words.iter().map(|word| comparable_text(word)).collect();
        Some(Self {
            statement: statement.clone(),
            cues: comparable(cues),
            unless: comparable(unless),
            several_wordings: *several_wordings,
        })
    }

    /// Whether different wordings of the same value may stand for one thing:
    /// `mein Haus … das Grundstück`. Two breeds, however, are two dogs.
    #[must_use]
    pub fn allows_several_wordings(&self) -> bool {
        self.several_wordings
    }

    /// Tells the person what was understood.
    #[must_use]
    pub fn statement(&self, value: &str) -> String {
        self.statement.replace(PLACEHOLDER, value)
    }

    /// Whether a word shows that a value next to it belongs to this input.
    #[must_use]
    pub fn is_cue(&self, word: &str) -> bool {
        self.cues.contains(&comparable_text(word))
    }

    /// Whether a word makes everything found for this input doubtful.
    #[must_use]
    pub fn is_excluded_by(&self, word: &str) -> bool {
        self.unless.contains(&comparable_text(word))
    }
}
