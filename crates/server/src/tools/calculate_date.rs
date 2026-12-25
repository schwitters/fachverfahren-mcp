//! `calculate_date`: calendar questions on dates named in the conversation.

use std::sync::Arc;

use chrono::NaiveDate;
use fachverfahren_expr::dates::{self, DateUnit};
use fachverfahren_expr::{BaseUnit, ExprError, Unit, Value as ExprValue};
use rmcp::model::{JsonObject, Tool};
use serde::Deserialize;
use serde_json::{Value, json};

use super::arguments;
use crate::german;
use crate::tool_error::{ErrorCode, ToolError};

pub(crate) const NAME: &str = "calculate_date";

const DESCRIPTION: &str = "Rechnet mit Kalendertagen. \
Benutze es für jede Datumsrechnung und um das heutige Datum zu erfahren. Rechne nie selbst. \
Benutze es nicht für Fristen und Zeiträume einer Steuer oder Gebühr; dafür gibt es evaluate. \
Gib danach answer_text unverändert wieder.";

const OPERATION_DESCRIPTION: &str = "date_add: date um amount unit verschieben. \
days_between und months_between: Abstand von date bis date2. \
month_end: letzter Tag des Monats von date. today: heutiges Datum.";

const ARGUMENTS: &str = "operation, dazu date (YYYY-MM-DD), amount (ganze Zahl), \
unit (day, month oder year) und date2 (YYYY-MM-DD), je nach operation";

const DATE_FORMAT: &str = "Datum als YYYY-MM-DD";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Operation {
    DateAdd,
    DaysBetween,
    MonthsBetween,
    MonthEnd,
    Today,
}

/// Arguments an operation does not need are accepted and ignored.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    operation: Operation,
    date: Option<String>,
    amount: Option<Value>,
    unit: Option<String>,
    date2: Option<String>,
}

pub(crate) fn definition() -> Tool {
    let mut schema = JsonObject::new();
    schema.insert("type".to_owned(), json!("object"));
    schema.insert(
        "properties".to_owned(),
        json!({
            "operation": {
                "type": "string",
                "enum": ["date_add", "days_between", "months_between", "month_end", "today"],
                "description": OPERATION_DESCRIPTION,
            },
            "date": {"type": "string", "description": DATE_FORMAT},
            "amount": {
                "type": "integer",
                "description": "Nur für date_add. Negativ rechnet zurück.",
            },
            "unit": {
                "type": "string",
                "enum": ["day", "month", "year"],
                "description": "Nur für date_add.",
            },
            "date2": {
                "type": "string",
                "description": "Nur für days_between und months_between: das zweite Datum als YYYY-MM-DD.",
            },
        }),
    );
    schema.insert("required".to_owned(), json!(["operation"]));
    schema.insert("additionalProperties".to_owned(), json!(false));
    Tool::new_with_raw(NAME, Some(DESCRIPTION.into()), Arc::new(schema))
}

pub(crate) fn call(input: JsonObject, today: NaiveDate) -> Result<Value, ToolError> {
    let input: Arguments = arguments(input, ARGUMENTS)?;
    let first = || date("date", input.date.as_deref());
    let second = || date("date2", input.date2.as_deref());
    match input.operation {
        Operation::Today => Ok(date_answer(
            today,
            &format!("Heute ist der {}.", german::date(today)),
        )),
        Operation::MonthEnd => {
            let start = first()?;
            let end = dates::month_end(start).map_err(|error| out_of_range(&error))?;
            let text = format!("Der letzte Tag des Monats ist der {}.", german::date(end));
            Ok(date_answer(end, &text))
        }
        Operation::DateAdd => {
            let start = first()?;
            let amount = amount(input.amount.as_ref())?;
            let unit = unit(input.unit.as_deref())?;
            let moved = dates::add(start, amount, unit).map_err(|error| out_of_range(&error))?;
            let text = format!("Das ist der {}.", german::date(moved));
            Ok(date_answer(moved, &text))
        }
        Operation::DaysBetween => {
            let (from, to) = (first()?, second()?);
            Ok(distance_answer(
                dates::days_between(from, to),
                BaseUnit::Day,
                from,
                to,
            ))
        }
        Operation::MonthsBetween => {
            let (from, to) = (first()?, second()?);
            let months = dates::months_between(from, to).map_err(|error| out_of_range(&error))?;
            Ok(distance_answer(months.into(), BaseUnit::Month, from, to))
        }
    }
}

fn date_answer(date: NaiveDate, text: &str) -> Value {
    json!({"result": date.to_string(), "answer_text": text, "binding": false})
}

fn distance_answer(distance: i64, unit: BaseUnit, from: NaiveDate, to: NaiveDate) -> Value {
    let quantity = german::value(&ExprValue::Quantity(distance.into(), Unit::base(unit)));
    let completed = if unit == BaseUnit::Month {
        " (nur volle Monate)"
    } else {
        ""
    };
    let text = format!(
        "Vom {} bis zum {}: {quantity}{completed}.",
        german::date(from),
        german::date(to)
    );
    json!({
        "result": distance,
        "unit": unit.symbol(),
        "answer_text": text,
        "binding": false,
    })
}

fn date(field: &str, text: Option<&str>) -> Result<NaiveDate, ToolError> {
    text.and_then(dates::parse_iso).ok_or_else(|| {
        invalid(field, json!(text)).expected(DATE_FORMAT).hint(
            "Kennst du den genauen Tag, schicke ihn als YYYY-MM-DD. \
             Sonst frage die Person nach dem genauen Tag.",
        )
    })
}

/// Accepts `3` and `"3"`, since models mix them up.
fn amount(value: Option<&Value>) -> Result<i32, ToolError> {
    let number = value.and_then(|value| match value.as_str() {
        Some(text) => text.trim().parse().ok(),
        None => i32::try_from(value.as_i64()?).ok(),
    });
    number.ok_or_else(|| invalid("amount", json!(value)).expected("ganze Zahl, negativ für früher"))
}

fn unit(text: Option<&str>) -> Result<DateUnit, ToolError> {
    text.and_then(DateUnit::from_symbol)
        .ok_or_else(|| invalid("unit", json!(text)).expected("day, month oder year"))
}

fn invalid(field: &str, received: Value) -> ToolError {
    ToolError::new(
        ErrorCode::InvalidFormat,
        "Ergänze oder korrigiere das Feld und rufe calculate_date erneut auf.",
    )
    .field(field)
    .received(received)
}

fn out_of_range(error: &ExprError) -> ToolError {
    ToolError::new(
        ErrorCode::InvalidFormat,
        format!("Das Ergebnis liegt außerhalb der Jahre 1 bis 9999 ({error}). Prüfe die Angaben."),
    )
    .field("date")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(input: Value) -> Result<Value, ToolError> {
        let today = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        call(input.as_object().unwrap().clone(), today)
    }

    #[test]
    fn every_operation_answers() {
        for (input, result, text) in [
            (
                json!({"operation": "today"}),
                json!("2026-12-25"),
                "Heute ist der 25. Dezember 2026.",
            ),
            (
                json!({"operation": "date_add", "date": "2026-01-31", "amount": 1, "unit": "month"}),
                json!("2026-02-28"),
                "Das ist der 28. Februar 2026.",
            ),
            (
                json!({"operation": "date_add", "date": "2026-01-01", "amount": "-1", "unit": "day"}),
                json!("2025-12-31"),
                "Das ist der 31. Dezember 2025.",
            ),
            (
                json!({"operation": "month_end", "date": "2024-02-10"}),
                json!("2024-02-29"),
                "Der letzte Tag des Monats ist der 29. Februar 2024.",
            ),
            (
                json!({"operation": "days_between", "date": "2026-01-01", "date2": "2026-01-02"}),
                json!(1),
                "Vom 1. Januar 2026 bis zum 2. Januar 2026: 1 Tag.",
            ),
            (
                json!({"operation": "months_between", "date": "2026-01-15", "date2": "2026-04-14"}),
                json!(2),
                "Vom 15. Januar 2026 bis zum 14. April 2026: 2 Monate (nur volle Monate).",
            ),
        ] {
            let answer = run(input.clone()).unwrap();
            assert_eq!(answer["result"], result, "{input}");
            assert_eq!(answer["answer_text"], text, "{input}");
        }
    }

    #[test]
    fn missing_and_vague_arguments_name_the_field() {
        for (input, field) in [
            (json!({"operation": "month_end"}), "date"),
            (
                json!({"operation": "month_end", "date": "Mitte März"}),
                "date",
            ),
            (
                json!({"operation": "days_between", "date": "2026-01-01"}),
                "date2",
            ),
            (
                json!({"operation": "date_add", "date": "2026-01-01", "unit": "day"}),
                "amount",
            ),
            (
                json!({"operation": "date_add", "date": "2026-01-01", "amount": 1.5, "unit": "day"}),
                "amount",
            ),
            (
                json!({"operation": "date_add", "date": "2026-01-01", "amount": 1}),
                "unit",
            ),
            (
                json!({"operation": "date_add", "date": "9999-12-31", "amount": 1, "unit": "day"}),
                "date",
            ),
        ] {
            let error = run(input.clone()).unwrap_err();
            assert_eq!(error.error, ErrorCode::InvalidFormat, "{input}");
            assert_eq!(error.details.field.as_deref(), Some(field), "{input}");
        }
        assert!(run(json!({"operation": "sqrt"})).is_err());
    }
}
