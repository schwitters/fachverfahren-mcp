//! `evaluate`: relays inputs to the evaluator.

use std::sync::Arc;

use chrono::NaiveDate;
use fachverfahren_expr::dates;
use fachverfahren_rules::{Channel, Input};
use rmcp::model::{JsonObject, Tool};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::arguments;
use crate::Services;
use crate::caller::Caller;
use crate::evaluator::Request;
use crate::services::ServiceCatalog;
use crate::tool_error::{ErrorCode, ToolError};

pub(crate) const NAME: &str = "evaluate";

const DESCRIPTION: &str = "Berechnet und prüft eine Leistung nach dem geltenden Regelsatz. \
Benutze es, wenn die Person ihren eigenen Fall berechnet haben will. Rechne nie selbst. \
Rufe es sofort auf und schicke dabei die Nachricht der Person als message: Der Server entnimmt ihr die Angaben, weiß, was fehlt, und liefert immer die nächste Frage. Stelle vorher keine eigenen Fragen. \
Schicke die Antwort der Person auf next_question als answer, und zwar in ihren eigenen Worten; der Server versteht sie und fragt nach, wenn etwas ungenau ist. \
Schicke nur, was die Person ausdrücklich gesagt hat. Erfinde nichts und schließe nichts aus anderen Angaben. \
Lautet der Status inputs_missing und hat die Person die Antwort auf next_question schon gesagt, rufe sofort erneut auf. Sonst stelle genau die Frage aus next_question und rufe danach erneut auf. Benutze immer dieselbe case_id. \
Gib answer_text unverändert in Zahlen und Daten wieder.";

const SERVICE_DESCRIPTION: &str = "Passen mehrere, frage die Person nicht selbst, sondern nimm das \
wahrscheinlichste: Der Server erkennt das und liefert die Frage, welches gemeint ist, mit einer Auswahl. \
Passt keines genau, suche mit find_records.";

const MESSAGE_DESCRIPTION: &str = "Nur beim ersten Aufruf und dann immer: was die Person bisher geschrieben hat, \
vollständig und Wort für Wort, nichts gekürzt, ergänzt oder umgerechnet.";

const ANSWER_DESCRIPTION: &str = "Die eigenen Worte der Person zur letzten next_question, nur zu dieser einen Frage, \
unverändert und nicht umgerechnet, z. B. \"seit Ende Februar\". Hat sie dazu nichts gesagt, frage sie zuerst. Beim ersten Aufruf weglassen.";

const INPUTS_DESCRIPTION: &str = "Nur um eine frühere Angabe zu korrigieren oder eine aus not_given nachzutragen, \
zu der die Person etwas gesagt hat: ein flaches Objekt, Schlüssel ist der Feldname aus inputs_so_far oder not_given. Sonst weglassen und answer benutzen.";

const CASE_ID_DESCRIPTION: &str =
    "Nur die case_id aus einer früheren Antwort des Servers. Beim ersten Aufruf weglassen.";

const AS_OF_DESCRIPTION: &str = "Nur wenn die Person nach einem bestimmten Tag fragt: dieser Tag als YYYY-MM-DD. Sonst weglassen.";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    service: String,
    #[serde(default)]
    inputs: Option<Map<String, Value>>,
    message: Option<String>,
    answer: Option<Value>,
    case_id: Option<String>,
    as_of: Option<String>,
}

/// The findings the staff may enter without being asked, by path.
fn findings(services: &ServiceCatalog) -> String {
    let mut found = Vec::new();
    for ruleset in services
        .ids()
        .into_iter()
        .filter_map(|id| services.newest(id))
    {
        for input in &ruleset.inputs {
            let (fields, prefix) = match input {
                Input::Field(field) => (std::slice::from_ref(field), String::new()),
                Input::List(list) => (list.fields.as_slice(), format!("{}[0].", list.name)),
            };
            for field in fields {
                let by_staff_only = !field.channels.contains(&Channel::Citizen);
                if let (true, Some(_), Some(question)) =
                    (by_staff_only, &field.default, &field.question.text)
                {
                    found.push(format!("{prefix}{} ({question})", field.name));
                }
            }
        }
    }
    found.join(", ")
}

pub(crate) fn definition(services: &ServiceCatalog, caller: Caller) -> Tool {
    let mut inputs = INPUTS_DESCRIPTION.to_owned();
    if caller == Caller::Caseworker {
        inputs.push_str(
            " Außerdem für Feststellungen, die die Sachbearbeitung ausdrücklich und von sich aus trifft, sonst nie: ",
        );
        inputs.push_str(&findings(services));
        inputs.push('.');
    }
    let mut properties = json!({
        "service": {"type": "string", "enum": services.ids(), "description": SERVICE_DESCRIPTION},
        "message": {"type": "string", "description": MESSAGE_DESCRIPTION},
        "answer": {"type": "string", "description": ANSWER_DESCRIPTION},
        "inputs": {"type": "object", "description": inputs},
        "case_id": {"type": "string", "description": CASE_ID_DESCRIPTION},
    });
    // An argument without effect would only invite mistakes.
    let with_as_of = services.with_as_of();
    if !with_as_of.is_empty()
        && let Some(properties) = properties.as_object_mut()
    {
        let as_of = json!({"type": "string", "description": format!(
            "Nur für {}, sonst immer weglassen. {AS_OF_DESCRIPTION}",
            with_as_of.join(", ")
        )});
        properties.insert("as_of".to_owned(), as_of);
    }
    let computed: Vec<String> = services
        .ids()
        .into_iter()
        .filter_map(|id| {
            let ruleset = services.newest(id)?;
            let summary = ruleset.header.summary.clone();
            let summary = summary.unwrap_or_else(|| ruleset.outputs.result.join(", "));
            Some(format!("{id}: {}", summary.trim_end_matches('.')))
        })
        .collect();
    let description = format!(
        "{DESCRIPTION} Es berechnet nur dies: {}. Für alles andere, auch andere Gebühren, \
         Pflichten und allgemeine Regeln, benutze explain_entity.",
        computed.join("; ")
    );
    let mut schema = JsonObject::new();
    schema.insert("type".to_owned(), json!("object"));
    schema.insert("properties".to_owned(), properties);
    schema.insert("required".to_owned(), json!(["service"]));
    schema.insert("additionalProperties".to_owned(), json!(false));
    Tool::new_with_raw(NAME, Some(description.into()), Arc::new(schema))
}

pub(crate) fn call(
    input: JsonObject,
    services: &Services,
    caller: Caller,
    today: NaiveDate,
    chosen: Option<&str>,
) -> Result<Value, ToolError> {
    let input: Arguments = arguments(
        input,
        "service, dazu beim ersten Aufruf message, danach case_id und answer (Antwort auf next_question)",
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
    let message = given(&input.message);
    let request = Request {
        service: &input.service,
        case_id: case_id.as_deref().map(str::trim),
        changes: &input.inputs.unwrap_or_default(),
        message: message.as_deref(),
        answer: input.answer.as_ref(),
        as_of,
        caller,
        is_service_chosen: chosen == Some(input.service.as_str()),
    };
    services
        .evaluator
        .try_evaluate(&request, (services.now)(), today)
}
