//! Evaluates cases: merges inputs, selects the version, renders the answer.

use std::collections::BTreeMap;

use chrono::{DateTime, NaiveDate, Utc};
use fachverfahren_expr::MissingInput;
use fachverfahren_rules::{Channel, Evaluation, Field, Input, Inputs, Outcome, Ruleset};
use serde_json::{Map, Value, json};

use crate::answer;
use crate::case_inputs::{CaseInputs, Stored};
use crate::case_store::{Case, CaseStore};
use crate::field_value;
use crate::merge::{Merged, merge};
use crate::services::ServiceCatalog;
use crate::tool_error::{ErrorCode, ToolError};

/// One call of `evaluate`.
#[derive(Debug)]
pub struct Request<'a> {
    /// The service to evaluate.
    pub service: &'a str,
    /// The case to continue; a new one is created without it.
    pub case_id: Option<&'a str>,
    /// New or changed inputs by path.
    pub changes: &'a Map<String, Value>,
    /// The person's answer to the last question of the case.
    pub answer: Option<&'a Value>,
    /// The day the person asks about.
    pub as_of: Option<NaiveDate>,
    /// Who sends the inputs.
    pub channel: Channel,
}

/// Evaluates cases of all services.
#[derive(Debug)]
pub struct Evaluator {
    pub(crate) services: ServiceCatalog,
    store: CaseStore,
}

impl Evaluator {
    /// Combines the rulesets with a store for cases.
    #[must_use]
    pub fn new(services: ServiceCatalog, store: CaseStore) -> Self {
        Self { services, store }
    }

    /// Merges the changes into the case and returns the next answer, or the
    /// error as the model sees it.
    ///
    /// # Errors
    ///
    /// Returns the JSON form of an error of the specification, section 9.
    pub fn evaluate(
        &self,
        request: &Request<'_>,
        now: DateTime<Utc>,
        today: NaiveDate,
    ) -> Result<Value, Value> {
        self.try_evaluate(request, now, today)
            .map_err(|error| json!(error))
    }

    pub(crate) fn try_evaluate(
        &self,
        request: &Request<'_>,
        now: DateTime<Utc>,
        today: NaiveDate,
    ) -> Result<Value, ToolError> {
        let service = request.service;
        let newest = self
            .services
            .newest(service)
            .ok_or_else(|| self.unknown_service(service))?;
        let change = |case: &mut Case| {
            case.as_of = request.as_of.or(case.as_of);
            let asked = asked_input(newest, &case.inputs);
            let answer = request.answer.filter(|_| request.case_id.is_some());
            let changes = match with_answer(request.changes, answer, asked.as_ref()) {
                Ok(changes) => changes,
                Err(error) => {
                    return Merged {
                        refused: Some(error),
                        ignored: Vec::new(),
                    };
                }
            };
            merge(
                newest,
                request.channel,
                &mut case.inputs,
                &changes,
                asked.as_ref().and_then(|asked| asked.element.as_ref()),
            )
        };
        let updated = self
            .store
            .update(request.case_id, service, now, change)
            .map_err(|error| internal(&error))?;
        let Some((case_id, case, merged)) = updated else {
            return Err(unknown_case(request.case_id));
        };
        if let Some(error) = merged.refused {
            return Err(error.case_id(case_id));
        }
        let mut answer = self
            .answer(request, newest, &case, today)
            .map_err(|error| error.case_id(case_id.as_str()))?;
        answer.insert("case_id".to_owned(), json!(case_id));
        answer.insert("today".to_owned(), json!(today.to_string()));
        answer.insert("binding".to_owned(), json!(false));
        if !merged.ignored.is_empty() {
            answer.insert("ignored_fields".to_owned(), json!(merged.ignored));
            if answer.contains_key("next_question") {
                let hint = "Die Feldnamen in ignored_fields gibt es nicht. Hat die Person \
                            next_question schon beantwortet, schicke ihre Worte als answer, \
                            ohne Feldnamen. Sonst stelle ihr die Frage.";
                answer.insert("hint".to_owned(), json!(hint));
            }
        }
        Ok(Value::Object(answer))
    }

    fn answer(
        &self,
        request: &Request<'_>,
        newest: &Ruleset,
        case: &Case,
        today: NaiveDate,
    ) -> Result<Map<String, Value>, ToolError> {
        let ruleset = self.version(newest, case, today)?;
        let inputs = restore(ruleset, &case.inputs);
        let outcome: Outcome = Evaluation::new(ruleset, &inputs)
            .outcome()
            .map_err(|error| not_computable(ruleset, &error))?;
        let length_of = |list: &str| inputs.list_length(list);
        let mut answer = answer::render(ruleset, request.channel, length_of, &outcome);
        let visible = case.inputs.flat(|list, field| {
            find_field(ruleset, list, field)
                .is_some_and(|field| field.channels.contains(&request.channel))
        });
        answer.insert("inputs_so_far".to_owned(), json!(visible));
        answer.insert("version".to_owned(), json!(ruleset.version()));
        Ok(answer)
    }

    /// The version that applies to the case. As long as the inputs that
    /// determine it are missing, that is the newest one.
    fn version<'a>(
        &'a self,
        newest: &'a Ruleset,
        case: &Case,
        today: NaiveDate,
    ) -> Result<&'a Ruleset, ToolError> {
        let day = if newest.has_version_date() {
            let inputs = restore(newest, &case.inputs);
            let day = Evaluation::new(newest, &inputs).version_date();
            match day.map_err(|error| not_computable(newest, &error))? {
                Some(day) => day,
                None => return Ok(newest),
            }
        } else {
            case.as_of.unwrap_or(today)
        };
        let service = newest.header.id.as_str();
        self.services
            .valid_on(service, day)
            .ok_or_else(|| self.no_version(service, day))
    }

    fn unknown_service(&self, service: &str) -> ToolError {
        ToolError::new(
            ErrorCode::UnknownService,
            "Benutze eine Leistung aus expected.",
        )
        .field("service")
        .expected(self.services.ids().join(", "))
        .received(json!(service))
    }

    fn no_version(&self, service: &str, day: NaiveDate) -> ToolError {
        let periods: Vec<String> = self
            .services
            .versions(service)
            .map(|one| match one.header.valid_to {
                Some(last) => format!("{} bis {last}", one.header.valid_from),
                None => format!("ab {}", one.header.valid_from),
            })
            .collect();
        ToolError::new(
            ErrorCode::NoVersion,
            "Sage der Person, für welche Zeiträume eine Berechnung möglich ist (expected).",
        )
        .expected(periods.join(", "))
        .received(json!(day.to_string()))
    }
}

/// Files the answer under the path of the input that was asked for.
fn with_answer(
    changes: &Map<String, Value>,
    answer: Option<&Value>,
    asked: Option<&MissingInput>,
) -> Result<Map<String, Value>, ToolError> {
    let mut changes = changes.clone();
    if let Some(answer) = answer {
        let Some(asked) = asked else {
            return Err(ToolError::new(
                ErrorCode::InvalidFormat,
                "Es ist keine Frage offen. Für eine Korrektur schicke inputs mit dem Feldnamen aus \
                 inputs_so_far, für einen neuen Fall lass case_id weg.",
            )
            .field("answer")
            .received(answer.clone()));
        };
        // An explicitly named input is more specific than the answer.
        changes
            .entry(asked.to_string())
            .or_insert_with(|| answer.clone());
    }
    Ok(changes)
}

/// The input the last question was about. It follows from the inputs, so it
/// need not be stored.
fn asked_input(ruleset: &Ruleset, inputs: &CaseInputs) -> Option<MissingInput> {
    let inputs = restore(ruleset, inputs);
    match Evaluation::new(ruleset, &inputs).outcome().ok()? {
        Outcome::InputsMissing(field) | Outcome::HumanDecides { field, .. } => Some(field),
        Outcome::InterpretationOpen { .. } | Outcome::Computed(_) => None,
    }
}

fn find_field<'a>(ruleset: &'a Ruleset, list: Option<&str>, field: &str) -> Option<&'a Field> {
    match (ruleset.input(list.unwrap_or(field))?, list) {
        (Input::Field(field), None) => Some(field),
        (Input::List(list), Some(_)) => list.fields.iter().find(|one| one.name == field),
        (Input::Field(_), Some(_)) | (Input::List(_), None) => None,
    }
}

/// Reads the stored inputs for a version. What this version does not know or
/// accept counts as not given, so that the person is asked again.
fn restore(ruleset: &Ruleset, stored: &CaseInputs) -> Inputs {
    let given = |list: Option<&str>, name: &str, stored: &Stored| {
        let field = find_field(ruleset, list, name)?;
        field_value::restore(field, stored.channel, &stored.value)
    };
    let mut inputs = Inputs::default();
    for (name, value) in &stored.fields {
        if let Some(given) = given(None, name, value) {
            inputs.set(name, given);
        }
    }
    for (list, items) in &stored.lists {
        let elements = items
            .iter()
            .map(|item| {
                item.iter()
                    .filter_map(|(name, value)| {
                        Some((name.clone(), given(Some(list), name, value)?))
                    })
                    .collect::<BTreeMap<_, _>>()
            })
            .collect();
        inputs.set_list(list, elements);
    }
    inputs
}

fn unknown_case(case_id: Option<&str>) -> ToolError {
    ToolError::new(
        ErrorCode::UnknownCase,
        "Diesen Fall gibt es nicht oder nicht mehr. Rufe evaluate ohne case_id auf und schicke alle bekannten Angaben.",
    )
    .field("case_id")
    .received(json!(case_id))
}

fn internal(error: &dyn std::error::Error) -> ToolError {
    eprintln!("evaluate failed: {error}");
    ToolError::new(
        ErrorCode::Internal,
        "Der Server ist gestört. Sage der Person, dass sie es später versuchen soll.",
    )
}

fn not_computable(ruleset: &Ruleset, error: &dyn std::error::Error) -> ToolError {
    eprintln!("{} cannot evaluate a case: {error}", ruleset.version());
    ToolError::new(
        ErrorCode::Internal,
        "Mit diesen Angaben ist keine Berechnung möglich. Lass die Person ihre Angaben prüfen, \
         vor allem Daten. Stimmen sie, verweise an die Sachbearbeitung.",
    )
}
