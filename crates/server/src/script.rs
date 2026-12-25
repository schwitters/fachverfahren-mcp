//! Provisional `evaluate` with fixed answers.
//!
//! It asks for missing inputs and merges them exactly as the real evaluation
//! will, but looks the final answer up in a script instead of computing it.
//! This allows testing how well a model relays before rulesets are evaluated.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use chrono::NaiveDate;
use fachverfahren_expr::dates;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::case_inputs::{
    CaseInputs, FieldPath, ListConflict, MAX_LIST_LENGTH, item_path, means_unknown,
};
use crate::tool_error::{ErrorCode, ToolError};

/// Cases kept in memory; the oldest one is dropped first.
const MAX_CASES: usize = 1_000;

/// Random bytes in a case identifier (80 bits).
const CASE_ID_BYTES: usize = 10;

/// Linux' cryptographically secure random source.
const RANDOM_SOURCE: &str = "/dev/urandom";

/// Why a script could not be loaded.
#[derive(Debug, thiserror::Error)]
pub enum ScriptError {
    /// The file could not be read.
    #[error("cannot read script {path}")]
    Read {
        /// The file.
        path: PathBuf,
        /// The cause.
        source: io::Error,
    },
    /// The file is not a valid script.
    #[error("invalid script {path}: {source}")]
    Parse {
        /// The file.
        path: PathBuf,
        /// The cause.
        source: serde_json::Error,
    },
}

/// Fields and fixed answers of one service.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Script {
    pub(crate) service: String,
    version: String,
    fields: Vec<Field>,
    /// The first entry whose `when` matches the inputs is the answer.
    answers: Vec<Answer>,
    /// The answer if no entry matches.
    fallback: Map<String, Value>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Field {
    field: String,
    #[serde(rename = "type")]
    kind: Kind,
    /// Optional fields are accepted but never asked for.
    #[serde(default)]
    optional: bool,
    question: Option<String>,
    example: Option<Value>,
    /// Names one list element in questions, e.g. `Hund`.
    item_label: Option<String>,
    /// The fields of each element of a list.
    #[serde(default)]
    items: Vec<Field>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Text,
    Number,
    Bool,
    Date,
    List,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    when: BTreeMap<String, Value>,
    response: Map<String, Value>,
}

impl Script {
    /// Reads a script file.
    ///
    /// # Errors
    ///
    /// Returns a [`ScriptError`] if the file cannot be read or is malformed.
    pub fn load(path: &Path) -> Result<Self, ScriptError> {
        let text = fs::read_to_string(path).map_err(|source| ScriptError::Read {
            path: path.to_owned(),
            source,
        })?;
        serde_json::from_str(&text).map_err(|source| ScriptError::Parse {
            path: path.to_owned(),
            source,
        })
    }

    fn find(&self, path: &FieldPath) -> Option<&Field> {
        let top = |name: &str| self.fields.iter().find(|field| field.field == name);
        match path {
            FieldPath::Field(name) => top(name),
            FieldPath::Item { list, .. } => top(list).filter(|field| field.kind == Kind::List),
            FieldPath::ItemField { list, field, .. } => {
                top(list)?.items.iter().find(|item| item.field == *field)
            }
        }
    }

    /// The first missing input, with the path to send it under.
    fn next_question(&self, inputs: &CaseInputs) -> Option<Value> {
        for field in &self.fields {
            if field.kind != Kind::List {
                if !field.optional && inputs.field(&field.field).is_none() {
                    return Some(field.question(&field.field, ""));
                }
                continue;
            }
            let Some(length) = inputs.list_length(&field.field) else {
                return Some(field.question(&field.field, ""));
            };
            for index in 0..length {
                let missing = field.items.iter().find(|item| {
                    !item.optional
                        && inputs
                            .item_field(&field.field, index, &item.field)
                            .is_none()
                });
                if let Some(item) = missing {
                    let path = item_path(&field.field, index, &item.field);
                    return Some(item.question(&path, &field.item_prefix(index, length)));
                }
            }
        }
        None
    }

    fn answer(&self, inputs: &CaseInputs) -> &Map<String, Value> {
        let flat = inputs.flat();
        self.answers
            .iter()
            .find(|answer| {
                answer
                    .when
                    .iter()
                    .all(|(path, value)| flat.get(path) == Some(value))
            })
            .map_or(&self.fallback, |answer| &answer.response)
    }
}

impl Field {
    fn question(&self, path: &str, prefix: &str) -> Value {
        json!({
            "field": path,
            "type": self.kind.name(),
            "question": format!("{prefix}{}", self.question.as_deref().unwrap_or_default()),
            "example": self.example,
        })
    }

    /// Tells the person which element is meant, if there are several.
    fn item_prefix(&self, index: usize, length: usize) -> String {
        match &self.item_label {
            Some(label) if length > 1 => format!("{label} {}: ", index.saturating_add(1)),
            _ => String::new(),
        }
    }
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Text => "text",
            // The length of a list is sent as a number.
            Self::Number | Self::List => "number",
            Self::Bool => "bool",
            Self::Date => "date",
        }
    }

    fn expected(self) -> &'static str {
        match self {
            Self::Text => "Text",
            Self::Number => "ganze Zahl",
            Self::Bool => "true oder false",
            Self::Date => "Datum als YYYY-MM-DD",
            Self::List => "Anzahl",
        }
    }

    /// Converts a value to its canonical form, or returns `None` if it does
    /// not fit. Models write numbers and truth values as text now and then.
    fn accept(self, value: &Value) -> Option<Value> {
        match self {
            Self::Text => value.as_str().map(|text| json!(text.trim())),
            Self::Number | Self::List => {
                let number = match value.as_str() {
                    Some(text) => text.trim().parse::<u32>().ok().map(u64::from),
                    None => value.as_u64(),
                };
                number.map(Value::from)
            }
            Self::Bool => {
                let truth = match value.as_str() {
                    Some(text) => text.trim().parse::<bool>().ok(),
                    None => value.as_bool(),
                };
                truth.map(Value::from)
            }
            Self::Date => {
                let date = dates::parse_iso(value.as_str()?.trim())?;
                Some(json!(date.to_string()))
            }
        }
    }
}

/// Cases by identifier, in the order of their creation.
#[derive(Debug, Default)]
struct Cases {
    inputs: HashMap<String, CaseInputs>,
    order: VecDeque<String>,
}

impl Cases {
    fn store(&mut self, case_id: &str, inputs: CaseInputs) {
        if self.inputs.insert(case_id.to_owned(), inputs).is_some() {
            return;
        }
        self.order.push_back(case_id.to_owned());
        if self.order.len() > MAX_CASES
            && let Some(oldest) = self.order.pop_front()
        {
            self.inputs.remove(&oldest);
        }
    }
}

/// Runs a [`Script`] and keeps its cases in memory.
#[derive(Debug)]
pub struct ScriptedEvaluator {
    pub(crate) script: Script,
    cases: Mutex<Cases>,
}

impl ScriptedEvaluator {
    /// Creates an evaluator without cases.
    #[must_use]
    pub fn new(script: Script) -> Self {
        Self {
            script,
            cases: Mutex::default(),
        }
    }

    /// Merges `changes` into the case and returns the next answer.
    ///
    /// Valid inputs are kept even if another one in the same call is refused.
    /// Otherwise the model, which sends only new inputs, would lose them.
    pub(crate) fn evaluate(
        &self,
        case_id: Option<&str>,
        changes: &Map<String, Value>,
        today: NaiveDate,
    ) -> Result<Value, ToolError> {
        let new_id = match case_id {
            Some(_) => None,
            None => Some(new_case_id()?),
        };
        // The lock covers the whole merge, so concurrent calls lose nothing.
        let mut cases = self.cases.lock().expect("cases poisoned");
        let (case_id, mut inputs) = match (case_id, &new_id) {
            (Some(case_id), _) => {
                let known = cases.inputs.get(case_id).cloned();
                (case_id, known.ok_or_else(|| unknown_case(case_id))?)
            }
            (None, new_id) => (new_id.as_deref().unwrap_or_default(), CaseInputs::default()),
        };
        let merged = self.merge(&mut inputs, changes);
        cases.store(case_id, inputs.clone());
        drop(cases);

        if let Some(error) = merged.refused {
            return Err(error.case_id(case_id));
        }
        let mut answer = self.respond(case_id, &inputs, today);
        if !merged.ignored.is_empty() {
            answer.insert("ignored_fields".to_owned(), json!(merged.ignored));
        }
        Ok(Value::Object(answer))
    }

    fn respond(&self, case_id: &str, inputs: &CaseInputs, today: NaiveDate) -> Map<String, Value> {
        let mut answer = Map::new();
        match self.script.next_question(inputs) {
            Some(question) => {
                answer.insert("status".to_owned(), json!("inputs_missing"));
                answer.insert("next_question".to_owned(), question);
            }
            None => answer.extend(self.script.answer(inputs).clone()),
        }
        answer.insert("case_id".to_owned(), json!(case_id));
        answer.insert("inputs_so_far".to_owned(), json!(inputs.flat()));
        answer.insert("version".to_owned(), json!(self.script.version));
        answer.insert("today".to_owned(), json!(today.to_string()));
        answer.insert("binding".to_owned(), json!(false));
        answer
    }

    /// Applies all acceptable changes.
    ///
    /// Unknown fields are skipped, not refused: models cannot guess field
    /// names, and the next question tells them the right one.
    fn merge(&self, inputs: &mut CaseInputs, changes: &Map<String, Value>) -> Merged {
        let mut changes = Self::flatten(changes, inputs);
        // List lengths come first, so that paths can address new elements.
        changes.sort_by_key(|(path, _)| path.contains('['));
        let mut merged = Merged::default();
        for (path, value) in changes {
            let parsed = FieldPath::parse(&path);
            let known = parsed.and_then(|parsed| {
                let field = self.script.find(&parsed)?;
                Some((parsed, field))
            });
            let Some((parsed, field)) = known else {
                merged.ignored.push(path);
                continue;
            };
            if let Err(error) = apply(inputs, &path, parsed, field, &value) {
                merged.refused.get_or_insert(error);
            }
        }
        merged
    }

    /// Turns nested lists into flat paths and tidies the keys.
    fn flatten(changes: &Map<String, Value>, inputs: &CaseInputs) -> Vec<(String, Value)> {
        let mut flat = Vec::new();
        for (key, value) in changes {
            // Some models send the quotes of the example as part of the key.
            let key = key.trim().trim_matches('"');
            let Value::Array(items) = value else {
                flat.push((key.to_owned(), value.clone()));
                continue;
            };
            let known = inputs.list_length(key).unwrap_or(0);
            flat.push((key.to_owned(), json!(items.len().max(known))));
            for (index, item) in items.iter().enumerate() {
                for (field, value) in item.as_object().into_iter().flatten() {
                    flat.push((item_path(key, index, field), value.clone()));
                }
            }
        }
        flat
    }
}

/// What became of the changes in one call.
#[derive(Debug, Default)]
struct Merged {
    /// The first refused input.
    refused: Option<ToolError>,
    /// Paths that name no field.
    ignored: Vec<String>,
}

fn apply(
    inputs: &mut CaseInputs,
    path: &str,
    parsed: FieldPath,
    field: &Field,
    value: &Value,
) -> Result<(), ToolError> {
    if means_unknown(value) {
        return Ok(());
    }
    let refused = || invalid_format(path, field, value);
    // `None` clears the field.
    let accepted = if value.is_null() {
        None
    } else {
        Some(field.kind.accept(value).ok_or_else(refused)?)
    };
    let changed = match (parsed, accepted) {
        (FieldPath::Field(name), None) => {
            inputs.clear_field(&name);
            Ok(())
        }
        (FieldPath::Field(name), Some(length)) if field.kind == Kind::List => {
            let length = length
                .as_u64()
                .and_then(|length| usize::try_from(length).ok())
                .filter(|length| *length <= MAX_LIST_LENGTH)
                .ok_or_else(refused)?;
            inputs.set_list_length(&name, length)
        }
        (FieldPath::Field(name), Some(value)) => {
            inputs.set_field(&name, value);
            Ok(())
        }
        (FieldPath::Item { list, index }, None) => inputs.remove_item(&list, index),
        (FieldPath::Item { .. }, Some(_)) => return Err(refused()),
        (FieldPath::ItemField { list, index, field }, value) => {
            inputs.set_item_field(&list, index, &field, value)
        }
    };
    changed.map_err(|conflict| list_conflict(path, value, &conflict))
}

fn unknown_case(case_id: &str) -> ToolError {
    ToolError::new(
        ErrorCode::UnknownCase,
        "Diesen Fall gibt es nicht. Rufe evaluate ohne case_id auf und schicke alle bekannten Angaben.",
    )
    .field("case_id")
    .received(json!(case_id))
}

fn invalid_format(path: &str, field: &Field, received: &Value) -> ToolError {
    let ask = match (&field.question, field.kind) {
        (Some(question), Kind::Date) => {
            format!(
                "Frage die Person nach dem genauen Tag: „{question} Bitte nennen Sie den genauen Tag.“"
            )
        }
        (Some(question), _) => format!("Frage die Person: „{question}“"),
        (None, _) => "Frage die Person danach.".to_owned(),
    };
    ToolError::new(
        ErrorCode::InvalidFormat,
        format!("{ask} Rufe danach evaluate mit dieser case_id erneut auf. Die übrigen Angaben sind gespeichert."),
    )
    .field(path)
    .expected(field.kind.expected())
    .received(received.clone())
}

fn list_conflict(path: &str, received: &Value, conflict: &ListConflict) -> ToolError {
    let list = path.split('[').next().unwrap_or(path);
    let hint = match conflict {
        ListConflict::WouldLoseInputs => format!(
            "Zu mehr Einträgen liegen schon Angaben vor. Frage, welcher Eintrag wegfällt, \
             und schicke für den ersten \"{list}[0]\": null, für den zweiten \"{list}[1]\": null."
        ),
        ListConflict::BehindEnd => format!(
            "So viele Einträge gibt es nicht. Schicke \"{list}\" mit der Anzahl \
             zusammen mit dieser Angabe. Ist die Anzahl nicht bekannt, frage danach."
        ),
    };
    ToolError::new(ErrorCode::ListConflict, hint)
        .field(path)
        .received(received.clone())
}

fn new_case_id() -> Result<String, ToolError> {
    let mut bytes = [0_u8; CASE_ID_BYTES];
    File::open(RANDOM_SOURCE)
        .and_then(|mut source| source.read_exact(&mut bytes))
        .map_err(|error| {
            eprintln!("cannot read {RANDOM_SOURCE}: {error}");
            ToolError::new(
                ErrorCode::Internal,
                "Der Server kann gerade keinen Fall anlegen. Sage der Person, dass sie es später versuchen soll.",
            )
        })?;
    let digits: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    Ok(format!("c_{digits}"))
}
