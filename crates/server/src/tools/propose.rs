//! The tool that stores a draft. Only the citizen can approve it, and only on
//! the approval page.

use std::sync::Arc;

use chrono::NaiveDate;
use rmcp::model::{JsonObject, Tool};
use serde::Deserialize;
use serde_json::{Value, json};

use super::arguments;
use crate::Services;
use crate::caller::Caller;
use crate::draft_store::{Draft, DraftState};
use crate::german;
use crate::tool_error::ToolError;

pub(crate) const NAME: &str = "propose_submission";

const DESCRIPTION: &str = "Legt aus einem berechneten Fall den Entwurf eines Antrags an und liefert die Adresse, \
unter der die Person ihn prüft und freigibt. \
Benutze es nur, wenn die Person ausdrücklich einen Antrag stellen oder etwas absenden will \
und evaluate für den Fall computed geliefert hat. \
Benutze es nicht für Auskünfte und Berechnungen. \
Es sendet nichts ab: Gib danach answer_text mit der Adresse unverändert wieder.";

pub(crate) fn definition() -> Tool {
    let mut schema = JsonObject::new();
    schema.insert("type".to_owned(), json!("object"));
    schema.insert(
        "properties".to_owned(),
        json!({"case_id": {"type": "string", "description": "Die case_id aus der Antwort von evaluate."}}),
    );
    schema.insert("required".to_owned(), json!(["case_id"]));
    schema.insert("additionalProperties".to_owned(), json!(false));
    Tool::new_with_raw(NAME, Some(DESCRIPTION.into()), Arc::new(schema))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    case_id: String,
}

pub(crate) fn call(
    input: JsonObject,
    services: &Services,
    caller: Caller,
    today: NaiveDate,
) -> Result<Value, ToolError> {
    let input: Arguments = arguments(input, "case_id")?;
    let now = (services.now)();
    let draft = services
        .evaluator
        .propose(input.case_id.trim(), caller, now, today)?;
    let mut answer = overview(&draft, &services.approval_url);
    if let Some(answer) = answer.as_object_mut() {
        answer.insert("case_id".to_owned(), json!(draft.case_id));
        answer.insert("version".to_owned(), json!(draft.version));
        let hint = "Gib answer_text wieder. Sage nie, der Antrag sei gestellt oder abgesendet, \
                    solange status nicht approved ist.";
        answer.insert("hint".to_owned(), json!(hint));
    }
    Ok(answer)
}

/// What the model may tell about a draft.
pub(crate) fn overview(draft: &Draft, approval_url: &str) -> Value {
    let url = format!("{approval_url}/drafts/{}", draft.id);
    let last_day = german::date(draft.valid_until.date_naive());
    let answer_text = match draft.state {
        DraftState::Created => format!(
            "{} Der Entwurf des Antrags ist angelegt, aber noch nicht abgesendet. Bitte prüfen Sie ihn \
             und geben Sie ihn bis {last_day} selbst frei: {url}",
            // Models create drafts without having told the result.
            draft.content.answer_text
        ),
        DraftState::Approved => format!(
            "Der Antrag ist freigegeben. Er hat die Nummer {}.",
            draft.application_id.as_deref().unwrap_or("unbekannt")
        ),
        DraftState::Discarded => {
            "Der Entwurf wurde verworfen. Es wurde kein Antrag gestellt.".to_owned()
        }
        DraftState::Expired => {
            "Der Entwurf ist abgelaufen. Es wurde kein Antrag gestellt.".to_owned()
        }
    };
    let mut answer = json!({
        "status": draft.state,
        "draft_id": draft.id,
        "answer_text": answer_text,
    });
    if draft.state == DraftState::Created
        && let Some(answer) = answer.as_object_mut()
    {
        answer.insert("approval_url".to_owned(), json!(url));
        answer.insert(
            "valid_until".to_owned(),
            json!(draft.valid_until.date_naive().to_string()),
        );
    }
    answer
}
