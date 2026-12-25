//! The tools for stored cases. They need a code.

use std::sync::Arc;

use chrono::NaiveDate;
use rmcp::model::{JsonObject, Tool};
use serde::Deserialize;
use serde_json::{Value, json};

use super::arguments;
use crate::Services;
use crate::caller::Caller;
use crate::tool_error::{ErrorCode, ToolError};

pub(crate) const GET: &str = "get_record";

/// The value of `entity` that denotes cases.
pub(crate) const ENTITY: &str = "case";

const DEFAULT_LIMIT: usize = 10;
const MAX_LIMIT: usize = 25;

const DESCRIPTION: &str = "Zeigt einen gespeicherten Fall mit Angaben, Stand, Ergebnis und dem Entwurf oder Antrag dazu (draft). \
Benutze es, wenn die Person nach einem bestimmten Fall fragt; die id liefert find_records mit entity case. \
Benutze es nicht für Begriffe, Leistungen und Vorschriften; dafür gibt es explain_entity. \
Um den Fall fortzusetzen, rufe danach evaluate mit der id als case_id auf.";

pub(crate) fn definition() -> Tool {
    let mut schema = JsonObject::new();
    schema.insert("type".to_owned(), json!("object"));
    schema.insert(
        "properties".to_owned(),
        json!({
            "entity": {"type": "string", "enum": [ENTITY]},
            "id": {"type": "string", "description": "Die id des Falls, sie beginnt mit c_."},
        }),
    );
    schema.insert("required".to_owned(), json!(["entity", "id"]));
    schema.insert("additionalProperties".to_owned(), json!(false));
    Tool::new_with_raw(GET, Some(DESCRIPTION.into()), Arc::new(schema))
}

/// Whether the arguments of `find_records` ask for cases.
pub(crate) fn are_meant(input: &JsonObject) -> bool {
    input.get("entity").and_then(Value::as_str) == Some(ENTITY)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GetArguments {
    #[serde(rename = "entity")]
    _entity: CaseEntity,
    id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum CaseEntity {
    Case,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FindArguments {
    #[serde(rename = "entity")]
    _entity: CaseEntity,
    search: Option<String>,
    limit: Option<usize>,
}

pub(crate) fn get(
    input: JsonObject,
    services: &Services,
    caller: Caller,
    today: NaiveDate,
) -> Result<Value, ToolError> {
    require_code(caller)?;
    let input: GetArguments = arguments(input, "entity (case) und id")?;
    let evaluator = &services.evaluator;
    let now = (services.now)();
    evaluator.case(input.id.trim(), caller, now, today, &services.approval_url)
}

pub(crate) fn find(
    input: JsonObject,
    services: &Services,
    caller: Caller,
    today: NaiveDate,
) -> Result<Value, ToolError> {
    require_code(caller)?;
    let input: FindArguments = arguments(input, "entity (case), dazu search und limit (1 bis 25)")?;
    let limit = input.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let search = input.search.unwrap_or_default();
    let evaluator = &services.evaluator;
    evaluator.find_cases(&search, limit, caller, (services.now)(), today)
}

fn require_code(caller: Caller) -> Result<(), ToolError> {
    if caller != Caller::Anonymous {
        return Ok(());
    }
    Err(ToolError::new(
        ErrorCode::KeyRequired,
        "Gespeicherte Fälle sieht nur, wer sich mit einem Code angemeldet hat. Sage das der Person.",
    ))
}
