//! Keeps cases in SQLite.

use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use chrono::{DateTime, NaiveDate, TimeDelta, Utc};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use crate::case_inputs::CaseInputs;

/// How long an anonymous case is kept after its last change.
const LIFETIME: TimeDelta = TimeDelta::hours(24);

/// Cases kept at most; the ones unused for longest are dropped first.
const MAX_CASES: u32 = 10_000;

/// Random bytes in a case identifier (80 bits).
const CASE_ID_BYTES: usize = 10;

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
        Ok(Self {
            connection: Mutex::new(connection),
        })
    }

    /// Creates a case or changes an existing one, and returns its identifier
    /// with whatever `change` returns.
    ///
    /// Returns `None` if there is no such case, it has expired, or it belongs
    /// to another service. Concurrent changes of a case never overwrite each
    /// other, because reading and writing are one transaction.
    pub(crate) fn update<T>(
        &self,
        id: Option<&str>,
        service: &str,
        now: DateTime<Utc>,
        change: impl FnOnce(&mut Case) -> T,
    ) -> Result<Option<(String, Case, T)>, StoreError> {
        let mut connection = self.connection.lock().expect("connection poisoned");
        // Dropping the transaction without commit rolls it back.
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let oldest = now.checked_sub_signed(LIFETIME).unwrap_or(now).timestamp();
        transaction.execute("DELETE FROM cases WHERE changed_at < ?1", [oldest])?;
        let (id, mut case) = match id {
            Some(id) => {
                let query = "SELECT content FROM cases WHERE id = ?1 AND service = ?2";
                let content: Option<String> = transaction
                    .query_row(query, [id, service], |row| row.get(0))
                    .optional()?;
                let Some(content) = content else {
                    // Keeps the deletion of expired cases.
                    transaction.commit()?;
                    return Ok(None);
                };
                (id.to_owned(), serde_json::from_str(&content)?)
            }
            None => (new_case_id().map_err(StoreError::Random)?, Case::default()),
        };
        let outcome = change(&mut case);
        transaction.execute(
            "INSERT INTO cases (id, service, content, changed_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (id) DO UPDATE SET content = ?3, changed_at = ?4",
            params![id, service, serde_json::to_string(&case)?, now.timestamp()],
        )?;
        transaction.execute(
            "DELETE FROM cases WHERE id IN
             (SELECT id FROM cases ORDER BY changed_at DESC, rowid DESC LIMIT -1 OFFSET ?1)",
            [MAX_CASES],
        )?;
        transaction.commit()?;
        Ok(Some((id, case, outcome)))
    }
}

fn new_case_id() -> Result<String, io::Error> {
    let mut bytes = [0_u8; CASE_ID_BYTES];
    File::open(RANDOM_SOURCE)?.read_exact(&mut bytes)?;
    let digits: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    Ok(format!("c_{digits}"))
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
        let (id, _, ()) = store.update(None, "s", at(100), |_| ()).unwrap().unwrap();
        let find = |hours| store.update(Some(&id), "s", at(hours), |_| ()).unwrap();
        assert!(find(120).is_some());
        assert!(find(144).is_some());
        assert!(find(169).is_none());
        assert!(find(144).is_none(), "expired cases are deleted");
    }

    #[test]
    fn a_case_belongs_to_one_service() {
        let store = CaseStore::in_memory().unwrap();
        let (id, _, ()) = store.update(None, "one", at(1), |_| ()).unwrap().unwrap();
        assert!(
            store
                .update(Some(&id), "two", at(1), |_| ())
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn cases_survive_a_restart_and_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let path = std::env::temp_dir().join(format!("{}.db", new_case_id().unwrap()));
        let day = NaiveDate::from_ymd_opt(2026, 1, 1);
        let store = CaseStore::open(&path).unwrap();
        let set_day = |case: &mut Case| case.as_of = day;
        let (id, _, ()) = store.update(None, "s", at(1), set_day).unwrap().unwrap();
        drop(store);
        let store = CaseStore::open(&path).unwrap();
        let (_, case, ()) = store
            .update(Some(&id), "s", at(2), |_| ())
            .unwrap()
            .unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(case.as_of, day);
        assert_eq!(mode & 0o777, 0o600);
    }
}
