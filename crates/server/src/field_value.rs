//! Converts input values between JSON and the types of a ruleset.

use chrono::NaiveDate;
use fachverfahren_expr::Value as ExprValue;
use fachverfahren_rules::{
    Channel, Field, FieldType, Given, Input, InputError, ListInput, MatchText, Question,
    comparable_text,
};
use rust_decimal::Decimal;
use serde_json::{Number, Value, json};

use crate::case_inputs::MAX_LIST_LENGTH;
use crate::german;
use crate::period::{self, Period};
use crate::tool_error::ErrorCode;
use crate::wording;

/// Longest accepted text, in characters.
const MAX_TEXT_LENGTH: usize = 200;

/// Significant digits that survive the way through a JSON number.
const EXACT_DIGITS: usize = 15;

/// Converts a value to the form in which it is stored.
///
/// Models write numbers and truth values as text now and then; that is
/// accepted as long as it is unambiguous.
pub(crate) fn accept(
    field: &Field,
    channel: Channel,
    value: &Value,
    today: NaiveDate,
) -> Result<Value, ErrorCode> {
    let text = match value {
        Value::String(text) => text.trim().to_owned(),
        Value::Number(number) => number.to_string(),
        Value::Bool(value) => value.to_string(),
        Value::Null | Value::Array(_) | Value::Object(_) => return Err(ErrorCode::InvalidFormat),
    };
    if text.chars().count() > MAX_TEXT_LENGTH {
        return Err(ErrorCode::InvalidFormat);
    }
    let text = match &field.kind {
        FieldType::Bool => wording::truth(&text).map_or(text, |value| value.to_string()),
        FieldType::Quantity { integer: true, .. } if value.is_string() => {
            let number = wording::whole_number(&text);
            number.ok_or(ErrorCode::InvalidFormat)?.to_string()
        }
        FieldType::Quantity { .. } => number(&text, value).ok_or(ErrorCode::InvalidFormat)?,
        FieldType::Enum(enumeration) => {
            let text = wording::bare_name(&text).to_owned();
            let same = |known: &&String| comparable_text(known) == comparable_text(&text);
            let known = enumeration.values.iter().find(same).cloned();
            // The staff may use the values themselves or any clear wording.
            let by_wording = || {
                let match_text = enumeration.match_text.as_ref()?;
                let found = match_text.find(&text).map(str::to_owned);
                found.filter(|_| channel == Channel::Caseworker)
            };
            // `Ja, als Assistenzhund.`
            let by_mention = || {
                let is_plain = enumeration.match_text.is_none();
                let found = is_plain.then(|| wording::mentioned(&text, &enumeration.values))?;
                found.map(str::to_owned)
            };
            let known = known.filter(|_| !is_worded(field, channel));
            known
                .or_else(by_wording)
                .or_else(by_mention)
                .unwrap_or(text)
        }
        FieldType::Date { .. } => return time(field, channel, &text, today),
        FieldType::Text { .. } => text,
    };
    match field.accept(channel, &text) {
        Ok(Given::Value(value)) if !is_worded(field, channel) => Ok(plain(&value)),
        // The wording is kept; the ruleset classifies it at every evaluation.
        Ok(_) => Ok(json!(text)),
        Err(InputError::NotAllowed) => Err(ErrorCode::FieldNotAllowed),
        Err(InputError::Invalid(_)) if matches!(field.kind, FieldType::Enum(_)) => {
            Err(ErrorCode::ValueNotAllowed)
        }
        Err(InputError::Invalid(_)) => Err(ErrorCode::InvalidFormat),
    }
}

/// A day, or for a citizen the period in which it lies.
fn time(field: &Field, channel: Channel, text: &str, today: NaiveDate) -> Result<Value, ErrorCode> {
    let named = || period::in_answer(text, today).map(|time| time.period);
    let period = Period::parse(text).or_else(named);
    let period = period.ok_or(ErrorCode::InvalidFormat)?;
    if period.first != period.last && channel != Channel::Citizen {
        return Err(ErrorCode::InvalidFormat);
    }
    for day in [period.first, period.last] {
        match field.accept(channel, &day.to_string()) {
            Ok(_) => {}
            Err(InputError::NotAllowed) => return Err(ErrorCode::FieldNotAllowed),
            Err(InputError::Invalid(_)) => return Err(ErrorCode::InvalidFormat),
        }
    }
    Ok(json!(period.stored()))
}

/// The period stored for a date, or `None` if the day is known.
pub(crate) fn stored_period(field: &Field, stored: &Value) -> Option<Period> {
    let is_date = matches!(field.kind, FieldType::Date { .. });
    stored.as_str().filter(|_| is_date).and_then(Period::parse)
}

/// Reads a stored value again, or `None` if this ruleset does not accept it.
/// The first day stands for a period.
pub(crate) fn restore(field: &Field, channel: Channel, stored: &Value) -> Option<Given> {
    if let Some(period) = stored_period(field, stored) {
        return field.accept(channel, &period.first.to_string()).ok();
    }
    let text = match stored.as_str() {
        Some(text) => text.to_owned(),
        None => stored.to_string(),
    };
    field.accept(channel, &text).ok()
}

/// Unifies the decimal separator; `None` if the number is ambiguous.
fn number(text: &str, original: &Value) -> Option<String> {
    let digits = text.chars().filter(char::is_ascii_digit).count();
    if original.is_f64() && digits > EXACT_DIGITS {
        return None;
    }
    if text.contains(',') {
        return (!text.contains('.')).then(|| text.replace(',', "."));
    }
    // German readers take "1.800" for 1800.
    let grouped = original.is_string()
        && text
            .rsplit_once('.')
            .is_some_and(|(_, last)| last.len() == 3);
    (!grouped).then(|| text.to_owned())
}

/// Reads the number of elements of a list.
pub(crate) fn list_length(value: &Value) -> Option<usize> {
    let length = match value.as_str() {
        Some(text) => usize::try_from(wording::whole_number(text)?).ok()?,
        None => usize::try_from(value.as_u64()?).ok()?,
    };
    (length <= MAX_LIST_LENGTH).then_some(length)
}

/// Whether a person describes the value in their own words.
fn is_worded(field: &Field, channel: Channel) -> bool {
    channel == Channel::Citizen
        && matches!(&field.kind, FieldType::Enum(enumeration) if enumeration.match_text.is_some())
}

/// Whether the ruleset cannot map a person's words to a value.
pub(crate) fn is_unknown_wording(field: &Field, text: &str) -> bool {
    let match_text = match &field.kind {
        FieldType::Enum(enumeration) => enumeration.match_text.as_ref(),
        FieldType::Bool
        | FieldType::Date { .. }
        | FieldType::Quantity { .. }
        | FieldType::Text { .. } => None,
    };
    match_text.is_some_and(|known| known.find(wording::bare_name(text)).is_none())
}

/// Whether the ruleset wants the person asked again about an unknown wording.
pub(crate) fn asks_again(field: &Field) -> bool {
    matches!(&field.kind, FieldType::Enum(enumeration)
        if enumeration.match_text.as_ref().is_some_and(MatchText::asks_again))
}

/// Whether an answer names a day only in relation to today.
pub(crate) fn is_relative(field: &Field, answer: &Value, today: NaiveDate) -> bool {
    let time = answer
        .as_str()
        .and_then(|text| period::in_answer(text, today));
    field.from_text.is_some()
        && matches!(field.kind, FieldType::Date { .. })
        && time.is_some_and(|time| time.is_relative)
}

/// The value without unit. A number that JSON cannot hold exactly is text.
pub(crate) fn plain(value: &ExprValue) -> Value {
    match value {
        ExprValue::Bool(value) => json!(value),
        ExprValue::Text(text) => json!(text),
        ExprValue::Date(day) => json!(day.to_string()),
        ExprValue::Quantity(number, _) => json_number(*number),
        ExprValue::Months(year) => json!(year),
    }
}

fn json_number(number: Decimal) -> Value {
    let text = number.normalize().to_string();
    match text.parse::<Number>() {
        Ok(number) if number.to_string() == text => Value::Number(number),
        _ => Value::String(text),
    }
}

/// The type as the model sees it.
fn type_name(field: &Field, channel: Channel) -> &'static str {
    match &field.kind {
        FieldType::Bool => "bool",
        FieldType::Date { .. } => "date",
        FieldType::Quantity { .. } => "number",
        FieldType::Text { .. } => "text",
        FieldType::Enum(_) if is_worded(field, channel) => "text",
        FieldType::Enum(_) => "enum",
    }
}

/// Describes the accepted values for the model.
pub(crate) fn expected(input: &Input, channel: Channel) -> String {
    let Input::Field(field) = input else {
        return format!("Anzahl, höchstens {MAX_LIST_LENGTH}");
    };
    match &field.kind {
        FieldType::Bool => "ja oder nein".to_owned(),
        FieldType::Date { min, max } => {
            let range = range(min.map(german::date), max.map(german::date));
            format!("Datum mit Tag, Monat und Jahr{range}")
        }
        FieldType::Quantity {
            unit,
            min,
            max,
            integer,
        } => {
            let kind = if *integer {
                "ganze Zahl"
            } else {
                "Zahl mit Dezimalpunkt"
            };
            let show = |number: Decimal| number.normalize().to_string();
            let range = range(min.map(show), max.map(show));
            if unit.is_none() {
                format!("{kind}{range}")
            } else {
                format!("{kind}{range}, in {unit}")
            }
        }
        FieldType::Text { .. } => format!("Text mit höchstens {MAX_TEXT_LENGTH} Zeichen"),
        FieldType::Enum(_) if is_worded(field, channel) => "Text".to_owned(),
        FieldType::Enum(enumeration) => format!("einer von: {}", enumeration.values.join(", ")),
    }
}

fn range(min: Option<String>, max: Option<String>) -> String {
    match (min, max) {
        (Some(min), Some(max)) => format!(" von {min} bis {max}"),
        (Some(min), None) => format!(" ab {min}"),
        (None, Some(max)) => format!(" bis {max}"),
        (None, None) => String::new(),
    }
}

/// The question for a field; `prefix` names the list element.
pub(crate) fn field_question(field: &Field, channel: Channel, path: &str, prefix: &str) -> Value {
    let example = field.question.example.as_ref().map(|text| {
        // Shown to people, who should not have to learn a date format.
        if let (FieldType::Date { .. }, Some(day)) = (&field.kind, wording::date(text)) {
            return json!(german::date(day));
        }
        // Only times depend on the present day.
        let today = NaiveDate::default();
        accept(field, channel, &json!(text), today).unwrap_or_else(|_| json!(text))
    });
    let mut question = json!({
        "field": path,
        "type": type_name(field, channel),
        "question": worded_question(&field.question, prefix),
        "example": example,
    });
    if type_name(field, channel) == "enum"
        && let FieldType::Enum(enumeration) = &field.kind
        && let Some(question) = question.as_object_mut()
    {
        question.insert("options".to_owned(), json!(enumeration.values.as_ref()));
    }
    question
}

/// The question for the number of elements of a list.
pub(crate) fn list_question(list: &ListInput) -> Value {
    let example = list.question.example.as_ref();
    json!({
        "field": list.name,
        "type": "number",
        "question": worded_question(&list.question, ""),
        "example": example.and_then(|text| text.parse::<usize>().ok()),
    })
}

fn worded_question(question: &Question, prefix: &str) -> String {
    format!("{prefix}{}", question.text.as_deref().unwrap_or_default())
}
