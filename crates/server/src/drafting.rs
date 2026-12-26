//! Turns computed cases into drafts, and checks drafts before their approval.

use chrono::{DateTime, NaiveDate, Utc};
use fachverfahren_rules::{Field, Given, Input, ListInput, Ruleset};
use serde_json::{Map, Value, json};

use crate::caller::Caller;
use crate::case_inputs::{CaseInputs, Stored};
use crate::consensus;
use crate::draft_store::{Decision, Draft, DraftContent, DraftState, Entry, NewDraft, Origin};
use crate::evaluator::{Evaluator, internal};
use crate::field_value;
use crate::german;
use crate::tool_error::{ErrorCode, ToolError};

/// What became of the attempt to close a draft.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Closing {
    Done,
    /// The ruleset gives another result by now.
    Outdated,
    /// Closed or expired before.
    NotOpen,
}

/// Identifies a result, to notice when it differs from what the person knows.
pub(crate) fn fingerprint(answer: &Map<String, Value>) -> String {
    let part = |key: &str| answer.get(key);
    json!([part("version"), part("result"), part("answer_text")]).to_string()
}

/// Whether the answer contains a result.
pub(crate) fn is_computed(answer: &Map<String, Value>) -> bool {
    answer.get("status").and_then(Value::as_str) == Some("computed")
}

impl Evaluator {
    /// Evaluates the case again and stores the result as a draft.
    pub(crate) fn propose(
        &self,
        case_id: &str,
        caller: Caller,
        now: DateTime<Utc>,
        today: NaiveDate,
    ) -> Result<Draft, ToolError> {
        let Some(owner) = caller.owner().filter(|_| caller == Caller::Citizen) else {
            return Err(not_a_citizen(caller));
        };
        let stored = self.stored_case(case_id, caller, now)?;
        let ruleset = self.ruleset(&stored.service, &stored.case, today)?;
        let answer = self.answer(caller, ruleset, &stored.case)?;
        if !is_computed(&answer) {
            let hint = "Ein Entwurf braucht ein Ergebnis. Rufe evaluate mit dieser case_id auf, \
                        bis der Status computed ist.";
            return Err(ToolError::new(ErrorCode::CaseNotComputed, hint).case_id(case_id));
        }
        // An information may rest on a rough date, an application may not.
        if let Some(day) = consensus::first_rough(ruleset, &stored.case.inputs) {
            let hint = format!(
                "Ein Antrag braucht den genauen Tag. Frage die Person danach und schicke ihre Antwort \
                 mit evaluate in inputs unter {day}. Lege den Entwurf danach an."
            );
            return Err(ToolError::new(ErrorCode::CaseNotComputed, hint)
                .field(day.to_string())
                .case_id(case_id));
        }
        let fingerprint = fingerprint(&answer);
        if stored.shown.as_ref() != Some(&fingerprint) {
            let hint = "Dieses Ergebnis kennt die Person noch nicht. Rufe evaluate mit dieser case_id \
                        auf, nenne ihr answer_text und frage, ob sie den Entwurf noch möchte.";
            return Err(ToolError::new(ErrorCode::ResultChanged, hint).case_id(case_id));
        }
        let content = DraftContent {
            entries: entries(ruleset, &stored.case.inputs),
            answer_text: text(answer.get("answer_text")),
            assumptions: answer
                .get("assumptions")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|one| text(one.get("assumption")))
                .collect(),
            fingerprint,
            case: stored.case,
        };
        let new = NewDraft {
            case_id,
            service: &stored.service,
            version: &ruleset.version(),
            content: &content,
        };
        let draft = self.store.add_draft(&new, owner, now);
        draft.map_err(|error| internal(&error))
    }

    /// One draft of the caller.
    pub(crate) fn draft(
        &self,
        id: &str,
        caller: Caller,
        now: DateTime<Utc>,
    ) -> Result<Option<Draft>, ToolError> {
        let draft = self.store.draft(id, caller, now);
        draft.map_err(|error| internal(&error))
    }

    /// The drafts of the caller that still wait.
    pub(crate) fn open_drafts(
        &self,
        caller: Caller,
        now: DateTime<Utc>,
    ) -> Result<Vec<Draft>, ToolError> {
        let drafts = self.store.open_drafts(caller, now);
        drafts.map_err(|error| internal(&error))
    }

    /// Whether the ruleset still gives the result the draft shows.
    pub(crate) fn is_current(&self, draft: &Draft, today: NaiveDate) -> bool {
        let case = &draft.content.case;
        let answer = self
            .ruleset(&draft.service, case, today)
            .and_then(|ruleset| self.answer(Caller::Citizen, ruleset, case));
        answer.is_ok_and(|answer| fingerprint(&answer) == draft.content.fingerprint)
    }

    /// Approves or discards a draft. The approval page is the only caller; no
    /// tool leads here.
    pub(crate) fn close_draft(
        &self,
        draft: &Draft,
        caller: Caller,
        decision: Decision,
        now: DateTime<Utc>,
        today: NaiveDate,
    ) -> Result<Closing, ToolError> {
        if draft.state != DraftState::Created {
            return Ok(Closing::NotOpen);
        }
        if decision == Decision::Approve && !self.is_current(draft, today) {
            return Ok(Closing::Outdated);
        }
        let closed = self.store.close_draft(&draft.id, caller, decision, now);
        let closed = closed.map_err(|error| internal(&error))?;
        Ok(if closed {
            Closing::Done
        } else {
            Closing::NotOpen
        })
    }
}

fn not_a_citizen(caller: Caller) -> ToolError {
    match caller {
        Caller::Caseworker => ToolError::new(
            ErrorCode::RoleNotAllowed,
            "Einen Entwurf kann nur der Bürger anlegen. Sage das und versuche es nicht erneut.",
        ),
        Caller::Anonymous | Caller::Citizen => ToolError::new(
            ErrorCode::KeyRequired,
            "Einen Entwurf kann nur anlegen, wer als Bürger angemeldet ist. Sage das der Person.",
        ),
    }
}

fn text(value: Option<&Value>) -> String {
    value.and_then(Value::as_str).unwrap_or_default().to_owned()
}

/// All inputs in the order of the ruleset, as the citizen reads them.
fn entries(ruleset: &Ruleset, inputs: &CaseInputs) -> Vec<Entry> {
    let mut entries = Vec::new();
    for input in &ruleset.inputs {
        match input {
            Input::Field(field) => {
                let stored = inputs.fields.get(&field.name);
                let mut entry = stored.and_then(|stored| entry("", field, stored));
                if let Some(entry) = &mut entry
                    && inputs.found.contains_key(&field.name)
                {
                    entry.origin = Origin::Register;
                }
                entries.extend(entry);
            }
            Input::List(list) => add_list(&mut entries, list, inputs),
        }
    }
    entries
}

fn add_list(entries: &mut Vec<Entry>, list: &ListInput, inputs: &CaseInputs) {
    let Some(items) = inputs.lists.get(&list.name) else {
        return;
    };
    entries.push(Entry {
        question: list.question.text.clone().unwrap_or(list.name.clone()),
        answer: items.len().to_string(),
        origin: Origin::Assistant,
    });
    for (item, number) in items.iter().zip(1_usize..) {
        let label = list.item_label.as_ref().unwrap_or(&list.name);
        let prefix = format!("{label} {number}: ");
        for field in &list.fields {
            let stored = item.get(&field.name);
            entries.extend(stored.and_then(|stored| entry(&prefix, field, stored)));
        }
    }
}

/// `None` if this version of the ruleset does not use the value.
fn entry(prefix: &str, field: &Field, stored: &Stored) -> Option<Entry> {
    let answer = match field_value::restore(field, stored.channel, &stored.value)? {
        Given::Unclassified(wording) => wording,
        // Kept in the words of the person, if they are words.
        Given::Value(value) => match german::readable(&value) {
            Some(text) => text,
            None => text(Some(&stored.value)).replace('_', " "),
        },
    };
    let question = field.question.text.as_ref().unwrap_or(&field.name);
    Some(Entry {
        question: format!("{prefix}{question}"),
        answer,
        origin: match stored.channel {
            fachverfahren_rules::Channel::Citizen => Origin::Assistant,
            fachverfahren_rules::Channel::Caseworker => Origin::Caseworker,
        },
    })
}
