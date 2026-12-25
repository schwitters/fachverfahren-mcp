//! `evaluate`: provisional, answered from a script.

use std::sync::Arc;

use chrono::NaiveDate;
use rmcp::model::{JsonObject, Tool};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::arguments;
use crate::script::{Script, ScriptedEvaluator};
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    service: String,
    #[serde(default)]
    inputs: Option<Map<String, Value>>,
    case_id: Option<String>,
}

pub(crate) fn definition(script: &Script) -> Tool {
    let inputs = "Neue Angaben als flaches Objekt. Schlüssel ist immer der Feldname aus next_question.field. \
         Beim ersten Aufruf weglassen.";
    let mut schema = JsonObject::new();
    schema.insert("type".to_owned(), json!("object"));
    schema.insert(
        "properties".to_owned(),
        json!({
            "service": {"type": "string", "enum": [script.service]},
            "inputs": {"type": "object", "description": inputs},
            "case_id": {"type": "string", "description": CASE_ID_DESCRIPTION},
        }),
    );
    schema.insert("required".to_owned(), json!(["service"]));
    schema.insert("additionalProperties".to_owned(), json!(false));
    Tool::new_with_raw(NAME, Some(DESCRIPTION.into()), Arc::new(schema))
}

pub(crate) fn call(
    input: JsonObject,
    evaluator: &ScriptedEvaluator,
    today: NaiveDate,
) -> Result<Value, ToolError> {
    let input: Arguments = arguments(
        input,
        "service, dazu inputs (Objekt mit Feldpfaden) und case_id",
    )?;
    if input.service != evaluator.script.service {
        return Err(ToolError::new(
            ErrorCode::UnknownService,
            "Benutze die Leistung aus expected.",
        )
        .field("service")
        .expected(evaluator.script.service.as_str())
        .received(json!(input.service)));
    }
    let case_id = input.case_id.as_deref().filter(|id| !id.trim().is_empty());
    evaluator.evaluate(case_id, &input.inputs.unwrap_or_default(), today)
}
