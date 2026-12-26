//! Evaluates cases: merges inputs, selects the version, renders the answer.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, NaiveDate, SecondsFormat, Utc};
use fachverfahren_expr::{Element, MissingInput};
use fachverfahren_rules::{
    Channel, Evaluation, Field, Input, Inputs, Outcome, Ruleset, comparable_text,
};
use serde_json::{Map, Value, json};

use crate::answer;
use crate::assumptions;
use crate::caller::Caller;
use crate::case_inputs::{CaseInputs, Stored};
use crate::case_store::{Case, CaseStore, StoredCase};
use crate::choice::{self, Choice};
use crate::consensus::Verdict;
use crate::coverage;
use crate::drafting;
use crate::field_value;
use crate::lookup::{self, Instead};
use crate::merge::{Merged, merge};
use crate::register_file::Registers;
use crate::review::{self, Review};
use crate::services::ServiceCatalog;
use crate::tool_error::{ErrorCode, ToolError};
use crate::tools::propose;
use crate::understand;
use crate::wording;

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
    /// What the person wrote before the server asked anything; only looked at
    /// when a case is created.
    pub message: Option<&'a str>,
    /// The person's answer to the last question of the case.
    pub answer: Option<&'a Value>,
    /// The day the person asks about.
    pub as_of: Option<NaiveDate>,
    /// Who sends the inputs.
    pub caller: Caller,
    /// Whether the person chose the service themselves.
    pub is_service_chosen: bool,
}

/// Evaluates cases of all services.
#[derive(Debug)]
pub struct Evaluator {
    pub(crate) services: ServiceCatalog,
    pub(crate) store: CaseStore,
    registers: Registers,
}

impl Evaluator {
    /// Combines the rulesets with a store for cases and registers to look
    /// inputs up in.
    #[must_use]
    pub fn new(services: ServiceCatalog, store: CaseStore, registers: Registers) -> Self {
        Self {
            services,
            store,
            registers,
        }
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
        let Some(case_id) = request.case_id else {
            let asked = self.ask_for_service(request, now, today)?;
            return asked.map_or_else(|| self.advance(request, None, now, today), Ok);
        };
        let choice = self.store.choice(case_id, request.caller);
        match choice.map_err(|error| internal(&error))? {
            Some((service, Choice::Pending { message, services })) => {
                let said = request.answer.and_then(Value::as_str).unwrap_or_default();
                let rulesets = self.services.current(today);
                let candidates: Vec<&Ruleset> = rulesets
                    .into_iter()
                    .filter(|one| services.contains(&one.header.id))
                    .collect();
                // If the words do not tell, the model may have understood them.
                let by_model = || {
                    let is_new = request.service != service;
                    let mut same = candidates
                        .iter()
                        .filter(|one| is_new && one.header.id == request.service);
                    same.next().copied()
                };
                let Some(chosen) = choice::named(&candidates, said).or_else(by_model) else {
                    return Ok(asked_for_service(&candidates, case_id, today));
                };
                let service = chosen.header.id.as_str();
                let settled = self.store.settle(case_id, service);
                settled.map_err(|error| internal(&error))?;
                let request = Request {
                    service,
                    answer: None,
                    ..*request
                };
                self.advance(&request, Some(&message), now, today)
            }
            Some((service, Choice::Settled)) => {
                let request = Request {
                    service: &service,
                    ..*request
                };
                self.advance(&request, None, now, today)
            }
            None => self.advance(request, None, now, today),
        }
    }

    /// Asks which service is meant, if the first message leaves it open.
    fn ask_for_service(
        &self,
        request: &Request<'_>,
        now: DateTime<Utc>,
        today: NaiveDate,
    ) -> Result<Option<Value>, ToolError> {
        let answer = request.answer.and_then(Value::as_str);
        let said: Vec<&str> = [request.message, answer].into_iter().flatten().collect();
        let message = said.join("\n");
        let candidates = choice::open(&self.services.current(today), request.service, &message);
        if request.is_service_chosen || candidates.is_empty() {
            return Ok(None);
        }
        let services = candidates.iter().map(|one| one.header.id.clone()).collect();
        let remember = |case: &mut Case| {
            case.choice = Some(Choice::Pending { message, services });
        };
        let created = self
            .store
            .update(None, request.service, request.caller, now, remember)
            .map_err(|error| internal(&error))?;
        Ok(created.map(|(case_id, ..)| asked_for_service(&candidates, &case_id, today)))
    }

    /// Continues a case, or begins it with the first message.
    fn advance(
        &self,
        request: &Request<'_>,
        first: Option<&str>,
        now: DateTime<Utc>,
        today: NaiveDate,
    ) -> Result<Value, ToolError> {
        let service = request.service;
        let newest = self
            .services
            .newest(service)
            .ok_or_else(|| self.unknown_service(service))?;
        if is_not_covered(newest, request, first, today) {
            return Ok(coverage::answer(&self.services.current(today)));
        }
        // The person answers what the version that applies to the case asked.
        let change = |case: &mut Case| {
            let current = self.version(newest, case, today).unwrap_or(newest);
            apply((&self.registers, current), case, request, first, today)
        };
        let updated = self
            .store
            .update(request.case_id, service, request.caller, now, change)
            .map_err(|error| internal(&error))?;
        let Some((case_id, case, merged)) = updated else {
            return Err(unknown_case(request.case_id));
        };
        if let Some(error) = merged.refused {
            let said = request.answer.and_then(Value::as_str);
            let is_citizen = request.caller.channel() == Channel::Citizen;
            if is_citizen && said.is_some_and(|said| coverage::names_other_matter(newest, said)) {
                return Ok(coverage::answer(&self.services.current(today)));
            }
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
        let verdict = lookup::evaluate(&self.registers, ruleset, &case.inputs)
            .map_err(|error| not_computable(ruleset, &error))?;
        let length_of = |list: &str| inputs.list_length(list);
        let mut answer = match &verdict {
            Verdict::Settled(outcome) => {
                answer::render(ruleset, caller.channel(), length_of, outcome)
            }
            Verdict::DependsOn(day) => answer::exact_day(ruleset, caller.channel(), length_of, day),
        };
        let visible = case.inputs.flat(|list, field| {
            find_field(ruleset, list, field)
                .is_some_and(|field| field.channels.contains(&caller.channel()))
        });
        let assumed = assumptions::find(ruleset, &case.inputs);
        // The staff know the case from the file and need not confirm anything.
        if drafting::is_computed(&answer)
            && caller.channel() == Channel::Citizen
            && review::is_pending(&case.review, &assumed)
        {
            answer = review::question(&case.review, &assumed);
        }
        assumptions::add(&mut answer, &assumed);
        let sources = (&self.registers, ruleset);
        lookup::tell_not_found(&mut answer, sources, &case.inputs, &verdict);
        lookup::explain(&mut answer, &case.inputs);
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

/// Whether the citizen asks for something no service covers, as far as the
/// words tell before they are entered.
fn is_not_covered(
    ruleset: &Ruleset,
    request: &Request<'_>,
    first: Option<&str>,
    today: NaiveDate,
) -> bool {
    if request.caller.channel() != Channel::Citizen {
        return false;
    }
    let answer = request.answer.and_then(Value::as_str);
    let is_new = request.case_id.is_none();
    if !is_new && answer.is_some_and(|said| coverage::is_none_of_the_options(ruleset, said)) {
        return true;
    }
    let begins_with = if is_new {
        [request.message, answer]
    } else {
        [first, None]
    };
    // `Eine Kopie meines Reisepasses` is about a copy.
    begins_with.into_iter().flatten().any(|said| {
        coverage::names_other_matter(ruleset, said)
            && !understand(
                // An address says nothing about the matter.
                (&Registers::default(), ruleset),
                &mut Case::default(),
                said,
                false,
                today,
            )
    })
}

fn asked_for_service(candidates: &[&Ruleset], case_id: &str, today: NaiveDate) -> Value {
    let mut answer = choice::question(candidates);
    answer.insert("case_id".to_owned(), json!(case_id));
    answer.insert("today".to_owned(), json!(today.to_string()));
    answer.insert("binding".to_owned(), json!(false));
    Value::Object(answer)
}

/// Applies one call to a case; `first` is what the person wrote before the
/// server asked for the service.
fn apply(
    rules: (&Registers, &Ruleset),
    case: &mut Case,
    request: &Request<'_>,
    first: Option<&str>,
    today: NaiveDate,
) -> Merged {
    let (registers, ruleset) = rules;
    case.as_of = request.as_of.or(case.as_of);
    let channel = request.caller.channel();
    let asked = asked(rules, case, channel);
    let element = match &asked {
        Some(Asked::Input(missing)) => missing.element.as_ref(),
        Some(Asked::Assumptions) | None => None,
    };
    // Before the first question there is nothing to answer.
    // Later on, some models repeat the whole conversation as the message.
    let (answer, first) = match request.case_id {
        Some(_) => (request.answer, [first, None]),
        None => {
            let answer = request.answer.and_then(Value::as_str);
            (None, [request.message, answer])
        }
    };
    let before = labels(ruleset, case);
    let inputs = &mut case.inputs;
    let inputs_before = inputs.clone();
    let mut merged = enter(ruleset, channel, inputs, request.changes, element, today);
    // Whoever just says yes corrects nothing, whatever the model adds to it.
    let is_yes = channel == Channel::Citizen
        && matches!(asked, Some(Asked::Assumptions))
        && !matches!(case.review, Review::Wrong(_) | Review::Doubted)
        && answer
            .and_then(Value::as_str)
            .is_some_and(wording::is_plain_yes);
    if is_yes && !labels(ruleset, case).is_superset(&before) {
        case.inputs = inputs_before;
        merged.refused = None;
    }
    if channel == Channel::Citizen {
        for text in first.into_iter().flatten() {
            understand(rules, case, text, false, today);
        }
    }
    lookup::fill(registers, ruleset, case, today);
    let corrected = !labels(ruleset, case).is_superset(&before);
    if corrected && !matches!(case.review, Review::Confirmed(_)) {
        case.review = Review::Open;
    }
    // The answer comes last: these are the person's words, whereas
    // models sometimes repeat them in the inputs with a mistake.
    if let Some(answer) = answer {
        let refused = answer_asked(rules, case, request, (asked, corrected), answer, today);
        merged.refused = refused.or(merged.refused);
        lookup::fill(registers, ruleset, case, today);
    }
    merged
}

/// Applies the answer to the last question; returns why it was refused.
fn answer_asked(
    rules: (&Registers, &Ruleset),
    case: &mut Case,
    request: &Request<'_>,
    (asked, corrected): (Option<Asked>, bool),
    answer: &Value,
    today: NaiveDate,
) -> Option<ToolError> {
    let channel = request.caller.channel();
    match &asked {
        Some(Asked::Input(missing)) => take_answer(rules, (channel, today), case, missing, answer),
        // Their answer was about the assumption just corrected.
        Some(Asked::Assumptions) if corrected => None,
        Some(Asked::Assumptions) => {
            let is_about_one = matches!(case.review, Review::Wrong(_));
            let text = answer.as_str().filter(|_| !is_about_one);
            if text.is_some_and(|text| understand(rules, case, text, true, today)) {
                case.review = Review::Open;
                None
            } else {
                review::take(rules.1, case, answer, today)
            }
        }
        // Models send corrections in both arguments now and then.
        None if !request.changes.is_empty() => None,
        None => Some(nothing_asked(answer)),
    }
}

/// The assumptions of a case in words, to notice when one is corrected.
fn labels(ruleset: &Ruleset, case: &Case) -> BTreeSet<String> {
    let assumed = assumptions::find(ruleset, &case.inputs);
    assumed.iter().map(assumptions::Assumption::label).collect()
}

/// Merges inputs somebody entered. What was only understood before and is
/// changed now needs no confirmation any more.
fn enter(
    ruleset: &Ruleset,
    channel: Channel,
    inputs: &mut CaseInputs,
    changes: &Map<String, Value>,
    asked: Option<&Element>,
    today: NaiveDate,
) -> Merged {
    let understood = std::mem::take(&mut inputs.understood);
    let before: Vec<_> = understood
        .into_iter()
        .map(|path| (inputs.value(&path), path))
        .collect();
    let merged = merge(ruleset, channel, inputs, changes, asked, today);
    let kept = before
        .into_iter()
        .filter(|(value, path)| inputs.value(path) == *value)
        .map(|(_, path)| path);
    inputs.understood = kept.collect();
    let understood = &inputs.understood;
    inputs.found.retain(|path, _| understood.contains(path));
    merged
}

/// Looks for further inputs in the person's words; returns whether there are
/// any. Only inputs not given yet are added, unless `may_replace` is set.
fn understand(
    (registers, ruleset): (&Registers, &Ruleset),
    case: &mut Case,
    text: &str,
    may_replace: bool,
    today: NaiveDate,
) -> bool {
    let found = understand::find(ruleset, &case.inputs, text, today);
    let mut inputs = found.inputs;
    inputs.retain(|path, _| may_replace || case.inputs.value(path).is_none());
    // Whatever is refused here will be asked for.
    merge(
        ruleset,
        Channel::Citizen,
        &mut case.inputs,
        &inputs,
        None,
        today,
    );
    let inputs_so_far = &mut case.inputs;
    let mut has_any = lookup::mention(registers, ruleset, inputs_so_far, text, may_replace);
    for (path, value) in inputs {
        if case.inputs.value(&path) == Some(value) {
            case.inputs.understood.insert(path);
            has_any = true;
        }
    }
    // While the assumptions are discussed, `review` finds out what is meant.
    if !may_replace
        && case.review == Review::Open
        && let Some(path) = found.undated
    {
        case.review = Review::Wrong(path);
    }
    has_any
}

/// Takes the answer to a question about an input; returns why it was refused.
fn take_answer(
    rules: (&Registers, &Ruleset),
    (channel, today): (Channel, NaiveDate),
    case: &mut Case,
    missing: &MissingInput,
    answer: &Value,
) -> Option<ToolError> {
    let (registers, ruleset) = rules;
    let path = missing.to_string();
    let list = missing
        .element
        .as_ref()
        .map(|element| element.list.as_str());
    let field = find_field(ruleset, list, &missing.name);
    if let Some(field) = field
        && lookup::is_about_object(registers, field)
    {
        return lookup::take(registers, ruleset, case, (field, answer), today);
    }
    match lookup::instead_of_value(rules, &mut case.inputs, missing, answer) {
        Instead::Value => {}
        Instead::Object => return None,
        Instead::Refused(error) => return Some(error),
    }
    let text = answer.as_str().filter(|_| channel == Channel::Citizen);
    let mut wording = None;
    if let (Some(field), Some(text)) = (field, text)
        && field_value::is_unknown_wording(field, text)
    {
        if field_value::is_other(field, text) {
            return Some(in_own_words(field, &path));
        }
        wording = understand::wording(field, text);
        let asks_again = wording.is_none() && field_value::asks_again(field);
        if asks_again && case.inputs.asked_again.insert(path.clone()) {
            return Some(unknown_wording(field, &path, text));
        }
    }
    // What the server made of `letzte Woche` the person should see.
    let is_relative = field.is_some_and(|field| field_value::is_relative(field, answer, today));
    let is_understood = wording.is_some() || (channel == Channel::Citizen && is_relative);
    let value = wording.map_or_else(|| answer.clone(), Value::String);
    let change = Map::from_iter([(path.clone(), value)]);
    let element = missing.element.as_ref();
    let before = case.inputs.value(&path);
    let inputs = &mut case.inputs;
    let refused = enter(ruleset, channel, inputs, &change, element, today).refused;
    if is_understood && refused.is_none() {
        case.inputs.understood.insert(path.clone());
    }
    if let Some(text) = text {
        understand(rules, case, text, false, today);
    }
    // `Geboren am 1.5.2020, bei uns seit 1.7.2020` answers both questions.
    refused.filter(|_| case.inputs.value(&path) == before)
}

/// Asks for something that is not among the common options.
fn in_own_words(field: &Field, path: &str) -> ToolError {
    let mut question = field_value::field_question(field, Channel::Citizen, path, "");
    if let Some(question) = question.as_object_mut() {
        question.remove("options");
    }
    let asked = field.question.text.as_deref().unwrap_or_default();
    let hint = format!(
        "Die Person hat angegeben, dass keine der Möglichkeiten passt. Stelle ihr die Frage noch einmal \
         ohne Auswahl: „{asked}“ Schicke ihre Worte als answer mit dieser case_id."
    );
    ToolError::new(ErrorCode::ValueNotAllowed, hint)
        .field(path)
        .expected("Text")
        .next_question(question)
}

/// Asks once more before the staff have to decide about a wording.
fn unknown_wording(field: &Field, path: &str, text: &str) -> ToolError {
    let question = field.question.text.as_deref().unwrap_or_default();
    let candidates = understand::candidates(field, text);
    let hint = if candidates.is_empty() {
        format!("Frage die Person noch einmal, in wenigen Worten: „{question}“")
    } else {
        format!(
            "Frage die Person, was sie meint: {}?",
            candidates.join(" oder ")
        )
    };
    let hint = format!("{hint} Schicke ihre Antwort als answer mit dieser case_id.");
    ToolError::new(ErrorCode::ValueNotAllowed, hint)
        .field(path)
        .expected("Text")
        .received(json!(text))
        .next_question(field_value::field_question(
            field,
            Channel::Citizen,
            path,
            "",
        ))
}

/// What the last question was about.
enum Asked {
    Input(MissingInput),
    Assumptions,
}

/// The last question follows from the case, so it need not be stored.
fn asked(
    (registers, ruleset): (&Registers, &Ruleset),
    case: &Case,
    channel: Channel,
) -> Option<Asked> {
    let outcome = match lookup::evaluate(registers, ruleset, &case.inputs).ok()? {
        Verdict::Settled(outcome) => outcome,
        Verdict::DependsOn(field) => return Some(Asked::Input(field)),
    };
    match outcome {
        Outcome::InputsMissing(field) | Outcome::HumanDecides { field, .. } => {
            Some(Asked::Input(field))
        }
        Outcome::InterpretationOpen { .. } => None,
        Outcome::Computed(_) => {
            let assumed = assumptions::find(ruleset, &case.inputs);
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
pub(crate) fn restore(ruleset: &Ruleset, stored: &CaseInputs) -> Inputs {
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
