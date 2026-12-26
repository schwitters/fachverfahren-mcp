//! Merges the inputs of one call into a case.

use chrono::NaiveDate;
use fachverfahren_expr::Element;
use fachverfahren_rules::{Channel, Field, FieldType, Input, ListInput, Ruleset};
use serde_json::{Map, Value, json};

use crate::case_inputs::{CaseInputs, FieldPath, ListConflict, Stored, item_path, means_unknown};
use crate::field_value;
use crate::tool_error::{ErrorCode, ToolError};

/// What became of the changes in one call.
#[derive(Debug, Default)]
pub(crate) struct Merged {
    /// The first refused input.
    pub(crate) refused: Option<ToolError>,
    /// Paths that name no field.
    pub(crate) ignored: Vec<String>,
}

/// What a path addresses.
enum Target<'a> {
    Field(&'a Field),
    List(&'a ListInput),
    Item(&'a ListInput, usize),
    ItemField(&'a ListInput, usize, &'a Field),
}

/// Applies all acceptable changes.
///
/// Valid inputs are kept even if another one in the same call is refused.
/// Otherwise the model, which sends only new inputs, would lose them.
/// Unknown fields are skipped, not refused: models cannot guess field names,
/// and the next question tells them the right one. `asked` is the list element
/// the last question was about.
pub(crate) fn merge(
    ruleset: &Ruleset,
    channel: Channel,
    inputs: &mut CaseInputs,
    changes: &Map<String, Value>,
    asked: Option<&Element>,
    today: NaiveDate,
) -> Merged {
    let mut merged = Merged::default();
    let mut changes = flatten(changes, inputs, asked, &mut merged);
    for (path, _) in &mut changes {
        let known = FieldPath::parse(path).is_some_and(|parsed| find(ruleset, &parsed).is_some());
        if !known && let Some(tidy) = tidy_path(ruleset, inputs, asked, path) {
            *path = tidy;
        }
    }
    // List lengths come first, so that paths can address new elements.
    changes.sort_by_key(|(path, _)| path.contains('['));
    for (path, value) in changes {
        let parsed = FieldPath::parse(&path);
        let Some(target) = parsed.and_then(|parsed| find(ruleset, &parsed)) else {
            merged.ignored.push(path);
            continue;
        };
        if let Err(error) = apply(inputs, (channel, today), &path, &target, &value) {
            merged.refused.get_or_insert(error);
        }
    }
    merged
}

/// Turns nested lists into flat paths and tidies the keys.
fn flatten(
    changes: &Map<String, Value>,
    inputs: &CaseInputs,
    asked: Option<&Element>,
    merged: &mut Merged,
) -> Vec<(String, Value)> {
    let mut flat = Vec::new();
    for (key, value) in changes {
        // Some models send the quotes of the example as part of the key.
        let key = key.trim().trim_matches('"');
        let known = inputs.list_length(key);
        let parsed = nested_text(value);
        let value = parsed.as_ref().unwrap_or(value);
        let items: Vec<(usize, &Map<String, Value>)> = match value {
            Value::Array(items) if known.is_none_or(|known| known <= items.len()) => {
                flat.push((key.to_owned(), json!(items.len())));
                let items = items.iter().enumerate();
                items
                    .filter_map(|(index, item)| Some((index, item.as_object()?)))
                    .collect()
            }
            Value::Array(items) => match items.as_slice() {
                [Value::Object(item)] => element_of(key, item, known, asked),
                _ => Vec::new(),
            },
            Value::Object(item) => element_of(key, item, known, asked),
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {
                flat.push((key.to_owned(), value.clone()));
                continue;
            }
        };
        if items.is_empty() && known.is_some() {
            merged.refused.get_or_insert_with(|| no_element(key, value));
        } else if items.is_empty() && value.is_object() {
            merged.ignored.push(key.to_owned());
        }
        for (index, item) in items {
            for (field, value) in item {
                flat.push((item_path(key, index, field), value.clone()));
            }
        }
    }
    flat
}

/// Some models send a nested list as text: `"{\"0\": {…}}"`.
fn nested_text(value: &Value) -> Option<Value> {
    let text = value.as_str()?.trim();
    let is_nested = text.starts_with(['{', '[']);
    is_nested.then(|| serde_json::from_str(text).ok()).flatten()
}

/// Finds the path meant by a key such as `hunde__0__rasse`, `hunde.0.rasse`,
/// or just `rasse`. Only a key that fits exactly one field is accepted.
fn tidy_path(
    ruleset: &Ruleset,
    inputs: &CaseInputs,
    asked: Option<&Element>,
    key: &str,
) -> Option<String> {
    let key = letters(key);
    let mut found = Vec::new();
    for input in &ruleset.inputs {
        let list = match input {
            Input::Field(field) => {
                if letters(&field.name) == key {
                    found.push(field.name.clone());
                }
                continue;
            }
            Input::List(list) => list,
        };
        let rest = key.strip_prefix(&letters(&list.name)).unwrap_or(&key);
        let name = rest.trim_start_matches(|c: char| c.is_ascii_digit());
        let Some(field) = list
            .fields
            .iter()
            .find(|field| letters(&field.name) == name)
        else {
            continue;
        };
        let index = match rest.strip_suffix(name) {
            Some("") | None => position(&list.name, inputs.list_length(&list.name), asked)?,
            Some(digits) => digits.parse().ok()?,
        };
        found.push(item_path(&list.name, index, &field.name));
    }
    match found.as_slice() {
        [path] => Some(path.clone()),
        _ => None,
    }
}

/// A name without punctuation and case.
fn letters(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// The element that fields without a position belong to: the only one, or the
/// one the last question was about. Guessing further could overwrite inputs.
fn position(list: &str, known: Option<usize>, asked: Option<&Element>) -> Option<usize> {
    match (known?, asked) {
        (1, _) => Some(0),
        (_, Some(element)) if element.list == list => Some(element.index),
        _ => None,
    }
}

/// Finds out which element fields without a position belong to.
fn element_of<'a>(
    list: &str,
    item: &'a Map<String, Value>,
    known: Option<usize>,
    asked: Option<&Element>,
) -> Vec<(usize, &'a Map<String, Value>)> {
    // {"0": {...}, "1": {...}}
    let numbered: Option<Vec<_>> = item
        .iter()
        .map(|(key, value)| Some((key.trim_matches('"').parse().ok()?, value.as_object()?)))
        .collect();
    if let Some(numbered) = numbered.filter(|numbered| !numbered.is_empty()) {
        return numbered;
    }
    let index = position(list, known, asked);
    index.map(|index| (index, item)).into_iter().collect()
}

fn find<'a>(ruleset: &'a Ruleset, path: &FieldPath) -> Option<Target<'a>> {
    let list = |name: &str| match ruleset.input(name) {
        Some(Input::List(list)) => Some(list),
        Some(Input::Field(_)) | None => None,
    };
    match path {
        FieldPath::Field(name) => match ruleset.input(name)? {
            Input::Field(field) => Some(Target::Field(field)),
            Input::List(list) => Some(Target::List(list)),
        },
        FieldPath::Item { list: name, index } => Some(Target::Item(list(name)?, *index)),
        FieldPath::ItemField {
            list: name,
            index,
            field,
        } => {
            let list = list(name)?;
            let field = list.fields.iter().find(|item| item.name == *field)?;
            Some(Target::ItemField(list, *index, field))
        }
    }
}

fn apply(
    inputs: &mut CaseInputs,
    (channel, today): (Channel, NaiveDate),
    path: &str,
    target: &Target<'_>,
    value: &Value,
) -> Result<(), ToolError> {
    let channels = match target {
        Target::Field(field) | Target::ItemField(_, _, field) => &field.channels,
        Target::List(list) | Target::Item(list, _) => &list.channels,
    };
    if !channels.contains(&channel) {
        return Err(field_not_allowed(path));
    }
    if means_unknown(value) && !is_wording(target, value) {
        return Ok(());
    }
    if channel == Channel::Citizen && is_settled(inputs, target, value) {
        return Err(settled(path));
    }
    let changed = match target {
        Target::Field(field) => {
            match stored(field, (channel, today), path, value)? {
                Some(value) => inputs.set_field(&field.name, value),
                None => inputs.clear_field(&field.name),
            }
            Ok(())
        }
        Target::ItemField(list, index, field) => {
            let value = stored(field, (channel, today), path, value)?;
            inputs.set_item_field(&list.name, *index, &field.name, value)
        }
        Target::List(list) if value.is_null() => {
            inputs.clear_field(&list.name);
            Ok(())
        }
        Target::List(list) => match field_value::list_length(value) {
            Some(length) => inputs.set_list_length(&list.name, length),
            None => return Err(list_refused(list, channel, path, value)),
        },
        Target::Item(list, index) if value.is_null() => inputs.remove_item(&list.name, *index),
        Target::Item(list, _) => return Err(list_refused(list, channel, path, value)),
    };
    changed.map_err(|conflict| list_conflict(path, value, &conflict))
}

/// Whether the ruleset itself knows a value such as `keine Angabe`.
fn is_wording(target: &Target<'_>, value: &Value) -> bool {
    let field = match target {
        Target::Field(field) | Target::ItemField(_, _, field) => field,
        Target::List(_) | Target::Item(..) => return false,
    };
    value
        .as_str()
        .is_some_and(|text| field_value::is_known_wording(field, text))
}

/// Whether the change would undo something the staff have entered.
fn is_settled(inputs: &CaseInputs, target: &Target<'_>, value: &Value) -> bool {
    let by_staff = |stored: &Stored| stored.channel == Channel::Caseworker;
    let items = |list: &ListInput| inputs.lists.get(&list.name).into_iter().flatten();
    match target {
        Target::Field(field) => inputs.fields.get(&field.name).is_some_and(by_staff),
        Target::ItemField(list, index, field) => items(list)
            .nth(*index)
            .and_then(|item| item.get(&field.name))
            .is_some_and(by_staff),
        // Other lengths never drop inputs.
        Target::List(list) => {
            value.is_null() && items(list).flat_map(|item| item.values()).any(by_staff)
        }
        Target::Item(list, index) => items(list)
            .nth(*index)
            .is_some_and(|item| item.values().any(by_staff)),
    }
}

/// The value to store, or `None` to clear the field.
fn stored(
    field: &Field,
    (channel, today): (Channel, NaiveDate),
    path: &str,
    value: &Value,
) -> Result<Option<Stored>, ToolError> {
    if value.is_null() {
        return Ok(None);
    }
    match field_value::accept(field, channel, value, today) {
        Ok(value) => {
            // Models like to fill in "false" for findings nobody made. That
            // is what the ruleset assumes anyway, so it is no finding. In the
            // name of a citizen it would bypass confirming the assumptions.
            let is_finding = !field.channels.contains(&Channel::Citizen);
            let is_unsure = is_finding || channel == Channel::Citizen;
            let default = field.default.as_ref().map(field_value::plain);
            let says_nothing = is_unsure && default.as_ref() == Some(&value);
            Ok((!says_nothing).then_some(Stored { value, channel }))
        }
        Err(ErrorCode::FieldNotAllowed) => Err(field_not_allowed(path)),
        Err(code) => {
            let input = Input::Field(field.clone());
            Err(refused(code, &input, channel, path, value))
        }
    }
}

fn list_refused(list: &ListInput, channel: Channel, path: &str, value: &Value) -> ToolError {
    let input = Input::List(list.clone());
    refused(ErrorCode::InvalidFormat, &input, channel, path, value)
}

fn refused(
    code: ErrorCode,
    input: &Input,
    channel: Channel,
    path: &str,
    received: &Value,
) -> ToolError {
    let expected = field_value::expected(input, channel);
    let (question, is_date, is_number) = match input {
        Input::Field(field) => (
            &field.question.text,
            matches!(field.kind, FieldType::Date { .. }),
            matches!(field.kind, FieldType::Quantity { .. }),
        ),
        Input::List(list) => (&list.question.text, false, true),
    };
    let is_time = matches!(input, Input::Field(field) if field.kind == FieldType::Time);
    let ask = match question {
        Some(question) if is_date => format!(
            "Frage die Person nach dem genauen Tag: „{question} Bitte nennen Sie den genauen Tag.“"
        ),
        Some(question) if is_number => format!(
            "Frage die Person nach der Zahl: „{question} Bitte antworten Sie mit einer Zahl.“"
        ),
        Some(question) if is_time => format!(
            "Frage die Person nach der Uhrzeit: „{question} Bitte nennen Sie eine genaue Uhrzeit.“"
        ),
        Some(question) => format!("Frage die Person: „{question}“"),
        None => "Frage die Person danach.".to_owned(),
    };
    // The sentence of a decision can name several values; the server must not
    // guess which one the staff mean.
    let ask = if channel == Channel::Caseworker && code == ErrorCode::ValueNotAllowed {
        format!(
            "Hat die Sachbearbeitung schon entschieden, schicke als answer nur die Bezeichnung, \
             für die sie sich entschieden hat, ohne den Satz darum herum. Sonst: {ask}"
        )
    } else {
        ask
    };
    let question = match input {
        Input::Field(field) => field_value::field_question(field, channel, path, ""),
        Input::List(list) => field_value::list_question(list),
    };
    ToolError::new(
        code,
        format!("{ask} Rufe danach evaluate mit dieser case_id erneut auf. Die übrigen Angaben sind gespeichert."),
    )
    .field(path)
    .expected(expected)
    .received(received.clone())
    .next_question(question)
}

fn no_element(list: &str, received: &Value) -> ToolError {
    ToolError::new(
        ErrorCode::ListConflict,
        format!(
            "Es ist nicht klar, zu welchem Eintrag die Angabe gehört. Schicke sie sofort noch einmal \
             mit Nummer im Schlüssel: \"{list}[0].…\" für den ersten, \"{list}[1].…\" für den zweiten."
        ),
    )
    .field(list)
    .received(received.clone())
}

fn field_not_allowed(path: &str) -> ToolError {
    ToolError::new(
        ErrorCode::FieldNotAllowed,
        "Diese Angabe trägt nur die Sachbearbeitung ein. Lass sie weg und rufe evaluate \
         mit dieser case_id erneut auf. Die übrigen Angaben sind gespeichert.",
    )
    .field(path)
}

fn settled(path: &str) -> ToolError {
    ToolError::new(
        ErrorCode::FieldNotAllowed,
        "Das hat die Sachbearbeitung festgestellt, nur sie kann es ändern. Sage das der Person. \
         Die übrigen Angaben sind gespeichert.",
    )
    .field(path)
}

fn list_conflict(path: &str, received: &Value, conflict: &ListConflict) -> ToolError {
    let list = path.split('[').next().unwrap_or(path);
    let hint = match conflict {
        ListConflict::WouldLoseInputs => format!(
            "Zu mehr Einträgen liegen schon Angaben vor. Frage, welcher Eintrag wegfällt, \
             und schicke für den ersten \"{list}[0]\": null, für den zweiten \"{list}[1]\": null."
        ),
        ListConflict::BehindEnd => format!(
            "So viele Einträge gibt es nicht. Schicke \"{list}\" mit der Anzahl \
             zusammen mit dieser Angabe. Ist die Anzahl nicht bekannt, frage danach."
        ),
    };
    ToolError::new(ErrorCode::ListConflict, hint)
        .field(path)
        .received(received.clone())
}
