//! Converts input values between JSON and the types of a ruleset.

use chrono::NaiveDate;
use fachverfahren_expr::{Unit, Value as ExprValue, times};
use fachverfahren_rules::{
    Channel, Field, FieldType, Given, Input, InputError, ListInput, MatchText, Question,
    comparable_text,
};
use rust_decimal::Decimal;
use serde_json::{Number, Value, json};

use crate::case_inputs::MAX_LIST_LENGTH;
use crate::clock;
use crate::german;
use crate::period::{self, Period, Time};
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
            let number = wording::whole_number(&text).or_else(|| wording::ordinal(&text));
            number.ok_or(ErrorCode::InvalidFormat)?.to_string()
        }
        FieldType::Quantity { unit, .. } => measured(&text, unit)
            .filter(|_| value.is_string())
            .or_else(|| number(&text, value))
            .ok_or(ErrorCode::InvalidFormat)?,
        FieldType::Enum(enumeration) => {
            let is_whole = match_text(field).is_some_and(|known| known.find(&text).is_some());
            let bare = wording::bare_name(&text).to_owned();
            let whole = text.trim_end_matches(['.', '!']).to_owned();
            let text = if is_whole { whole } else { bare };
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
        FieldType::Time => {
            let time = clock::in_answer(&text).ok_or(ErrorCode::InvalidFormat)?;
            times::written(time)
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
    let named = || {
        let time = period::in_answer(text, today)?;
        Some(meant(field, &time).unwrap_or(time.period))
    };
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

/// The period a time stands for in this field, or `None` if it does not fit.
/// Without a year it is the last one, or else the next one: `ab Februar`.
pub(crate) fn meant(field: &Field, time: &Time) -> Option<Period> {
    let fits = |period: &Period| {
        [period.first, period.last]
            .iter()
            .all(|day| field.accept(Channel::Citizen, &day.to_string()).is_ok())
    };
    let next = || time.period.a_year_later().filter(|_| time.is_year_open);
    Some(time.period)
        .filter(fits)
        .or_else(|| next().filter(fits))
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

/// Whether a text is clearly a quantity, not a name with a number: it names the
/// unit, or nothing but the number.
pub(crate) fn is_clearly_measured(field: &Field, text: &str) -> bool {
    let FieldType::Quantity { unit, .. } = &field.kind else {
        return false;
    };
    let words = || text.split_whitespace();
    let is_digit = |c: char| c.is_ascii_digit() || ".,".contains(c);
    let names_unit =
        words().any(|word| german::is_name_of(word.trim_start_matches(is_digit), unit));
    let introduces = |word: &str| {
        let word = word.trim_matches(|c: char| !c.is_alphanumeric());
        word.chars().all(is_digit) || wording::introduces_number(&word.to_lowercase())
    };
    names_unit || words().all(introduces)
}

/// `100 m²` or `Das waren 4.321,50 Euro.`, if nothing casts doubt on it.
fn measured(text: &str, unit: &Unit) -> Option<String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let has_digit = |word: &&str| word.contains(|c: char| c.is_ascii_digit());
    let Some(index) = words.iter().position(has_digit) else {
        return spoken(&words, unit);
    };
    let (before, rest) = words.split_at_checked(index)?;
    let (amount, behind) = rest.split_first()?;
    let is_doubt = |word: &&str| wording::is_number_doubt(&word.to_lowercase());
    if before.iter().any(is_doubt) {
        return None;
    }
    let is_digit = |c: char| c.is_ascii_digit() || ".,".contains(c);
    // `200 Euro pro m2` is one amount, although it has two numbers.
    let tail = [&[amount.trim_start_matches(is_digit)], behind].concat();
    if german::is_rate_name(tail.join(" ").trim(), unit) {
        let digits = amount.trim_end_matches(|c: char| !c.is_ascii_digit());
        let end = digits.find(|c| !is_digit(c)).unwrap_or(digits.len());
        return amount_of(digits.get(..end)?, true);
    }
    if behind.iter().any(has_digit) {
        return None;
    }
    let amount = amount.trim_end_matches(['.', '!', '€']);
    let symbol = amount.trim_start_matches(is_digit);
    let digits = amount.strip_suffix(symbol)?;
    let named = [
        Some(symbol).filter(|one| !one.is_empty()),
        behind.first().copied(),
    ];
    let is_unit = |name: &str| german::is_name_of(name, unit);
    if !named.into_iter().flatten().all(is_unit) {
        return None;
    }
    // A bare `1.800` could also mean 1.8, but not in euros.
    let is_money = german::is_name_of("€", unit);
    amount_of(digits, is_money || named != [None, None])
}

/// Reads `4.321,50`; whether `1.800` has thousands has to be clear.
fn amount_of(digits: &str, is_clear: bool) -> Option<String> {
    let (whole, fraction) = digits.split_once(',').unwrap_or((digits, ""));
    let mut groups = whole.split('.');
    let first = groups.next()?;
    let mut others = groups.peekable();
    let is_clear = is_clear || digits.contains(',');
    if others.peek().is_some() && (!is_clear || !(1..=3).contains(&first.len())) {
        return None;
    }
    let mut number = first.to_owned();
    for group in others {
        if group.len() != 3 {
            return None;
        }
        number.push_str(group);
    }
    if !fraction.is_empty() {
        number.push('.');
        number.push_str(fraction);
    }
    Some(number)
}

/// `anderthalb Stunden`; the unit has to follow, as `ein` is mostly an article.
fn spoken(words: &[&str], unit: &Unit) -> Option<String> {
    let plain = |word: &&str| {
        let word = word.trim_matches(|c: char| !c.is_alphanumeric());
        word.to_lowercase()
    };
    if words
        .iter()
        .any(|word| wording::is_number_doubt(&plain(word)))
    {
        return None;
    }
    let is_unit = |word: &&str| {
        german::is_name_of(word.trim_end_matches(|c: char| !c.is_alphanumeric()), unit)
    };
    let mut found = words
        .iter()
        .zip(words.iter().skip(1))
        .filter(|(_, name)| is_unit(name))
        .filter_map(|(amount, _)| wording::amount_word(&plain(amount)));
    let amount = found.next()?;
    found.next().is_none().then_some(amount)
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

fn match_text(field: &Field) -> Option<&MatchText> {
    match &field.kind {
        FieldType::Enum(enumeration) => enumeration.match_text.as_ref(),
        FieldType::Bool
        | FieldType::Date { .. }
        | FieldType::Time
        | FieldType::Quantity { .. }
        | FieldType::Text { .. } => None,
    }
}

/// Whether the ruleset cannot map a person's words to a value.
pub(crate) fn is_unknown_wording(field: &Field, text: &str) -> bool {
    match_text(field).is_some() && !is_known_wording(field, text)
}

/// Whether the ruleset maps a person's words to a value.
pub(crate) fn is_known_wording(field: &Field, text: &str) -> bool {
    let find = |known: &MatchText| {
        known.find(text).is_some() || known.find(wording::bare_name(text)).is_some()
    };
    match_text(field).is_some_and(find)
}

/// Whether the person chose that none of the common options fits.
pub(crate) fn is_other(field: &Field, text: &str) -> bool {
    let other = match_text(field).and_then(MatchText::other);
    other.is_some_and(|other| comparable_text(other) == comparable_text(text))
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
        ExprValue::Time(time) => json!(times::written(*time)),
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
        FieldType::Time => "time",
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
        FieldType::Time => "Uhrzeit".to_owned(),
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
        if let (FieldType::Time, Some(time)) = (&field.kind, times::parse(text)) {
            return json!(german::value(&ExprValue::Time(time)));
        }
        // Only dates depend on the present day.
        let today = NaiveDate::default();
        accept(field, channel, &json!(text), today).unwrap_or_else(|_| json!(text))
    });
    let mut question = json!({
        "field": path,
        "type": type_name(field, channel),
        "question": worded_question(&field.question, prefix),
        "example": example,
    });
    if let (FieldType::Enum(enumeration), Some(question)) = (&field.kind, question.as_object_mut())
    {
        let options = match &enumeration.match_text {
            Some(match_text) if is_worded(field, channel) => match_text.options(),
            Some(_) | None => enumeration.values.as_ref(),
        };
        if !options.is_empty() {
            question.insert("options".to_owned(), json!(options));
        }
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

#[cfg(test)]
mod tests {
    use fachverfahren_rules::Catalog;

    use super::*;

    #[test]
    fn every_choice_offered_is_accepted() {
        let rulesets = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../verfahren");
        let mut count = 0_usize;
        for ruleset in Catalog::load(&rulesets).unwrap().rulesets {
            for input in &ruleset.inputs {
                let fields = match input {
                    Input::Field(field) => std::slice::from_ref(field),
                    Input::List(list) => list.fields.as_slice(),
                };
                for field in fields {
                    let question = field_question(field, Channel::Citizen, &field.name, "");
                    for option in question["options"].as_array().into_iter().flatten() {
                        // It stands for none of the values.
                        if option.as_str().is_some_and(|one| is_other(field, one)) {
                            continue;
                        }
                        let accepted =
                            accept(field, Channel::Citizen, option, NaiveDate::default());
                        assert!(accepted.is_ok(), "{}: {option}", field.name);
                        let stored = restore(field, Channel::Citizen, option);
                        assert!(
                            matches!(stored, Some(Given::Value(_))),
                            "{}: {option}",
                            field.name
                        );
                        count += 1;
                    }
                }
            }
        }
        assert!(count > 80, "{count}");
    }

    #[test]
    fn numbers_may_have_their_unit() {
        let read = |text: &str, unit: &str| measured(text, &Unit::parse(unit).unwrap());
        for (text, amount) in [
            ("Anderthalb Stunden.", Some("1.5")),
            ("Etwa zwei Stunden", None),
            ("Wir brauchen zwei Stunden, bitte", Some("2")),
            ("zweieinhalb", None),
            ("Zwei Stunden oder drei Stunden", None),
        ] {
            assert_eq!(read(text, "h").as_deref(), amount, "{text}");
        }
        for (text, unit, number) in [
            ("100 m²", "m2", "100"),
            ("100m²", "m2", "100"),
            ("Das Dach hat 85,5 Quadratmeter.", "m2", "85.5"),
            ("4.000 Euro", "EUR", "4000"),
            ("4.321,50 €", "EUR", "4321.50"),
            ("12€", "EUR", "12"),
            ("1.800 qm", "m2", "1800"),
            ("200 Euro", "EUR/m2", "200"),
            (
                "Das waren 1.200,50 Euro pro Quadratmeter.",
                "EUR/m2",
                "1200.50",
            ),
            ("200 € je m2", "EUR/m2", "200"),
            ("185€/m²", "EUR/m2", "185"),
        ] {
            assert_eq!(read(text, unit).as_deref(), Some(number), "{text}");
        }
        for (text, unit) in [
            ("100 Meter", "m2"),
            ("über 100 m²", "m2"),
            ("100 oder 120 m²", "m2"),
            ("4.32.1 Euro", "EUR"),
            ("50 Cent", "EUR"),
            ("1.800", "m2"),
            ("viel", "EUR"),
            ("200 Euro pro Jahr", "EUR/m2"),
            ("200 Quadratmeter", "EUR/m2"),
            ("200 Euro und 3 Cent", "EUR/m2"),
        ] {
            assert_eq!(read(text, unit), None, "{text}");
        }
    }
}
