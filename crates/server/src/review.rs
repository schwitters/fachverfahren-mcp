//! Has the person confirm what a calculation assumes, before the first result.
//!
//! Whether a remark such as "the dog died in August" reaches the server is up
//! to the model. So the server states its assumptions and asks about them. If
//! one is wrong, it asks which, and then for the value itself.

use std::collections::BTreeSet;

use chrono::NaiveDate;
use fachverfahren_rules::{Channel, Ruleset, comparable_text};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::answer::ASK_THE_PERSON;
use crate::assumptions::{self, Assumption, Basis, telling_words};
use crate::case_store::Case;
use crate::merge::merge;
use crate::tool_error::{ErrorCode, ToolError};
use crate::wording;

/// Stand in for field names in questions and errors.
const FIELD: &str = "annahmen";
const WRONG_FIELD: &str = "falsche_annahme";

/// The way back for somebody who said no by mistake.
const ALL_CORRECT: &str = "Es stimmt doch alles.";

const CORRECT_THEM: &str = "Widerspricht eine Annahme dem, was die Person schon gesagt hat, trage ihre \
Angabe stattdessen sofort in inputs unter dem Feld aus not_given nach.";

/// How far the person is with the assumptions of a case.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Review {
    /// Not confirmed yet.
    #[default]
    Open,
    /// Something is wrong, but not yet known what.
    Doubted,
    /// The assumption about this field is wrong.
    Wrong(String),
    /// The assumptions about these fields are right.
    Confirmed(BTreeSet<String>),
}

/// Whether the person still has to confirm an assumption.
pub(crate) fn is_pending(review: &Review, assumed: &[Assumption<'_>]) -> bool {
    match review {
        Review::Confirmed(paths) => assumed.iter().any(|one| !paths.contains(one.path())),
        Review::Open | Review::Doubted | Review::Wrong(_) => !assumed.is_empty(),
    }
}

/// The question that takes the place of the result.
pub(crate) fn question(review: &Review, assumed: &[Assumption<'_>]) -> Map<String, Value> {
    let next = match review {
        Review::Doubted => json!({
            "field": WRONG_FIELD,
            "type": "enum",
            "question": format!("Was davon stimmt nicht? {}", options(assumed).join(" ")),
            "options": options(assumed),
        }),
        Review::Wrong(path) if let Some(one) = find(assumed, path) => {
            one.subject().question(path, one.prefix())
        }
        Review::Open | Review::Wrong(_) | Review::Confirmed(_) => json!({
            "field": FIELD,
            "type": "bool",
            "question": format!("{} Stimmt das?", told(assumed)),
        }),
    };
    let listed: Vec<Value> = assumed.iter().map(Assumption::for_the_model).collect();
    Map::from_iter([
        ("status".to_owned(), json!("inputs_missing")),
        ("next_question".to_owned(), next),
        ("not_given".to_owned(), json!(listed)),
        (
            "hint".to_owned(),
            json!(format!("{ASK_THE_PERSON} {CORRECT_THEM}")),
        ),
    ])
}

/// What was understood, and what is assumed beyond that.
fn told(assumed: &[Assumption<'_>]) -> String {
    let parts = [
        ("Ich habe verstanden", Basis::Understood),
        ("Ich habe nachgesehen", Basis::Found),
        ("Ich gehe davon aus", Basis::NotGiven),
    ];
    let parts = parts.into_iter().filter_map(|(start, basis)| {
        let sentences = assumptions::sentences(assumed, basis);
        (!sentences.is_empty()).then(|| format!("{start}: {}", sentences.join(" ")))
    });
    parts.collect::<Vec<_>>().join(" ")
}

/// Takes the person's answer to [`question`]; returns why it was refused.
pub(crate) fn take(
    ruleset: &Ruleset,
    case: &mut Case,
    answer: &Value,
    today: NaiveDate,
) -> Option<ToolError> {
    let text = match answer {
        Value::String(text) => text.clone(),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_) => {
            answer.to_string()
        }
    };
    let assumed = assumptions::find(ruleset, &case.inputs);
    let confirmed = || Review::Confirmed(assumed.iter().map(|one| one.path().to_owned()).collect());
    let next = match &case.review {
        Review::Wrong(path) if find(&assumed, path).is_some() => {
            let change = Map::from_iter([(path.clone(), answer.clone())]);
            let merged = merge(
                ruleset,
                Channel::Citizen,
                &mut case.inputs,
                &change,
                None,
                today,
            );
            let is_correct = wording::all_correct(&text)
                || chosen(&assumed, &text).is_some_and(|one| one.path() == path);
            // Repeating the assumption is the way back after a mistake.
            if merged.refused.is_some() && !is_correct {
                return merged.refused;
            }
            // From now on it is what the person entered.
            case.inputs.understood.remove(path);
            case.inputs.found.remove(path);
            // The person may have named one of several wrong assumptions.
            Review::Open
        }
        Review::Doubted if wording::all_correct(&text) => confirmed(),
        Review::Doubted => match chosen(&assumed, &text) {
            Some(one) => Review::Wrong(one.path().to_owned()),
            None => return Some(not_an_option(&assumed, answer)),
        },
        Review::Open | Review::Wrong(_) | Review::Confirmed(_) => match wording::agreement(&text) {
            Some(true) => confirmed(),
            // Often they say right away what is wrong.
            Some(false) => match chosen(&assumed, &text) {
                Some(one) => Review::Wrong(one.path().to_owned()),
                None => Review::Doubted,
            },
            None => return Some(unclear(answer)),
        },
    };
    case.review = next;
    None
}

fn find<'a, 'b>(assumed: &'b [Assumption<'a>], path: &str) -> Option<&'b Assumption<'a>> {
    assumed.iter().find(|one| one.path() == path)
}

fn options(assumed: &[Assumption<'_>]) -> Vec<String> {
    let labels = assumed.iter().map(Assumption::label);
    labels.chain([ALL_CORRECT.to_owned()]).collect()
}

/// The only assumption the text can mean: the option itself, or the only one
/// of which the text has a telling word.
fn chosen<'a, 'b>(assumed: &'b [Assumption<'a>], text: &str) -> Option<&'b Assumption<'a>> {
    let wanted = telling_words(text);
    let is_option = |one: &&Assumption<'_>| telling_words(&one.label()) == wanted;
    let mut options = assumed.iter().filter(is_option);
    if let (Some(one), None) = (options.next(), options.next()) {
        return Some(one);
    }
    let mut found: Vec<_> = assumed
        .iter()
        .filter(|one| {
            own_words(assumed, one)
                .iter()
                .any(|word| wanted.contains(word))
        })
        .collect();
    // The same assumption about several elements: which one did they name?
    if found.len() > 1 {
        let text = comparable_text(text);
        found.retain(|one| {
            let name = comparable_text(one.prefix().trim_end_matches([':', ' ']));
            !name.is_empty() && text.contains(&name)
        });
    }
    match found.as_slice() {
        [one] => Some(one),
        _ => None,
    }
}

/// The words of an assumption and the synonyms of its field, without those
/// that other assumptions contain as well.
fn own_words(assumed: &[Assumption<'_>], one: &Assumption<'_>) -> BTreeSet<String> {
    let mut own = one.words();
    for other in assumed
        .iter()
        .filter(|other| other.subject().name() != one.subject().name())
    {
        for word in other.words() {
            own.remove(&word);
        }
    }
    own
}

fn not_an_option(assumed: &[Assumption<'_>], answer: &Value) -> ToolError {
    ToolError::new(
        ErrorCode::ValueNotAllowed,
        "Schicke als answer die Annahme aus expected, die nach den Worten der Person nicht stimmt. \
         Ist unklar, welche gemeint ist, frage die Person.",
    )
    .field(WRONG_FIELD)
    .expected(options(assumed).join(" "))
    .received(answer.clone())
}

fn unclear(answer: &Value) -> ToolError {
    ToolError::new(
        ErrorCode::InvalidFormat,
        "Frage die Person, ob die Annahmen stimmen, und schicke ihr Ja oder Nein als answer. Hat sie \
         etwas anderes angegeben, trage es in inputs unter dem Feld aus not_given nach.",
    )
    .field(FIELD)
    .expected("ja oder nein")
    .received(answer.clone())
}
