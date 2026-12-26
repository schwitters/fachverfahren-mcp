//! Keeps drafts and the applications that come from approved drafts.

use chrono::{DateTime, TimeDelta, Utc};
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use crate::caller::Caller;
use crate::case_store::{Case, CaseStore, StoreError, new_id};

/// How long a draft can be approved.
const LIFETIME: TimeDelta = TimeDelta::days(7);

const DRAFT_PREFIX: &str = "d_";
const APPLICATION_PREFIX: &str = "a_";

/// The content of a draft never changes; an application refers to it.
pub(crate) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS drafts (
        id TEXT PRIMARY KEY,
        case_id TEXT NOT NULL,
        owner TEXT NOT NULL,
        service TEXT NOT NULL,
        version TEXT NOT NULL,
        content TEXT NOT NULL,
        state TEXT NOT NULL,
        created_at INTEGER NOT NULL,
        valid_until INTEGER NOT NULL,
        closed_at INTEGER
    ) STRICT;
    CREATE INDEX IF NOT EXISTS drafts_case_id ON drafts (case_id);
    CREATE TABLE IF NOT EXISTS applications (
        id TEXT PRIMARY KEY,
        draft_id TEXT NOT NULL UNIQUE REFERENCES drafts (id),
        created_at INTEGER NOT NULL
    ) STRICT;
";

const SELECT: &str = "
    SELECT drafts.id, case_id, service, version, content, state, drafts.created_at, valid_until,
           applications.id
    FROM drafts LEFT JOIN applications ON draft_id = drafts.id";

/// Where a draft stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DraftState {
    /// Waits for the citizen.
    Created,
    Approved,
    Discarded,
    Expired,
}

const CREATED: &str = "created";
const APPROVED: &str = "approved";
const DISCARDED: &str = "discarded";

/// Who entered a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Origin {
    /// The language model, on behalf of the citizen.
    Assistant,
    Caseworker,
    /// The server, from a register.
    Register,
}

/// One input as the citizen reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Entry {
    pub(crate) question: String,
    pub(crate) answer: String,
    pub(crate) origin: Origin,
}

/// What the citizen approves, exactly as it is shown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DraftContent {
    pub(crate) case: Case,
    pub(crate) entries: Vec<Entry>,
    pub(crate) answer_text: String,
    pub(crate) assumptions: Vec<String>,
    /// Identifies the result; see [`crate::drafting::fingerprint`].
    pub(crate) fingerprint: String,
}

/// A draft before it has an identifier.
#[derive(Debug)]
pub(crate) struct NewDraft<'a> {
    pub(crate) case_id: &'a str,
    pub(crate) service: &'a str,
    pub(crate) version: &'a str,
    pub(crate) content: &'a DraftContent,
}

#[derive(Debug, Clone)]
pub(crate) struct Draft {
    pub(crate) id: String,
    pub(crate) case_id: String,
    pub(crate) service: String,
    pub(crate) version: String,
    pub(crate) content: DraftContent,
    pub(crate) state: DraftState,
    pub(crate) created_at: DateTime<Utc>,
    pub(crate) valid_until: DateTime<Utc>,
    /// Present once the draft was approved.
    pub(crate) application_id: Option<String>,
}

/// What the citizen does with a draft.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Decision {
    Approve,
    Discard,
}

impl CaseStore {
    /// Stores a draft and closes older open ones of the same case, so that no
    /// two of them can be approved.
    ///
    /// If the latest draft has the same content and is open or approved, it is
    /// returned instead: models sometimes repeat a call.
    pub(crate) fn add_draft(
        &self,
        new: &NewDraft<'_>,
        owner: &str,
        now: DateTime<Utc>,
    ) -> Result<Draft, StoreError> {
        let mut connection = self.connection();
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(latest) = latest(&transaction, new.case_id, now)? {
            let is_usable = matches!(latest.state, DraftState::Created | DraftState::Approved);
            if is_usable && latest.version == new.version && latest.content == *new.content {
                return Ok(latest);
            }
        }
        transaction.execute(
            "UPDATE drafts SET state = ?1, closed_at = ?2 WHERE case_id = ?3 AND state = ?4",
            params![DISCARDED, now.timestamp(), new.case_id, CREATED],
        )?;
        let id = new_id(DRAFT_PREFIX).map_err(StoreError::Random)?;
        let valid_until = now.checked_add_signed(LIFETIME).unwrap_or(now);
        transaction.execute(
            "INSERT INTO drafts
             (id, case_id, owner, service, version, content, state, created_at, valid_until)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                id,
                new.case_id,
                owner,
                new.service,
                new.version,
                serde_json::to_string(new.content)?,
                CREATED,
                now.timestamp(),
                valid_until.timestamp(),
            ],
        )?;
        transaction.commit()?;
        Ok(Draft {
            id,
            case_id: new.case_id.to_owned(),
            service: new.service.to_owned(),
            version: new.version.to_owned(),
            content: new.content.clone(),
            state: DraftState::Created,
            created_at: now,
            valid_until,
            application_id: None,
        })
    }

    /// The latest draft of a case. Who may see the case may see this, too.
    pub(crate) fn latest_draft(
        &self,
        case_id: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<Draft>, StoreError> {
        latest(&self.connection(), case_id, now)
    }

    /// One draft, if it belongs to the caller.
    pub(crate) fn draft(
        &self,
        id: &str,
        caller: Caller,
        now: DateTime<Utc>,
    ) -> Result<Option<Draft>, StoreError> {
        let connection = self.connection();
        let query = format!("{SELECT} WHERE drafts.id = ?1 AND owner = ?2");
        connection
            .query_row(&query, params![id, caller.owner()], |row| {
                Ok(read(row, now))
            })
            .optional()?
            .transpose()
    }

    /// The drafts of the caller that still wait, the latest first.
    pub(crate) fn open_drafts(
        &self,
        caller: Caller,
        now: DateTime<Utc>,
    ) -> Result<Vec<Draft>, StoreError> {
        let connection = self.connection();
        let mut statement = connection.prepare(&format!(
            "{SELECT} WHERE owner = ?1 AND state = ?2 AND valid_until > ?3
             ORDER BY drafts.created_at DESC, drafts.rowid DESC"
        ))?;
        let filter = params![caller.owner(), CREATED, now.timestamp()];
        let mut rows = statement.query(filter)?;
        let mut drafts = Vec::new();
        while let Some(row) = rows.next()? {
            drafts.push(read(row, now)?);
        }
        Ok(drafts)
    }

    /// Closes an open draft of the caller. Approving it creates the
    /// application; there is no other way to create one.
    ///
    /// Returns `false` if the draft is not open or not the caller's.
    pub(crate) fn close_draft(
        &self,
        id: &str,
        caller: Caller,
        decision: Decision,
        now: DateTime<Utc>,
    ) -> Result<bool, StoreError> {
        let state = match decision {
            Decision::Approve => APPROVED,
            Decision::Discard => DISCARDED,
        };
        let mut connection = self.connection();
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let closed = transaction.execute(
            "UPDATE drafts SET state = ?1, closed_at = ?2
             WHERE id = ?3 AND owner = ?4 AND state = ?5 AND valid_until > ?2",
            params![state, now.timestamp(), id, caller.owner(), CREATED],
        )?;
        if closed == 0 {
            return Ok(false);
        }
        if decision == Decision::Approve {
            let application = new_id(APPLICATION_PREFIX).map_err(StoreError::Random)?;
            transaction.execute(
                "INSERT INTO applications (id, draft_id, created_at) VALUES (?1, ?2, ?3)",
                params![application, id, now.timestamp()],
            )?;
        }
        transaction.commit()?;
        Ok(true)
    }
}

fn latest(
    connection: &Connection,
    case_id: &str,
    now: DateTime<Utc>,
) -> Result<Option<Draft>, StoreError> {
    let query = format!(
        "{SELECT} WHERE case_id = ?1 ORDER BY drafts.created_at DESC, drafts.rowid DESC LIMIT 1"
    );
    connection
        .query_row(&query, [case_id], |row| Ok(read(row, now)))
        .optional()?
        .transpose()
}

fn read(row: &Row<'_>, now: DateTime<Utc>) -> Result<Draft, StoreError> {
    let content: String = row.get(4)?;
    let state: String = row.get(5)?;
    let valid_until = time(row.get(7)?);
    let state = match state.as_str() {
        APPROVED => DraftState::Approved,
        CREATED if valid_until > now => DraftState::Created,
        CREATED => DraftState::Expired,
        _ => DraftState::Discarded,
    };
    Ok(Draft {
        id: row.get(0)?,
        case_id: row.get(1)?,
        service: row.get(2)?,
        version: row.get(3)?,
        content: serde_json::from_str(&content)?,
        state,
        created_at: time(row.get(6)?),
        valid_until,
        application_id: row.get(8)?,
    })
}

fn time(seconds: i64) -> DateTime<Utc> {
    DateTime::from_timestamp(seconds, 0).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(day: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(TimeDelta::days(day).num_seconds(), 0).unwrap()
    }

    fn content(answer_text: &str) -> DraftContent {
        DraftContent {
            case: Case::default(),
            entries: Vec::new(),
            answer_text: answer_text.to_owned(),
            assumptions: Vec::new(),
            fingerprint: String::new(),
        }
    }

    fn add(store: &CaseStore, content: &DraftContent, day: i64) -> Draft {
        let new = NewDraft {
            case_id: "c_1",
            service: "s",
            version: "s@1",
            content,
        };
        store.add_draft(&new, "citizen", at(day)).unwrap()
    }

    #[test]
    fn a_draft_is_approved_once_and_only_by_its_owner() {
        let store = CaseStore::in_memory().unwrap();
        let draft = add(&store, &content("one"), 1);
        let close = |caller, decision| {
            store
                .close_draft(&draft.id, caller, decision, at(2))
                .unwrap()
        };
        assert!(!close(Caller::Anonymous, Decision::Approve));
        assert!(!close(Caller::Caseworker, Decision::Approve));
        assert!(close(Caller::Citizen, Decision::Approve));
        assert!(!close(Caller::Citizen, Decision::Approve));
        assert!(!close(Caller::Citizen, Decision::Discard));
        let found = store
            .draft(&draft.id, Caller::Citizen, at(99))
            .unwrap()
            .unwrap();
        assert_eq!(found.state, DraftState::Approved);
        assert!(found.application_id.unwrap().starts_with("a_"));
        assert!(
            store
                .draft(&draft.id, Caller::Caseworker, at(2))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn a_new_draft_replaces_the_open_one_unless_nothing_changed() {
        let store = CaseStore::in_memory().unwrap();
        let first = add(&store, &content("one"), 1);
        assert_eq!(add(&store, &content("one"), 2).id, first.id);
        let second = add(&store, &content("two"), 2);
        assert_ne!(second.id, first.id);
        let open = store.open_drafts(Caller::Citizen, at(3)).unwrap();
        assert_eq!(open.len(), 1);
        let approve = |id: &str| {
            store
                .close_draft(id, Caller::Citizen, Decision::Approve, at(3))
                .unwrap()
        };
        assert!(!approve(&first.id));
        assert!(approve(&second.id));
        assert_eq!(add(&store, &content("two"), 4).state, DraftState::Approved);
    }

    #[test]
    fn drafts_expire_after_seven_days() {
        let store = CaseStore::in_memory().unwrap();
        let draft = add(&store, &content("one"), 1);
        assert_eq!(draft.valid_until, at(8));
        assert!(
            store
                .open_drafts(Caller::Citizen, at(8))
                .unwrap()
                .is_empty()
        );
        let approve = Decision::Approve;
        assert!(
            !store
                .close_draft(&draft.id, Caller::Citizen, approve, at(8))
                .unwrap()
        );
        let found = store.latest_draft("c_1", at(8)).unwrap().unwrap();
        assert_eq!(found.state, DraftState::Expired);
        assert_ne!(add(&store, &content("one"), 9).id, draft.id);
    }
}
