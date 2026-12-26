//! Takes inputs of a case from a register instead of asking for them.
//!
//! The person only says which object they mean. Whatever the register says
//! about it they have to confirm, like anything the server understood.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use fachverfahren_expr::MissingInput;
use fachverfahren_rules::{Channel, Field, FieldType, FromModel, Input, Outcome, Ruleset};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::case_inputs::{CaseInputs, Stored};
use crate::case_store::Case;
use crate::consensus::{self, Verdict};
use crate::drafting;
use crate::field_value;
use crate::german;
use crate::merge::merge;
use crate::register::{Register, Said, Search};
use crate::register_file::Registers;
use crate::review::Review;
use crate::tool_error::{ErrorCode, ToolError};

/// More would be no help in a question.
const MAX_OPTIONS: usize = 8;

/// Where a value of a case comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Finding {
    /// What the register says, in words.
    pub(crate) statement: String,
    /// The register, its date, and how its source is named.
    pub(crate) origin: String,
}

fn fields(ruleset: &Ruleset) -> impl Iterator<Item = &Field> {
    ruleset.inputs.iter().filter_map(|input| match input {
        Input::Field(field) => Some(field),
        Input::List(_) => None,
    })
}

/// The input that tells which object is meant.
fn identifying<'a>(ruleset: &'a Ruleset, object: &str) -> Option<&'a Field> {
    fields(ruleset).find(|field| field.identifies.as_deref() == Some(object))
}

/// The attribute that holds a missing input, with the input that tells the
/// object and the register, if there is one.
fn source<'a>(
    registers: &'a Registers,
    ruleset: &'a Ruleset,
    missing: &MissingInput,
) -> Option<(&'a FromModel, &'a Field, &'a Register)> {
    if missing.element.is_some() {
        return None;
    }
    let field = fields(ruleset).find(|field| field.name == missing.name)?;
    let from = field.from_model.as_ref()?;
    let register = registers.of(&from.object)?;
    Some((from, identifying(ruleset, &from.object)?, register))
}

/// What the person said to tell the object apart.
fn said(inputs: &CaseInputs, field: &Field) -> Option<String> {
    let stored = inputs.fields.get(&field.name)?;
    stored.value.as_str().map(str::to_owned)
}

/// Evaluates a case. Where a register could answer, the question is which
/// object is meant.
pub(crate) fn evaluate(
    registers: &Registers,
    ruleset: &Ruleset,
    inputs: &CaseInputs,
) -> Result<Verdict, fachverfahren_expr::EvalError> {
    let verdict = consensus::evaluate(ruleset, inputs)?;
    let Verdict::Settled(Outcome::InputsMissing(missing)) = &verdict else {
        return Ok(verdict);
    };
    let Some((_, field, _)) = source(registers, ruleset, missing) else {
        return Ok(verdict);
    };
    if inputs.skipped.contains(&field.name) || said(inputs, field).is_some() {
        return Ok(verdict);
    }
    Ok(Verdict::Settled(Outcome::InputsMissing(MissingInput {
        element: None,
        name: field.name.clone(),
    })))
}

/// Takes from the registers what the result needs and nobody has said.
///
/// Values found earlier are looked up again: the person may mean another
/// object by now, or the result may not need them any more.
pub(crate) fn fill(registers: &Registers, ruleset: &Ruleset, case: &mut Case, today: NaiveDate) {
    let inputs = &mut case.inputs;
    let mut before = BTreeMap::new();
    let is_available = |path: &String| {
        let field = fields(ruleset).find(|field| field.name == *path);
        let from = field.and_then(|field| field.from_model.as_ref());
        from.is_some_and(|from| registers.of(&from.object).is_some())
    };
    let paths: Vec<String> = inputs.found.keys().cloned().collect();
    for path in paths.into_iter().filter(is_available) {
        let finding = inputs.found.remove(&path);
        // Otherwise the person has entered something else.
        if inputs.understood.remove(&path) {
            before.insert(path.clone(), finding);
            inputs.clear_field(&path);
        }
    }
    while let Some((path, finding, value)) = next(registers, ruleset, inputs) {
        let change = Map::from_iter([(path.clone(), value)]);
        let merged = merge(ruleset, Channel::Citizen, inputs, &change, None, today);
        if merged.refused.is_some() || inputs.value(&path).is_none() {
            break;
        }
        let is_known = before.get(&path) == Some(&Some(finding.clone()));
        if !is_known && let Review::Confirmed(paths) = &mut case.review {
            paths.remove(&path);
        }
        inputs.understood.insert(path.clone());
        inputs.found.insert(path, finding);
    }
}

/// The next missing input a register knows.
fn next(
    registers: &Registers,
    ruleset: &Ruleset,
    inputs: &CaseInputs,
) -> Option<(String, Finding, Value)> {
    let Ok(Verdict::Settled(Outcome::InputsMissing(missing))) =
        consensus::evaluate(ruleset, inputs)
    else {
        return None;
    };
    let (from, field, register) = source(registers, ruleset, &missing)?;
    let text = said(inputs, field)?;
    let Search::One(found) = register.search(&text, Said::InAnswer) else {
        return None;
    };
    let value = field_value::plain(found.object.get(&from.attribute)?);
    let day = german::date(register.as_of);
    let finding = Finding {
        statement: register.statement(&found),
        origin: format!("{}, Stand {day}. {}", register.title, register.attribution),
    };
    Some((missing.name, finding, value))
}

/// Notes the object a person mentions in passing; returns whether there is
/// one. An object already known only changes if `may_replace` is set.
pub(crate) fn mention(
    registers: &Registers,
    ruleset: &Ruleset,
    inputs: &mut CaseInputs,
    text: &str,
    may_replace: bool,
) -> bool {
    let mut has_any = false;
    for field in fields(ruleset) {
        let object = field.identifies.as_deref();
        let Some(register) = object.and_then(|object| registers.of(object)) else {
            continue;
        };
        let known = said(inputs, field);
        // Without a finding the person has given the values themselves.
        if known.is_some() && !(may_replace && !inputs.found.is_empty()) {
            continue;
        }
        if let Search::One(found) = register.search(text, Said::InPassing)
            && known.as_ref() != Some(&found.label)
        {
            remember(inputs, field, &found.label);
            has_any = true;
        }
    }
    has_any
}

fn remember(inputs: &mut CaseInputs, field: &Field, text: &str) {
    let stored = Stored {
        value: json!(text),
        channel: Channel::Citizen,
    };
    inputs.set_field(&field.name, stored);
}

/// Whether the question which object is meant was put to use a register.
pub(crate) fn is_about_object(registers: &Registers, field: &Field) -> bool {
    let object = field.identifies.as_deref();
    object.is_some_and(|object| registers.of(object).is_some())
}

/// Takes the answer to the question which object is meant; returns why it was
/// refused. Whoever cannot or will not say is asked for the value instead.
pub(crate) fn take(
    registers: &Registers,
    ruleset: &Ruleset,
    case: &mut Case,
    (field, answer): (&Field, &Value),
    today: NaiveDate,
) -> Option<ToolError> {
    let object = field.identifies.as_deref()?;
    let register = registers.of(object)?;
    let inputs = &mut case.inputs;
    let text = match answer {
        Value::String(text) => text.clone(),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_) => {
            answer.to_string()
        }
    };
    // `Es sind 500 Quadratmeter` answers the question behind this one.
    if take_value(ruleset, inputs, object, (&text, today)) {
        return None;
    }
    let options = match register.search(&text, Said::InAnswer) {
        Search::One(found) => {
            remember(inputs, field, &found.label);
            return None;
        }
        Search::Several(labels) => labels,
        Search::Unknown => Vec::new(),
        Search::Nothing => {
            inputs.skipped.insert(field.name.clone());
            return None;
        }
    };
    if inputs.asked_again.insert(field.name.clone()) {
        return Some(not_found(field, &text, options));
    }
    // Kept, so that the next question can say that there is no such object.
    remember(inputs, field, text.trim());
    None
}

/// What an answer to the question for a value says about the object.
pub(crate) enum Instead {
    /// Nothing; it is an answer to the question.
    Value,
    /// It names another object, which takes the place of the one not found.
    Object,
    /// It is a name with a number, but the register does not know it.
    Refused(ToolError),
}

/// Asked for the area, people may correct the address instead. Its number must
/// not become the area.
pub(crate) fn instead_of_value(
    (registers, ruleset): (&Registers, &Ruleset),
    inputs: &mut CaseInputs,
    missing: &MissingInput,
    answer: &Value,
) -> Instead {
    let Some((_, identifying, register)) = source(registers, ruleset, missing) else {
        return Instead::Value;
    };
    let field = fields(ruleset).find(|field| field.name == missing.name);
    let (Some(field), Some(text)) = (field, answer.as_str()) else {
        return Instead::Value;
    };
    if field_value::is_clearly_measured(field, text) {
        return Instead::Value;
    }
    match register.search(text, Said::InAnswer) {
        Search::One(found) => {
            remember(inputs, identifying, &found.label);
            Instead::Object
        }
        Search::Several(options) => Instead::Refused(not_found(identifying, text, options)),
        Search::Unknown if matches!(field.kind, FieldType::Quantity { .. }) => {
            let question = field_value::field_question(field, Channel::Citizen, &field.name, "");
            let hint = "Das ist nicht verzeichnet. Bitte die Person, den gesuchten Wert selbst zu \
                        nennen, und schicke ihre Antwort als answer mit dieser case_id.";
            let error = ToolError::new(ErrorCode::ValueNotAllowed, hint)
                .field(&field.name)
                .received(answer.clone());
            Instead::Refused(error.next_question(question))
        }
        Search::Unknown | Search::Nothing => Instead::Value,
    }
}

/// Takes the answer as the value itself, if there is only one to be found.
fn take_value(
    ruleset: &Ruleset,
    inputs: &mut CaseInputs,
    object: &str,
    (text, today): (&str, NaiveDate),
) -> bool {
    let is_from = |field: &&Field| {
        let from = field.from_model.as_ref();
        from.is_some_and(|from| from.object == object)
            && matches!(field.kind, FieldType::Quantity { .. })
    };
    let mut values = fields(ruleset).filter(is_from);
    let (Some(field), None) = (values.next(), values.next()) else {
        return false;
    };
    if !field_value::is_clearly_measured(field, text) {
        return false;
    }
    let change = Map::from_iter([(field.name.clone(), json!(text))]);
    let merged = merge(ruleset, Channel::Citizen, inputs, &change, None, today);
    merged.refused.is_none() && inputs.value(&field.name).is_some()
}

/// Asks once more, with a choice if several objects fit.
fn not_found(field: &Field, text: &str, mut options: Vec<String>) -> ToolError {
    let mut question = field_value::field_question(field, Channel::Citizen, &field.name, "");
    options.truncate(MAX_OPTIONS);
    let hint = if options.is_empty() {
        "Dazu ist nichts verzeichnet. Bitte die Person, die Angabe zu prüfen, zum Beispiel die \
         Schreibweise und die Nummer, oder den gesuchten Wert selbst zu nennen."
            .to_owned()
    } else {
        format!(
            "Das trifft auf mehrere zu. Frage die Person, was sie meint: {}?",
            options.join(" oder ")
        )
    };
    if let Some(question) = question.as_object_mut()
        && !options.is_empty()
    {
        question.insert("type".to_owned(), json!("enum"));
        question.insert("options".to_owned(), json!(options));
    }
    let hint = format!("{hint} Schicke ihre Antwort als answer mit dieser case_id.");
    ToolError::new(ErrorCode::ValueNotAllowed, hint)
        .field(&field.name)
        .expected("Text")
        .received(json!(text))
        .next_question(question)
}

/// Says in the question for a value why the register did not help.
pub(crate) fn tell_not_found(
    answer: &mut Map<String, Value>,
    (registers, ruleset): (&Registers, &Ruleset),
    inputs: &CaseInputs,
    verdict: &Verdict,
) {
    let Verdict::Settled(Outcome::InputsMissing(missing)) = verdict else {
        return;
    };
    let Some((_, field, register)) = source(registers, ruleset, missing) else {
        return;
    };
    let question = answer
        .get_mut("next_question")
        .and_then(|next| next.get_mut("question"));
    if let (Some(text), Some(question)) = (said(inputs, field), question) {
        let asked = question.as_str().unwrap_or_default();
        let title = &register.title;
        *question = json!(format!(
            "Zu „{text}“ gibt es im {title} keinen eindeutigen Eintrag. {asked}"
        ));
    }
}

/// Begins the explanation of a result with what came from a register.
pub(crate) fn explain(answer: &mut Map<String, Value>, inputs: &CaseInputs) {
    if !drafting::is_computed(answer) {
        return;
    }
    let Some(Value::Array(steps)) = answer.get_mut("explanation") else {
        return;
    };
    let used = inputs.found.iter();
    let used = used.filter(|(path, _)| inputs.understood.contains(*path));
    let found = used.map(|(_, finding)| {
        let text = format!("{} (Quelle: {})", finding.statement, finding.origin);
        json!({"text": text})
    });
    steps.splice(0..0, found.collect::<Vec<_>>());
}
