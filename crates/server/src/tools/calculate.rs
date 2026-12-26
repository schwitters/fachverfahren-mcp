//! `calculate`: side calculations on numbers named in the conversation.

use std::sync::Arc;

use fachverfahren_expr::{ExprError, Expression, Value as ExprValue, times};
use rmcp::model::{JsonObject, Tool};
use serde::Deserialize;
use serde_json::{Value, json};

use super::arguments;
use crate::german;
use crate::tool_error::{ErrorCode, ToolError};

pub(crate) const NAME: &str = "calculate";

const DESCRIPTION: &str = "Rechnet einen Ausdruck exakt aus. \
Benutze es für jede Nebenrechnung mit Zahlen, die im Gespräch vorkommen, auch für einfache und für jeden Zwischenschritt. Rechne nie selbst. \
Schreibe mehrere Schritte in einen Ausdruck, z. B. (15 + 30) / 12. \
Benutze es nicht, um eine Steuer, Gebühr oder Frist zu bestimmen; dafür gibt es evaluate. \
Gib danach answer_text unverändert wieder.";

const EXPRESSION_DESCRIPTION: &str = "Ausdruck mit + - * / und Klammern. \
Zahlen mit Dezimalpunkt und ohne Tausenderpunkt, z. B. 1800 oder 12.5. \
Einheiten sind erlaubt, z. B. 120 EUR + 240 EUR oder 120 EUR / 12. \
Runden mit round(x, 2), außerdem min(a, b), max(a, b), ceil(x), floor(x).";

const LANGUAGE_HINT: &str = "Erlaubt sind Zahlen mit Dezimalpunkt wie 12.5, + - * / und Klammern, \
Einheiten wie EUR, day, month, year, m2 und die Funktionen round(x, 2), min(a, b), max(a, b), ceil(x), floor(x). \
Korrigiere den Ausdruck und rufe calculate erneut auf.";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    expression: String,
}

pub(crate) fn definition() -> Tool {
    let mut schema = JsonObject::new();
    schema.insert("type".to_owned(), json!("object"));
    schema.insert(
        "properties".to_owned(),
        json!({"expression": {"type": "string", "description": EXPRESSION_DESCRIPTION}}),
    );
    schema.insert("required".to_owned(), json!(["expression"]));
    schema.insert("additionalProperties".to_owned(), json!(false));
    Tool::new_with_raw(NAME, Some(DESCRIPTION.into()), Arc::new(schema))
}

pub(crate) fn call(input: JsonObject) -> Result<Value, ToolError> {
    let Arguments { expression } =
        arguments(input, "expression: Text, z. B. \"120 EUR + 240 EUR\"")?;
    if let Some(number) = ambiguous_thousands(&expression) {
        let plain = number.replace('.', "");
        return Err(invalid(&expression)
            .expected(format!("{number} ist mehrdeutig: {plain} oder {number}0"))
            .hint(format!(
                "Schreibe {plain}, wenn der Punkt Tausender trennt, sonst {number}0. Rufe calculate erneut auf."
            )));
    }
    let value = Expression::parse(&expression)
        .and_then(|parsed| parsed.evaluate())
        .map_err(|error| rejected(&expression, &error))?;
    if let ExprValue::Months(_) = value {
        return Err(invalid(&expression).expected("ein Ausdruck mit einem einzelnen Ergebnis"));
    }
    let answer = german::value(&value);
    let mut result = json!({
        "expression": expression,
        "result": plain_result(&value),
        "answer_text": format!("Das Ergebnis ist {answer}."),
        "note": "Eigene Rechnung, keine Auskunft über eine Steuer oder Gebühr.",
        "binding": false,
    });
    if let ExprValue::Quantity(_, unit) = &value
        && !unit.is_none()
        && let Some(fields) = result.as_object_mut()
    {
        fields.insert("unit".to_owned(), json!(unit.to_string()));
    }
    Ok(result)
}

/// Numbers are text, because JSON numbers may pass through floating point.
fn plain_result(value: &ExprValue) -> Value {
    match value {
        ExprValue::Bool(value) => json!(value),
        ExprValue::Text(text) => json!(text),
        ExprValue::Date(date) => json!(date.to_string()),
        ExprValue::Time(time) => json!(times::written(*time)),
        ExprValue::Quantity(number, _) => json!(number.normalize().to_string()),
        ExprValue::Months(year) => json!(year),
    }
}

/// Finds a number such as `1.800`, which German readers take for 1800.
fn ambiguous_thousands(expression: &str) -> Option<&str> {
    expression
        .split(|c: char| !(c.is_alphanumeric() || c == '.' || c == '_'))
        .find(|word| {
            let Some((whole, fraction)) = word.split_once('.') else {
                return false;
            };
            let all_digits = |text: &str| text.chars().all(|c| c.is_ascii_digit());
            (1..=3).contains(&whole.len())
                && !whole.starts_with('0')
                && fraction.len() == 3
                && all_digits(whole)
                && all_digits(fraction)
        })
}

fn invalid(expression: &str) -> ToolError {
    ToolError::new(ErrorCode::InvalidExpression, LANGUAGE_HINT)
        .field("expression")
        .received(json!(expression))
}

fn rejected(expression: &str, error: &ExprError) -> ToolError {
    let answer = invalid(expression).expected(explanation(error));
    match error {
        ExprError::UnknownName { .. }
        | ExprError::AmbiguousName { .. }
        | ExprError::NotAList { .. }
        | ExprError::NotAnInput { .. }
        | ExprError::UnknownTable { .. } => answer.hint(
            "calculate kennt keine Felder und Beträge eines Regelsatzes. \
             Setze die Zahlen ein oder benutze evaluate.",
        ),
        ExprError::DivisionByZero => {
            answer.hint("Prüfe die Zahlen. Für diese Rechnung gibt es kein Ergebnis.")
        }
        ExprError::TooLong { .. }
        | ExprError::TooDeep { .. }
        | ExprError::TooManyOperators { .. }
        | ExprError::UnexpectedCharacter { .. }
        | ExprError::InvalidNumber { .. }
        | ExprError::InvalidDate { .. }
        | ExprError::InvalidTime { .. }
        | ExprError::UnterminatedText { .. }
        | ExprError::UnexpectedToken { .. }
        | ExprError::UnexpectedEnd
        | ExprError::NotAnAllowedValue { .. }
        | ExprError::UnknownFunction { .. }
        | ExprError::ArgumentCount { .. }
        | ExprError::Incompatible { .. }
        | ExprError::WrongType { .. }
        | ExprError::Overflow
        | ExprError::NotAWholeNumber { .. }
        | ExprError::DateOutOfRange => answer,
    }
}

fn explanation(error: &ExprError) -> String {
    match error {
        ExprError::TooLong { .. }
        | ExprError::TooDeep { .. }
        | ExprError::TooManyOperators { .. } => {
            "ein kürzerer Ausdruck, notfalls in mehreren Schritten".to_owned()
        }
        ExprError::UnexpectedCharacter { found, .. } => {
            format!("ein Ausdruck ohne das Zeichen {found}")
        }
        ExprError::InvalidNumber { text, .. } => format!("eine gültige Zahl statt {text}"),
        ExprError::InvalidDate { text, .. } => format!("ein Tag, den es gibt, statt {text}"),
        ExprError::InvalidTime { text, .. } => {
            format!("eine Uhrzeit von 00:00 bis 23:59 statt {text}")
        }
        ExprError::UnterminatedText { .. } => "ein schließendes Anführungszeichen".to_owned(),
        ExprError::UnexpectedToken { found, .. } => {
            format!("ein Ausdruck, in dem {found} nicht an dieser Stelle steht")
        }
        ExprError::UnexpectedEnd => "ein vollständiger Ausdruck".to_owned(),
        ExprError::UnknownName { name, .. }
        | ExprError::AmbiguousName { name, .. }
        | ExprError::NotAList { name, .. }
        | ExprError::NotAnInput { name, .. }
        | ExprError::UnknownTable { name, .. } => format!("eine Zahl statt des Namens {name}"),
        ExprError::NotAnAllowedValue { value, .. } => format!("ein erlaubter Wert statt {value}"),
        ExprError::UnknownFunction { name, .. } => format!("eine bekannte Funktion statt {name}"),
        ExprError::ArgumentCount {
            function, expected, ..
        } => format!("{function} mit {expected} Werten"),
        ExprError::Incompatible { left, right, .. } => {
            format!("gleiche Einheiten auf beiden Seiten statt {left} und {right}")
        }
        ExprError::WrongType { found, .. } => format!("ein passender Wert statt {found}"),
        ExprError::DivisionByZero => "ein Teiler ungleich null".to_owned(),
        ExprError::Overflow => "kleinere Zahlen".to_owned(),
        ExprError::NotAWholeNumber { found } => format!("eine passende ganze Zahl statt {found}"),
        ExprError::DateOutOfRange => "ein Datum zwischen den Jahren 1 und 9999".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(expression: &str) -> Result<Value, ToolError> {
        let mut input = JsonObject::new();
        input.insert("expression".to_owned(), json!(expression));
        call(input)
    }

    #[test]
    fn answers_carry_exact_result_and_german_text() {
        let answer = run("120 EUR + 240 EUR").unwrap();
        assert_eq!(answer["result"], "360");
        assert_eq!(answer["unit"], "EUR");
        assert_eq!(answer["answer_text"], "Das Ergebnis ist 360 Euro.");
        assert_eq!(answer["binding"], false);
        assert!(run("3 * 4").unwrap().get("unit").is_none());
    }

    #[test]
    fn thousands_separators_are_not_guessed() {
        for text in ["1.800 / 12", "round(12.500, 0)", "1.800 EUR"] {
            let error = run(text).unwrap_err();
            assert_eq!(error.error, ErrorCode::InvalidExpression, "{text}");
            assert!(error.hint.contains("Tausender"), "{text}");
        }
        for text in ["1.8", "0.125 * 8", "1.8000", "1234.567", "12.50"] {
            assert!(run(text).is_ok(), "{text}");
        }
    }

    #[test]
    fn errors_tell_the_model_how_to_continue() {
        let error = run("jahressteuer / 12").unwrap_err();
        assert!(error.hint.contains("evaluate"));
        assert_eq!(error.details.received, Some(json!("jahressteuer / 12")));
        assert!(run("12,5 * 2").unwrap_err().hint.contains("Dezimalpunkt"));
        for text in ["sum(hunde, 1)", "lookup(tabelle, 1)", "is_set(rasse)"] {
            assert!(run(text).unwrap_err().hint.contains("evaluate"), "{text}");
        }
        assert!(run("months_of(2026)").is_err());
        assert!(run("1 / 0").unwrap_err().hint.contains("kein Ergebnis"));
    }

    #[test]
    fn wrong_arguments_are_explained() {
        let error = call(JsonObject::new()).unwrap_err();
        assert_eq!(error.error, ErrorCode::InvalidFormat);
        assert!(error.details.expected.unwrap().contains("expression"));
    }
}
