//! Evaluates cases: merges inputs, selects the version, renders the answer.

use std::collections::BTreeMap;

use chrono::{DateTime, NaiveDate, SecondsFormat, Utc};
use fachverfahren_expr::MissingInput;
use fachverfahren_rules::{
    Channel, Evaluation, Field, Input, Inputs, Outcome, Ruleset, comparable_text,
};
use serde_json::{Map, Value, json};

use crate::answer;
use crate::caller::Caller;
use crate::case_inputs::{CaseInputs, Stored};
use crate::case_store::{Case, CaseStore, StoredCase};
use crate::drafting;
use crate::field_value;
use crate::merge::{Merged, merge};
use crate::not_given;
use crate::review::{self, Review};
use crate::services::ServiceCatalog;
use crate::tool_error::{ErrorCode, ToolError};
use crate::tools::propose;

/// How many of the latest cases a search looks at. Each is evaluated anew.
const MAX_SEARCHED_CASES: u32 = 200;

/// Comes with a citizen's result, because models like to offer more.
const AFTER_A_RESULT: &str = "Nur wenn die Person ausdrücklich einen Antrag \
stellen will, rufe propose_submission mit dieser case_id auf.";

const WHEN_ASKED_WHY: &str = "Fragt die Person nach dem Grund oder Rechenweg, gib die Schritte aus \
explanation mit den Fundstellen wieder und begründe nichts selbst.";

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
    pub caller: Caller,
}

/// Evaluates cases of all services.
#[derive(Debug)]
pub struct Evaluator {
    pub(crate) services: ServiceCatalog,
    pub(crate) store: CaseStore,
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
        let change = |case: &mut Case| apply(newest, case, request);
        let updated = self
            .store
            .update(request.case_id, service, request.caller, now, change)
            .map_err(|error| internal(&error))?;
        let Some((case_id, case, merged)) = updated else {
            return Err(unknown_case(request.case_id));
        };
        if let Some(error) = merged.refused {
            return Err(error.case_id(case_id));
        }
        let mut answer = self
            .version(newest, &case, today)
            .and_then(|ruleset| self.answer(request.caller, ruleset, &case))
            .map_err(|error| error.case_id(case_id.as_str()))?;
        self.remember_shown(request.caller, &case_id, &answer)?;
        if drafting::is_computed(&answer) {
            let before = answer.get("hint").and_then(Value::as_str);
            let hint = [before.unwrap_or_default(), WHEN_ASKED_WHY].join(" ");
            answer.insert("hint".to_owned(), json!(hint.trim()));
        }
        if request.caller == Caller::Citizen && drafting::is_computed(&answer) {
            let before = answer.get("hint").and_then(Value::as_str);
            let hint = [before.unwrap_or_default(), AFTER_A_RESULT].join(" ");
            answer.insert("hint".to_owned(), json!(hint.trim()));
        }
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

    /// Notes that the citizen gets to know a result; only such a result can
    /// become a draft.
    fn remember_shown(
        &self,
        caller: Caller,
        case_id: &str,
        answer: &Map<String, Value>,
    ) -> Result<(), ToolError> {
        if caller != Caller::Citizen || !drafting::is_computed(answer) {
            return Ok(());
        }
        let fingerprint = drafting::fingerprint(answer);
        let noted = self.store.remember_shown(case_id, &fingerprint);
        noted.map_err(|error| internal(&error))
    }

    /// The ruleset that applies to a case of a service.
    pub(crate) fn ruleset(
        &self,
        service: &str,
        case: &Case,
        today: NaiveDate,
    ) -> Result<&Ruleset, ToolError> {
        let newest = self.services.newest(service);
        let newest = newest.ok_or_else(|| self.unknown_service(service))?;
        self.version(newest, case, today)
    }

    pub(crate) fn answer(
        &self,
        caller: Caller,
        ruleset: &Ruleset,
        case: &Case,
    ) -> Result<Map<String, Value>, ToolError> {
        let inputs = restore(ruleset, &case.inputs);
        let outcome: Outcome = Evaluation::new(ruleset, &inputs)
            .outcome()
            .map_err(|error| not_computable(ruleset, &error))?;
        let length_of = |list: &str| inputs.list_length(list);
        let mut answer = answer::render(ruleset, caller.channel(), length_of, &outcome);
        let visible = case.inputs.flat(|list, field| {
            find_field(ruleset, list, field)
                .is_some_and(|field| field.channels.contains(&caller.channel()))
        });
        let assumed = not_given::find(ruleset, &case.inputs);
        // The staff know the case from the file and need not confirm anything.
        if drafting::is_computed(&answer)
            && caller.channel() == Channel::Citizen
            && review::is_pending(&case.review, &assumed)
        {
            answer = review::question(&case.review, &assumed);
        }
        not_given::add(&mut answer, &assumed);
        answer.insert("inputs_so_far".to_owned(), json!(visible));
        answer.insert("version".to_owned(), json!(ruleset.version()));
        Ok(answer)
    }

    /// A stored case, if the caller may see it.
    pub(crate) fn stored_case(
        &self,
        id: &str,
        caller: Caller,
        now: DateTime<Utc>,
    ) -> Result<StoredCase, ToolError> {
        let found = self
            .store
            .get(id, caller, now)
            .map_err(|error| internal(&error))?;
        found.ok_or_else(|| {
            ToolError::new(
                ErrorCode::UnknownRecord,
                "Diesen Fall gibt es nicht, oder die Person darf ihn nicht sehen. \
                 Rufe find_records mit entity case auf, um die sichtbaren Fälle zu finden.",
            )
            .field("id")
            .received(json!(id))
        })
    }

    /// Shows a stored case without changing it, with the latest draft.
    pub(crate) fn case(
        &self,
        id: &str,
        caller: Caller,
        now: DateTime<Utc>,
        today: NaiveDate,
        approval_url: &str,
    ) -> Result<Value, ToolError> {
        let stored = self.stored_case(id, caller, now)?;
        let mut answer = self.show(&stored, caller, today)?;
        self.remember_shown(caller, id, &answer)?;
        let draft = self.store.latest_draft(id, now);
        if let Some(draft) = draft.map_err(|error| internal(&error))? {
            answer.insert("draft".to_owned(), propose::overview(&draft, approval_url));
        }
        answer.insert("today".to_owned(), json!(today.to_string()));
        answer.insert("binding".to_owned(), json!(false));
        Ok(Value::Object(answer))
    }

    /// Lists the cases that contain all words of `search`. Those that wait
    /// for the staff come first.
    pub(crate) fn find_cases(
        &self,
        search: &str,
        limit: usize,
        caller: Caller,
        now: DateTime<Utc>,
        today: NaiveDate,
    ) -> Result<Value, ToolError> {
        let stored = self
            .store
            .list(caller, now, MAX_SEARCHED_CASES)
            .map_err(|error| internal(&error))?;
        let words: Vec<String> = search.split_whitespace().map(comparable_text).collect();
        let mut found: Vec<Value> = stored
            .iter()
            .filter_map(|one| {
                // A case that cannot be evaluated must not hide the others.
                let answer = self.show(one, caller, today).ok()?;
                let text = comparable_text(&json!(answer).to_string());
                let matches = words.iter().all(|word| text.contains(word));
                matches.then(|| summary(&answer))
            })
            .collect();
        found.sort_by_key(|one| one.get("status") != Some(&json!("human_decides")));
        let total = found.len();
        found.truncate(limit);
        let hint = if total == 0 {
            "Kein Fall gefunden. Hast du search benutzt, rufe find_records noch einmal ohne search auf."
        } else {
            "human_decides heißt: Der Fall wartet auf die Sachbearbeitung. Einen Fall zeigt get_record \
             mit entity case und id, fortgesetzt wird er mit evaluate und der id als case_id."
        };
        Ok(json!({"entity": "case", "records": found, "total": total, "hint": hint}))
    }

    /// A stored case as an answer, with its owner and the last change.
    fn show(
        &self,
        stored: &StoredCase,
        caller: Caller,
        today: NaiveDate,
    ) -> Result<Map<String, Value>, ToolError> {
        let service = stored.service.as_str();
        let ruleset = self.ruleset(service, &stored.case, today)?;
        let mut answer = self.answer(caller, ruleset, &stored.case)?;
        let owner = stored.owner.as_deref().unwrap_or("anonymous");
        answer.insert("case_id".to_owned(), json!(stored.id));
        answer.insert("service".to_owned(), json!(service));
        answer.insert("owner".to_owned(), json!(owner));
        let changed_at = stored.changed_at.to_rfc3339_opts(SecondsFormat::Secs, true);
        answer.insert("changed_at".to_owned(), json!(changed_at));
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

/// One line about a case for a list.
fn summary(answer: &Map<String, Value>) -> Value {
    let question = answer
        .get("next_question")
        .and_then(|question| question.get("question"));
    let mut entry = json!({
        "id": answer.get("case_id"),
        "description": question.or_else(|| answer.get("answer_text")),
    });
    if let Some(entry) = entry.as_object_mut() {
        for key in ["service", "status", "wording", "owner", "changed_at"] {
            if let Some(value) = answer.get(key) {
                entry.insert(key.to_owned(), value.clone());
            }
        }
    }
    entry
}

fn nothing_asked(answer: &Value) -> ToolError {
    ToolError::new(
        ErrorCode::InvalidFormat,
        "Es ist keine Frage offen. Für eine Korrektur schicke inputs mit dem Feldnamen aus \
         inputs_so_far oder not_given, für einen neuen Fall lass case_id weg.",
    )
    .field("answer")
    .received(answer.clone())
}

/// Applies one call to a case.
fn apply(newest: &Ruleset, case: &mut Case, request: &Request<'_>) -> Merged {
    case.as_of = request.as_of.or(case.as_of);
    let channel = request.caller.channel();
    let asked = asked(newest, case, channel);
    let answer = request.answer.filter(|_| request.case_id.is_some());
    let element = match &asked {
        Some(Asked::Input(missing)) => missing.element.as_ref(),
        Some(Asked::Assumptions) | None => None,
    };
    let assumed = not_given::find(newest, &case.inputs).len();
    let mut merged = merge(newest, channel, &mut case.inputs, request.changes, element);
    let corrected = not_given::find(newest, &case.inputs).len() < assumed;
    if corrected && !matches!(case.review, Review::Confirmed(_)) {
        case.review = Review::Open;
    }
    // The answer comes last: these are the person's words, whereas
    // models sometimes repeat them in the inputs with a mistake.
    if let Some(answer) = answer {
        let refused = match &asked {
            Some(Asked::Input(missing)) => {
                let change = Map::from_iter([(missing.to_string(), answer.clone())]);
                merge(newest, channel, &mut case.inputs, &change, element).refused
            }
            // Their answer was about the assumption just corrected.
            Some(Asked::Assumptions) if corrected => None,
            Some(Asked::Assumptions) => review::take(newest, case, answer),
            // Models send corrections in both arguments now and then.
            None if !request.changes.is_empty() => None,
            None => Some(nothing_asked(answer)),
        };
        merged.refused = refused.or(merged.refused);
    }
    merged
}

/// What the last question was about.
enum Asked {
    Input(MissingInput),
    Assumptions,
}

/// The last question follows from the case, so it need not be stored.
fn asked(ruleset: &Ruleset, case: &Case, channel: Channel) -> Option<Asked> {
    let inputs = restore(ruleset, &case.inputs);
    match Evaluation::new(ruleset, &inputs).outcome().ok()? {
        Outcome::InputsMissing(field) | Outcome::HumanDecides { field, .. } => {
            Some(Asked::Input(field))
        }
        Outcome::InterpretationOpen { .. } => None,
        Outcome::Computed(_) => {
            let assumed = not_given::find(ruleset, &case.inputs);
            let is_pending = review::is_pending(&case.review, &assumed);
            (channel == Channel::Citizen && is_pending).then_some(Asked::Assumptions)
        }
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

pub(crate) fn internal(error: &dyn std::error::Error) -> ToolError {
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
