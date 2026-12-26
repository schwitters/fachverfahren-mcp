//! Which service is meant, if a word such as `Betreuung` leaves it open.
//!
//! The model picks a service silently in such a case, so the server asks. The
//! words are listed in the rulesets.

use fachverfahren_rules::{Ruleset, comparable_text};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// The question takes the place of one about an input.
pub(crate) const FIELD: &str = "service";

const HINT: &str = "Stelle der Person jetzt diese Frage und warte auf ihre Antwort; wähle nicht \
selbst. Schicke ihre Antwort als answer mit dieser case_id. Der Server ordnet sie dem richtigen \
Verfahren zu. Meint sie etwas ganz anderes, rufe evaluate ohne case_id neu auf.";

/// What a case remembers of the choice between services.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Choice {
    /// The person was asked; this is what they had written before.
    Pending {
        message: String,
        services: Vec<String>,
    },
    /// The service of the case holds, whatever the model sends.
    Settled,
}

/// The services between which the text leaves open which one is meant, or
/// none if it is clear enough.
pub(crate) fn open<'a>(rulesets: &[&'a Ruleset], service: &str, text: &str) -> Vec<&'a Ruleset> {
    let words = words(text);
    let sharing: Vec<&Ruleset> = rulesets
        .iter()
        .copied()
        .filter(|one| mentions(&words, &one.header.shared_words))
        .collect();
    let is_among = sharing.iter().any(|one| one.header.id == service);
    if sharing.len() < 2 || !is_among {
        return Vec::new();
    }
    match named(&sharing, text) {
        Some(one) if one.header.id == service => Vec::new(),
        Some(_) | None => sharing,
    }
}

/// The only service the text names, by its name or one of its own words.
pub(crate) fn named<'a>(rulesets: &[&'a Ruleset], text: &str) -> Option<&'a Ruleset> {
    let answer = comparable_text(text);
    let exact = |one: &&&Ruleset| comparable_text(&one.header.name) == answer;
    if let Some(one) = rulesets.iter().find(exact) {
        return Some(one);
    }
    let words = words(text);
    let mut found = rulesets
        .iter()
        .filter(|one| mentions(&words, &one.header.own_words));
    let one = found.next()?;
    found.next().is_none().then_some(*one)
}

/// The question to the person.
pub(crate) fn question(rulesets: &[&Ruleset]) -> Map<String, Value> {
    let names: Vec<&str> = rulesets
        .iter()
        .map(|one| one.header.name.as_str())
        .collect();
    let question = json!({
        "field": FIELD,
        "type": "text",
        "question": format!("Worum geht es: {}?", names.join(" oder ")),
        "options": names,
    });
    Map::from_iter([
        ("status".to_owned(), json!("inputs_missing")),
        ("next_question".to_owned(), question),
        ("inputs_so_far".to_owned(), json!({})),
        ("hint".to_owned(), json!(HINT)),
    ])
}

pub(crate) fn words(text: &str) -> Vec<String> {
    let words = text.split(|c: char| !c.is_alphanumeric());
    words.map(comparable_text).collect()
}

/// `Kita` is also found in `Kitaplatz`.
pub(crate) fn mentions(words: &[String], wanted: &[String]) -> bool {
    wanted.iter().any(|wanted| {
        let wanted = comparable_text(wanted);
        words.iter().any(|word| word.contains(&wanted))
    })
}
