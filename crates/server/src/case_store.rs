//! Keeps cases in SQLite.

use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use chrono::{DateTime, NaiveDate, TimeDelta, Utc};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use crate::caller::Caller;
use crate::case_inputs::CaseInputs;
use crate::choice::Choice;
use crate::draft_store;
use crate::review::Review;

/// How long an anonymous case is kept after its last change.
const LIFETIME: TimeDelta = TimeDelta::hours(24);

/// Anonymous cases kept at most; the ones unused for longest are dropped first.
const MAX_CASES: u32 = 10_000;

/// The start of every case identifier.
const CASE_PREFIX: &str = "c_";

/// Random bytes in an identifier (80 bits).
const ID_BYTES: usize = 10;

/// Linux' cryptographically secure random source.
const RANDOM_SOURCE: &str = "/dev/urandom";

/// Only the server's user may read the database.
const DATABASE_MODE: u32 = 0o600;

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS cases (
        id TEXT PRIMARY KEY,
        service TEXT NOT NULL,
        content TEXT NOT NULL,
        changed_at INTEGER NOT NULL
    ) STRICT;
    CREATE INDEX IF NOT EXISTS cases_changed_at ON cases (changed_at);
";

/// Columns that databases of earlier versions lack.
const ADDED_COLUMNS: [&str; 2] = ["owner", "shown"];
const HAS_COLUMN: &str = "SELECT count(*) FROM pragma_table_info('cases') WHERE name = ?1";

/// Why the store failed.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// The database file could not be created.
    #[error("cannot open database {path}: {source}")]
    Open {
        /// The file.
        path: PathBuf,
        /// The cause.
        source: io::Error,
    },
    /// SQLite reported an error.
    #[error("database error: {0}")]
    Database(#[from] rusqlite::Error),
    /// The stored content is damaged.
    #[error("damaged case: {0}")]
    Content(#[from] serde_json::Error),
    /// No random identifier could be created.
    #[error("cannot read {RANDOM_SOURCE}: {0}")]
    Random(io::Error),
}

/// What is stored of a case.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Case {
    pub(crate) inputs: CaseInputs,
    /// The day the person asked about, if they named one.
    pub(crate) as_of: Option<NaiveDate>,
    /// Cases stored by earlier versions do not have it.
    #[serde(default)]
    pub(crate) review: Review,
    /// Set if the server had to ask which service is meant.
    #[serde(default)]
    pub(crate) choice: Option<Choice>,
}

/// A case as it is listed.
#[derive(Debug)]
pub(crate) struct StoredCase {
    pub(crate) id: String,
    pub(crate) service: String,
    /// The role that created or took over the case.
    pub(crate) owner: Option<String>,
    pub(crate) changed_at: DateTime<Utc>,
    pub(crate) case: Case,
    /// The result the citizen was told last.
    pub(crate) shown: Option<String>,
}

/// Cases by identifier.
#[derive(Debug)]
pub struct CaseStore {
    connection: Mutex<Connection>,
}

impl CaseStore {
    /// Opens or creates a database file.
    ///
    /// # Errors
    ///
    /// Returns a [`StoreError`] if the file cannot be opened or is no database.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        OpenOptions::new()
            .append(true)
            .create(true)
            .mode(DATABASE_MODE)
            .open(path)
            .map_err(|source| StoreError::Open {
                path: path.to_owned(),
                source,
            })?;
        Self::prepare(Connection::open(path)?)
    }

    /// Creates a store that is lost when the server stops.
    ///
    /// # Errors
    ///
    /// Returns a [`StoreError`] if SQLite fails.
    pub fn in_memory() -> Result<Self, StoreError> {
        Self::prepare(Connection::open_in_memory()?)
    }

    fn prepare(connection: Connection) -> Result<Self, StoreError> {
        connection.execute_batch(SCHEMA)?;
        connection.execute_batch(draft_store::SCHEMA)?;
        for column in ADDED_COLUMNS {
            let found: u32 = connection.query_row(HAS_COLUMN, [column], |row| row.get(0))?;
            if found == 0 {
                connection.execute(&format!("ALTER TABLE cases ADD COLUMN {column} TEXT"), [])?;
            }
        }
        Ok(Self {
            connection: Mutex::new(connection),
        })
    }

    pub(crate) fn connection(&self) -> MutexGuard<'_, Connection> {
        self.connection.lock().expect("connection poisoned")
    }

    /// Remembers which result the citizen was told.
    pub(crate) fn remember_shown(&self, id: &str, result: &str) -> Result<(), StoreError> {
        let update = "UPDATE cases SET shown = ?2 WHERE id = ?1";
        self.connection().execute(update, [id, result])?;
        Ok(())
    }

    /// The service of a case and how it was chosen, if the caller may open it.
    pub(crate) fn choice(
        &self,
        id: &str,
        caller: Caller,
    ) -> Result<Option<(String, Choice)>, StoreError> {
        let query = "SELECT service, content, owner FROM cases WHERE id = ?1";
        let connection = self.connection();
        let found: Option<(String, String, Option<String>)> = connection
            .query_row(query, [id], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .optional()?;
        let found = found.filter(|(.., owner)| caller.may_open(owner.as_deref()));
        let Some((service, content, _)) = found else {
            return Ok(None);
        };
        let case: Case = serde_json::from_str(&content)?;
        Ok(case.choice.map(|choice| (service, choice)))
    }

    /// Moves a case without inputs to the service the person meant.
    pub(crate) fn settle(&self, id: &str, service: &str) -> Result<(), StoreError> {
        let case = Case {
            choice: Some(Choice::Settled),
            ..Case::default()
        };
        let content = serde_json::to_string(&case)?;
        let update = "UPDATE cases SET service = ?2, content = ?3 WHERE id = ?1";
        self.connection()
            .execute(update, params![id, service, content])?;
        Ok(())
    }

    /// Creates a case or changes an existing one, and returns its identifier
    /// with whatever `change` returns.
    ///
    /// Returns `None` if there is no such case, it has expired, or it belongs
    /// to another service or to somebody else. A citizen with a code takes over
    /// an anonymous case. Concurrent changes of a case never overwrite each
    /// other, because reading and writing are one transaction.
    pub(crate) fn update<T>(
        &self,
        id: Option<&str>,
        service: &str,
        caller: Caller,
        now: DateTime<Utc>,
        change: impl FnOnce(&mut Case) -> T,
    ) -> Result<Option<(String, Case, T)>, StoreError> {
        let mut connection = self.connection();
        // Dropping the transaction without commit rolls it back.
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute(
            "DELETE FROM cases WHERE owner IS NULL AND changed_at < ?1",
            [oldest(now)],
        )?;
        let (id, owner, mut case) = match id {
            Some(id) => {
                let query = "SELECT content, owner FROM cases WHERE id = ?1 AND service = ?2";
                let found: Option<(String, Option<String>)> = transaction
                    .query_row(query, [id, service], |row| Ok((row.get(0)?, row.get(1)?)))
                    .optional()?;
                let found = found.filter(|(_, owner)| caller.may_open(owner.as_deref()));
                let Some((content, owner)) = found else {
                    // Keeps the deletion of expired cases.
                    transaction.commit()?;
                    return Ok(None);
                };
                let owner = owner.or_else(|| {
                    let takes_over = caller == Caller::Citizen;
                    takes_over.then(|| caller.role().to_owned())
                });
                (id.to_owned(), owner, serde_json::from_str(&content)?)
            }
            None => (
                new_id(CASE_PREFIX).map_err(StoreError::Random)?,
                caller.owner().map(str::to_owned),
                Case::default(),
            ),
        };
        let outcome = change(&mut case);
        transaction.execute(
            "INSERT INTO cases (id, service, content, changed_at, owner) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (id) DO UPDATE SET content = ?3, changed_at = ?4, owner = ?5",
            params![id, service, serde_json::to_string(&case)?, now.timestamp(), owner],
        )?;
        transaction.execute(
            "DELETE FROM cases WHERE id IN
             (SELECT id FROM cases WHERE owner IS NULL
              ORDER BY changed_at DESC, rowid DESC LIMIT -1 OFFSET ?1)",
            [MAX_CASES],
        )?;
        transaction.commit()?;
        Ok(Some((id, case, outcome)))
    }

    /// The cases the caller may list, the last changed first.
    pub(crate) fn list(
        &self,
        caller: Caller,
        now: DateTime<Utc>,
        limit: u32,
    ) -> Result<Vec<StoredCase>, StoreError> {
        self.select(None, caller, now, limit)
    }

    /// One case, if the caller may list it.
    pub(crate) fn get(
        &self,
        id: &str,
        caller: Caller,
        now: DateTime<Utc>,
    ) -> Result<Option<StoredCase>, StoreError> {
        Ok(self.select(Some(id), caller, now, 1)?.pop())
    }

    fn select(
        &self,
        id: Option<&str>,
        caller: Caller,
        now: DateTime<Utc>,
        limit: u32,
    ) -> Result<Vec<StoredCase>, StoreError> {
        let connection = self.connection();
        let mut statement = connection.prepare(
            "SELECT id, service, owner, changed_at, content, shown FROM cases
             WHERE (?1 IS NULL OR id = ?1) AND (?2 OR owner = ?3)
               AND (owner IS NOT NULL OR changed_at >= ?4)
             ORDER BY changed_at DESC, rowid DESC LIMIT ?5",
        )?;
        let sees_all = caller == Caller::Caseworker;
        let mut rows =
            statement.query(params![id, sees_all, caller.owner(), oldest(now), limit])?;
        let mut cases = Vec::new();
        while let Some(row) = rows.next()? {
            let content: String = row.get(4)?;
            let case: Case = serde_json::from_str(&content)?;
            // Without a service there is nothing to show yet.
            if matches!(case.choice, Some(Choice::Pending { .. })) {
                continue;
            }
            cases.push(StoredCase {
                id: row.get(0)?,
                service: row.get(1)?,
                owner: row.get(2)?,
                changed_at: DateTime::from_timestamp(row.get(3)?, 0).unwrap_or_default(),
                case,
                shown: row.get(5)?,
            });
        }
        Ok(cases)
    }
}

/// Anonymous cases last changed before this time have expired.
fn oldest(now: DateTime<Utc>) -> i64 {
    now.checked_sub_signed(LIFETIME).unwrap_or(now).timestamp()
}

/// An identifier nobody can guess.
pub(crate) fn new_id(prefix: &str) -> Result<String, io::Error> {
    let mut bytes = [0_u8; ID_BYTES];
    File::open(RANDOM_SOURCE)?.read_exact(&mut bytes)?;
    let digits: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    Ok(format!("{prefix}{digits}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(hours: i64) -> DateTime<Utc> {
        DateTime::UNIX_EPOCH
            .checked_add_signed(TimeDelta::hours(hours))
            .unwrap()
    }

    #[test]
    fn cases_expire_after_a_day_without_change() {
        let store = CaseStore::in_memory().unwrap();
        let (id, _, ()) = store
            .update(None, "s", Caller::Anonymous, at(100), |_| ())
            .unwrap()
            .unwrap();
        let find = |hours| {
            store
                .update(Some(&id), "s", Caller::Anonymous, at(hours), |_| ())
                .unwrap()
        };
        assert!(find(120).is_some());
        assert!(find(144).is_some());
        assert!(find(169).is_none());
        assert!(find(144).is_none(), "expired cases are deleted");
    }

    #[test]
    fn a_case_belongs_to_one_service() {
        let store = CaseStore::in_memory().unwrap();
        let (id, _, ()) = store
            .update(None, "one", Caller::Anonymous, at(1), |_| ())
            .unwrap()
            .unwrap();
        assert!(
            store
                .update(Some(&id), "two", Caller::Anonymous, at(1), |_| ())
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn cases_survive_a_restart_and_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let path = std::env::temp_dir().join(format!("{}.db", new_id(CASE_PREFIX).unwrap()));
        let day = NaiveDate::from_ymd_opt(2026, 1, 1);
        let store = CaseStore::open(&path).unwrap();
        let set_day = |case: &mut Case| case.as_of = day;
        let (id, _, ()) = store
            .update(None, "s", Caller::Anonymous, at(1), set_day)
            .unwrap()
            .unwrap();
        drop(store);
        let store = CaseStore::open(&path).unwrap();
        let (_, case, ()) = store
            .update(Some(&id), "s", Caller::Anonymous, at(2), |_| ())
            .unwrap()
            .unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(case.as_of, day);
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn owned_cases_are_private_and_do_not_expire() {
        let store = CaseStore::in_memory().unwrap();
        let create = |caller| {
            store
                .update(None, "s", caller, at(1), |_| ())
                .unwrap()
                .unwrap()
                .0
        };
        let (anonymous, citizen, staff) = (
            create(Caller::Anonymous),
            create(Caller::Citizen),
            create(Caller::Caseworker),
        );
        let opens = |id: &str, caller| {
            store
                .update(Some(id), "s", caller, at(2), |_| ())
                .unwrap()
                .is_some()
        };
        assert!(!opens(&citizen, Caller::Anonymous));
        assert!(!opens(&staff, Caller::Citizen));
        assert!(opens(&citizen, Caller::Caseworker));
        let listed = |caller, hour| store.list(caller, at(hour), 9).unwrap().len();
        assert_eq!(listed(Caller::Anonymous, 2), 0);
        assert_eq!(listed(Caller::Citizen, 2), 1);
        assert_eq!(listed(Caller::Caseworker, 2), 3);
        assert_eq!(
            listed(Caller::Caseworker, 99),
            2,
            "the anonymous one expired"
        );
        assert!(store.get(&staff, Caller::Citizen, at(2)).unwrap().is_none());
        assert!(opens(&anonymous, Caller::Citizen));
        assert!(!opens(&anonymous, Caller::Anonymous), "it was taken over");
        assert_eq!(listed(Caller::Citizen, 99), 2);
    }

    #[test]
    fn databases_without_owners_are_extended() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        let old = "INSERT INTO cases VALUES ('c_1', 's', '{\"inputs\":{\"fields\":{},\"lists\":{}},\"as_of\":null}', 3600)";
        connection.execute(old, []).unwrap();
        let store = CaseStore::prepare(connection).unwrap();
        assert!(
            store
                .get("c_1", Caller::Caseworker, at(1))
                .unwrap()
                .is_some()
        );
    }
}
