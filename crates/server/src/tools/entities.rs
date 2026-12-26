//! The tools that inform about services and terms.

use std::borrow::Cow;
use std::sync::Arc;

use chrono::NaiveDate;
use fachverfahren_rules::{Channel, Field, Input, Ruleset};
use rmcp::model::{JsonObject, Tool};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::{arguments, cases};
use crate::caller::Caller;
use crate::case_inputs::item_path;
use crate::coverage;
use crate::field_value::{field_question, list_question};
use crate::records::{Entity, Records, provision_at};
use crate::services::ServiceCatalog;
use crate::tool_error::{ErrorCode, ToolError};

pub(crate) const LIST: &str = "list_entities";
pub(crate) const DESCRIBE: &str = "describe_entity";
pub(crate) const EXPLAIN: &str = "explain_entity";
pub(crate) const FIND: &str = "find_records";

const DEFAULT_LIMIT: usize = 10;
const MAX_LIMIT: usize = 25;

/// Identifiers named in a tool description; more would crowd the prompt.
const MAX_NAMED_IDS: usize = 60;

const LIST_DESCRIPTION: &str = "Nennt die Arten von Einträgen, über die dieser Server Auskunft gibt. \
Selten nötig: Für die Liste der Leistungen oder Begriffe benutze gleich find_records.";

const DESCRIBE_DESCRIPTION: &str = "Nennt, welche Angaben eine Leistung braucht. \
Benutze es nur, wenn die Person genau danach fragt, z. B. was sie bereithalten soll. \
Benutze es nicht vor evaluate und nicht, um selbst Fragen zu stellen; evaluate liefert jede Frage einzeln. \
Gib danach answer_text wieder.";

const EXPLAIN_DESCRIPTION: &str = "Erklärt einen Rechtsbegriff oder eine Leistung mit geprüftem Wortlaut und Fundstelle oder liefert den Gesetzestext einer Vorschrift. \
Benutze es immer, wenn die Person fragt, was ein Wort bedeutet, wer oder was darunter fällt oder wo etwas geregelt ist. Erkläre nie aus eigenem Wissen. \
Benutze es mit entity provision, wenn die Person den Gesetzestext sehen will oder nach einer Pflicht, Gebühr oder Regel fragt, die evaluate nicht berechnet; wähle die Vorschrift nach ihrer Überschrift oder suche sie mit find_records. \
Benutze es nicht, um den Einzelfall der Person zu berechnen; dafür gibt es evaluate. \
Gib danach answer_text mit Fundstelle wieder und ergänze nichts.";

const FIND_DESCRIPTION: &str = "Sucht Leistungen, Begriffe oder Vorschriften. \
Benutze es, wenn die Person wissen will, wobei du helfen kannst, oder wenn du die id für explain_entity nicht kennst. \
Benutze es nicht vor evaluate. Danach rufe für den genauen Wortlaut explain_entity auf.";

const TERMS_TOO: &str = "Will die Person den Gesetzestext, rufe explain_entity mit entity provision \
und einer id aus records auf. Sonst nimm entity term und die id aus elsewhere: Das ist die geprüfte, \
verständliche Erklärung.";

const ELSEWHERE: &str = "Unter dieser entity steht dazu nichts, aber unter einer anderen. \
Rufe explain_entity mit entity und id des passenden Eintrags auf.";

const FIND_CASES_DESCRIPTION: &str = " Mit entity case findest du gespeicherte Fälle der Person oder, \
für die Sachbearbeitung, alle Fälle. Fälle, die auf eine Entscheidung warten: search human_decides.";

pub(crate) fn definitions(
    services: &ServiceCatalog,
    caller: Caller,
    today: NaiveDate,
) -> [Tool; 4] {
    let entity = json!({
        "type": "string",
        "enum": Entity::NAMES,
        "description": "service: eine Leistung; term: ein Begriff; provision: der Wortlaut einer Vorschrift",
    });
    let mut findable = entity.clone();
    let mut find_description = FIND_DESCRIPTION.to_owned();
    if caller != Caller::Anonymous {
        let names = [Entity::NAMES.as_slice(), &[cases::ENTITY]].concat();
        findable = json!({"type": "string", "enum": names});
        find_description.push_str(FIND_CASES_DESCRIPTION);
    }
    let known = |entity: Entity| {
        let records = Records::new(services, entity, today);
        let ids: Vec<String> = records.labels().collect();
        // Part of a list would look like all there is.
        if ids.len() > MAX_NAMED_IDS {
            format!(
                "zu viele, suche mit find_records und entity {}",
                entity.name()
            )
        } else {
            ids.join(", ")
        }
    };
    let id = format!(
        "Das Wort der Person oder eine id. Begriffe: {}. Leistungen: {}. \
         Bei Vorschriften die Fundstelle, z. B. \"§ 3\" oder \"§ 3 Abs. 1\". Vorschriften: {}.",
        known(Entity::Term),
        known(Entity::Service),
        known(Entity::Provision)
    );
    [
        tool(LIST, LIST_DESCRIPTION, &json!({}), &[]),
        tool(
            DESCRIBE,
            DESCRIBE_DESCRIPTION,
            &json!({
                "entity": entity,
                "id": {"type": "string", "description": "Die Leistung, deren Angaben gefragt sind."},
            }),
            &["entity"],
        ),
        tool(
            EXPLAIN,
            EXPLAIN_DESCRIPTION,
            &json!({"entity": entity, "id": {"type": "string", "description": id}}),
            &["entity", "id"],
        ),
        tool(
            FIND,
            find_description,
            &json!({
                "entity": findable,
                "search": {"type": "string", "description": "Suchwort. Weglassen, um alles zu sehen."},
                "limit": {"type": "integer", "minimum": 1, "maximum": MAX_LIMIT},
            }),
            &["entity"],
        ),
    ]
}

fn tool(
    name: &'static str,
    description: impl Into<Cow<'static, str>>,
    properties: &Value,
    required: &[&str],
) -> Tool {
    let mut schema = JsonObject::new();
    schema.insert("type".to_owned(), json!("object"));
    schema.insert("properties".to_owned(), properties.clone());
    schema.insert("required".to_owned(), json!(required));
    schema.insert("additionalProperties".to_owned(), json!(false));
    Tool::new_with_raw(name, Some(description.into()), Arc::new(schema))
}

pub(crate) fn list(caller: Caller) -> Value {
    let mut entities = vec![
        json!({"entity": "service", "description": "Leistungen, die evaluate berechnet"}),
        json!({"entity": "term", "description": "Rechtsbegriffe mit Erklärung und Fundstelle"}),
        json!({"entity": "provision", "description": "Vorschriften im Wortlaut"}),
    ];
    if caller != Caller::Anonymous {
        entities.push(json!({"entity": cases::ENTITY, "description": "Gespeicherte Fälle"}));
    }
    json!({
        "caller": {"role": caller.role(), "title": caller.title()},
        "entities": entities,
        "hint": "Rufe find_records mit entity auf, um die Einträge zu sehen.",
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RecordArguments {
    entity: Entity,
    id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FindArguments {
    entity: Entity,
    search: Option<String>,
    limit: Option<usize>,
}

pub(crate) fn find(
    input: JsonObject,
    services: &ServiceCatalog,
    today: NaiveDate,
) -> Result<Value, ToolError> {
    let input: FindArguments = arguments(
        input,
        "entity (service, term oder provision), dazu search und limit (1 bis 25)",
    )?;
    let search = input.search.as_deref().map(str::trim);
    // Whoever asks what there is must not miss a service.
    let default = match input.entity {
        Entity::Service => MAX_LIMIT,
        Entity::Term | Entity::Provision => DEFAULT_LIMIT,
    };
    let limit = input.limit.unwrap_or(default).clamp(1, MAX_LIMIT);
    let records = Records::new(services, input.entity, today);
    let search = search.filter(|text| !text.is_empty());
    let mut found = records.search(search, limit);
    let is_empty = found.get("total") == Some(&json!(0));
    if let (true, Some(search), Some(found)) = (is_empty, search, found.as_object_mut()) {
        let leads = leads(services, input.entity, search, today);
        if !leads.is_empty() {
            found.insert("elsewhere".to_owned(), json!(leads));
            found.insert("hint".to_owned(), json!(ELSEWHERE));
        } else {
            let rulesets = services.current(today);
            found.insert(
                "answer_text".to_owned(),
                json!(coverage::text(coverage::NO_INFORMATION, &rulesets)),
            );
        }
    } else if let (Entity::Provision, Some(search), Some(found)) =
        (input.entity, search, found.as_object_mut())
    {
        let terms = Records::new(services, Entity::Term, today).leads(search);
        if !terms.is_empty() {
            found.insert("elsewhere".to_owned(), json!(terms));
            found.insert("hint".to_owned(), json!(TERMS_TOO));
        }
    }
    Ok(found)
}

/// Models often look among terms for what only a provision says.
fn leads(services: &ServiceCatalog, not_in: Entity, search: &str, today: NaiveDate) -> Vec<Value> {
    let others = Entity::ALL.into_iter().filter(|entity| *entity != not_in);
    others
        .flat_map(|entity| Records::new(services, entity, today).leads(search))
        .collect()
}

pub(crate) fn explain(
    input: JsonObject,
    services: &ServiceCatalog,
    today: NaiveDate,
) -> Result<Value, ToolError> {
    let input: RecordArguments = arguments(input, "entity (service, term oder provision) und id")?;
    let records = Records::new(services, input.entity, today);
    let id = input.id.as_deref().unwrap_or_default();
    explain_record(&records, input.entity, id, services, today)
}

fn explain_record(
    records: &Records<'_>,
    entity: Entity,
    id: &str,
    services: &ServiceCatalog,
    today: NaiveDate,
) -> Result<Value, ToolError> {
    if entity == Entity::Provision
        && let Some(explanation) = provision_at(services, id.trim(), today)
    {
        return Ok(explanation);
    }
    match records.get(id) {
        Ok((id, record)) => Ok(record.explanation(id, today)),
        Err(error) => {
            let leads = leads(services, entity, id, today);
            if leads.is_empty() || !records.is_unknown(id) {
                return Err(error);
            }
            Err(ToolError::new(ErrorCode::UnknownRecord, ELSEWHERE)
                .field("id")
                .expected(json!(leads).to_string())
                .received(json!(id)))
        }
    }
}

pub(crate) fn describe(
    input: JsonObject,
    services: &ServiceCatalog,
    caller: Caller,
    today: NaiveDate,
) -> Result<Value, ToolError> {
    let input: RecordArguments = arguments(input, "entity (service, term oder provision) und id")?;
    let records = Records::new(services, input.entity, today);
    match (input.entity, input.id.as_deref()) {
        (Entity::Service, Some(id)) => {
            let (id, record) = records.get(id)?;
            Ok(describe_service(id, record.ruleset, caller.channel()))
        }
        // Terms and provisions have no inputs; their explanation is what helps.
        (Entity::Term | Entity::Provision, Some(id)) => {
            explain_record(&records, input.entity, id, services, today)
        }
        (Entity::Service, None) => Ok(json!({
            "entity": "service",
            "fields": ["id", "name", "title", "examples", "issuer", "legal_basis", "source", "version"],
            "hint": "Mit id nennt describe_entity die Angaben, die eine Leistung braucht.",
        })),
        (Entity::Term, None) => Ok(json!({
            "entity": "term",
            "fields": ["id", "description", "legal_ref", "synonyms", "service", "version"],
            "hint": "Den Wortlaut liefert explain_entity.",
        })),
        (Entity::Provision, None) => Ok(json!({
            "entity": "provision",
            "fields": ["id", "title", "answer_text", "service", "version"],
            "hint": "id ist die Fundstelle, z. B. \"§ 3 Abs. 1\". Den Wortlaut liefert explain_entity.",
        })),
    }
}

/// The inputs the caller can give; citizens do not see those of the staff.
fn describe_service(id: &str, ruleset: &Ruleset, channel: Channel) -> Value {
    let mut fields = Vec::new();
    let mut needed = Vec::new();
    for input in &ruleset.inputs {
        match input {
            Input::Field(field) => {
                fields.extend(describe_field(field, channel, &field.name, &mut needed));
            }
            Input::List(list) => {
                if !list.channels.contains(&channel) {
                    continue;
                }
                needed.extend(list.question.text.clone());
                fields.push(list_question(list));
                for field in &list.fields {
                    let path = item_path(&list.name, 0, &field.name);
                    fields.extend(describe_field(field, channel, &path, &mut needed));
                }
            }
        }
    }
    json!({
        "entity": "service",
        "id": id,
        "version": ruleset.version(),
        "fields": fields,
        "answer_text": format!(
            "Je nach Fall werden diese Fragen gestellt, nicht immer alle: {}",
            needed.join(" ")
        ),
        "hint": "Stelle diese Fragen nicht selbst. Will die Person eine Berechnung, rufe evaluate auf.",
        "binding": false,
    })
}

/// Describes one field and adds its question to `needed`, unless the field
/// has a default and is therefore never asked for.
fn describe_field(
    field: &Field,
    channel: Channel,
    path: &str,
    needed: &mut Vec<String>,
) -> Option<Value> {
    if !field.channels.contains(&channel) {
        return None;
    }
    let mut entry: Map<String, Value> = Map::new();
    if let Value::Object(question) = field_question(field, channel, path, "") {
        entry.extend(question);
    }
    match &field.empty_means {
        Some(meaning) => {
            entry.insert("optional".to_owned(), json!(true));
            entry.insert("empty_means".to_owned(), json!(meaning));
        }
        None => needed.extend(field.question.text.clone()),
    }
    Some(Value::Object(entry))
}
