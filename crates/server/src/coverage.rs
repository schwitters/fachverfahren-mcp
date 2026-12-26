//! Says clearly that there is no service for a request.
//!
//! Without this, a model picks the service that comes closest, and the person
//! is asked about something they did not mean.

use fachverfahren_rules::{FieldType, Input, Ruleset, comparable_text};
use serde_json::{Value, json};

use crate::choice;

const HINT: &str = "Gib answer_text wieder. Nenne keinen Betrag und erkläre nichts aus eigenem Wissen. \
Rufe evaluate dazu nicht noch einmal auf.";

/// Whether the text names something the ruleset is known not to cover.
pub(crate) fn names_other_matter(ruleset: &Ruleset, text: &str) -> bool {
    choice::mentions(&choice::words(text), &ruleset.header.not_covered)
}

/// Whether the person picked the option that none of the others fits.
pub(crate) fn is_none_of_the_options(ruleset: &Ruleset, answer: &str) -> bool {
    let answer = comparable_text(answer);
    let fields = ruleset.inputs.iter().flat_map(|input| match input {
        Input::Field(field) => std::slice::from_ref(field),
        Input::List(list) => list.fields.as_slice(),
    });
    let mut others = fields.filter_map(|field| {
        let FieldType::Enum(enumeration) = &field.kind else {
            return None;
        };
        // Elsewhere the person goes on in their own words.
        let match_text = enumeration.match_text.as_ref()?;
        match_text.other().filter(|_| match_text.asks_again())
    });
    others.any(|other| comparable_text(other) == answer)
}

/// For a case nobody can compute here.
const NO_SERVICE: &str = "Dafür gibt es hier kein Verfahren.";

/// For a search without a result, which may have been about a word.
pub(crate) const NO_INFORMATION: &str = "Dazu gibt es hier keine Auskunft.";

/// What the person is told, with everything there is.
pub(crate) fn text(beginning: &str, rulesets: &[&Ruleset]) -> String {
    let names: Vec<&str> = rulesets
        .iter()
        .map(|one| one.header.name.as_str())
        .collect();
    format!("{beginning} Verfügbar sind: {}.", names.join(", "))
}

pub(crate) fn answer(rulesets: &[&Ruleset]) -> Value {
    json!({
        "status": "not_covered",
        "answer_text": text(NO_SERVICE, rulesets),
        "hint": HINT,
        "binding": false,
    })
}
