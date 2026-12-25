//! `evaluate`: relays inputs to the evaluator.

use std::sync::Arc;

use chrono::NaiveDate;
use fachverfahren_expr::dates;
use fachverfahren_rules::Channel;
use rmcp::model::{JsonObject, Tool};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::arguments;
use crate::Services;
use crate::evaluator::Request;
use crate::services::ServiceCatalog;
use crate::tool_error::{ErrorCode, ToolError};

pub(crate) const NAME: &str = "evaluate";

const DESCRIPTION: &str = "Berechnet und prüft eine Leistung nach dem geltenden Regelsatz. \
Benutze es für jede Frage nach Beträgen, Fristen oder Voraussetzungen. Rechne nie selbst. \
Rufe es sofort auf, auch ohne Angaben: Der Server weiß, was fehlt, und liefert immer die nächste Frage. Stelle vorher keine eigenen Fragen. \
Schicke nur Angaben, die die Person ausdrücklich genannt hat. Erfinde nichts und schließe nichts aus anderen Angaben; lass alles andere weg. \
Nennt die Person einen genauen Tag, schicke ihn als YYYY-MM-DD. \
Nennt sie keinen genauen Tag, schicke ihre Worte unverändert, z. B. \"Ende Februar\"; der Server fragt dann nach. \
Lautet der Status inputs_missing und hat die Person die Antwort auf next_question schon gesagt, rufe sofort erneut auf. Sonst stelle genau die Frage aus next_question und rufe danach erneut auf. Benutze immer dieselbe case_id. \
Gib answer_text unverändert in Zahlen und Daten wieder.";

const CASE_ID_DESCRIPTION: &str =
    "Nur die case_id aus einer früheren Antwort des Servers. Beim ersten Aufruf weglassen.";

const AS_OF_DESCRIPTION: &str = "Nur wenn die Person nach einem bestimmten Tag fragt: dieser Tag als YYYY-MM-DD. Sonst weglassen.";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    service: String,
    #[serde(default)]
    inputs: Option<Map<String, Value>>,
    case_id: Option<String>,
    as_of: Option<String>,
}

pub(crate) fn definition(services: &ServiceCatalog) -> Tool {
    let inputs = "Neue Angaben als flaches Objekt. Schlüssel ist immer der Feldname aus next_question.field. \
         Beim ersten Aufruf weglassen.";
    let mut properties = json!({
        "service": {"type": "string", "enum": services.ids()},
        "inputs": {"type": "object", "description": inputs},
        "case_id": {"type": "string", "description": CASE_ID_DESCRIPTION},
    });
    // An argument without effect would only invite mistakes.
    if services.uses_as_of()
        && let Some(properties) = properties.as_object_mut()
    {
        let as_of = json!({"type": "string", "description": AS_OF_DESCRIPTION});
        properties.insert("as_of".to_owned(), as_of);
    }
    let mut schema = JsonObject::new();
    schema.insert("type".to_owned(), json!("object"));
    schema.insert("properties".to_owned(), properties);
    schema.insert("required".to_owned(), json!(["service"]));
    schema.insert("additionalProperties".to_owned(), json!(false));
    Tool::new_with_raw(NAME, Some(DESCRIPTION.into()), Arc::new(schema))
}

pub(crate) fn call(
    input: JsonObject,
    services: &Services,
    today: NaiveDate,
) -> Result<Value, ToolError> {
    let input: Arguments = arguments(
        input,
        "service, dazu inputs (Objekt mit Feldpfaden) und case_id",
    )?;
    let given = |text: &Option<String>| text.clone().filter(|text| !text.trim().is_empty());
    let as_of = match given(&input.as_of) {
        Some(text) => Some(dates::parse_iso(text.trim()).ok_or_else(|| {
            ToolError::new(
                ErrorCode::InvalidFormat,
                "Frage die Person nach dem genauen Tag oder lass as_of weg.",
            )
            .field("as_of")
            .expected("Datum als YYYY-MM-DD")
            .received(json!(text))
        })?),
        None => None,
    };
    let case_id = given(&input.case_id);
    let request = Request {
        service: &input.service,
        case_id: case_id.as_deref().map(str::trim),
        changes: &input.inputs.unwrap_or_default(),
        as_of,
        // Until callers can identify themselves, everyone is a citizen.
        channel: Channel::Citizen,
    };
    services
        .evaluator
        .try_evaluate(&request, (services.now)(), today)
}
