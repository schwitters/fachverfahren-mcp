//! The log of all tool calls and approvals: who did what, without any values.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::Mutex;

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{Map, Value, json};

use crate::caller::Caller;
use crate::draft_store::Draft;

/// Only the server's user may read the log.
const LOG_MODE: u32 = 0o600;

/// Appends one JSON line for each tool call and each action on the approval page.
#[derive(Debug)]
pub struct AuditLog {
    file: Mutex<File>,
}

impl AuditLog {
    /// Opens or creates a log file; existing entries are kept.
    ///
    /// # Errors
    ///
    /// Returns an [`io::Error`] if the file cannot be opened.
    pub fn open(path: &Path) -> Result<Self, io::Error> {
        let file = OpenOptions::new()
            .append(true)
            .create(true)
            .mode(LOG_MODE)
            .open(path)?;
        Ok(Self {
            file: Mutex::new(file),
        })
    }

    pub(crate) fn record(
        &self,
        now: DateTime<Utc>,
        caller: Caller,
        tool: &str,
        arguments: &Map<String, Value>,
        answer: &Value,
    ) {
        let status = answer.get("error").or_else(|| answer.get("status"));
        let mut entry = json!({
            "time": now.to_rfc3339_opts(SecondsFormat::Secs, true),
            "role": caller.role(),
            "tool": tool,
            "case_id": answer.get("case_id"),
            "version": answer.get("version"),
            "status": status.unwrap_or(&json!("ok")),
            "fields": fields(arguments, answer),
        });
        if let (Some(id), Some(entry)) = (answer.get("draft_id"), entry.as_object_mut()) {
            entry.insert("draft_id".to_owned(), id.clone());
        }
        self.write(&entry);
    }

    /// Records what somebody did with a draft on the approval page.
    pub(crate) fn record_approval(
        &self,
        now: DateTime<Utc>,
        caller: Caller,
        action: &str,
        draft: &Draft,
        status: &str,
    ) {
        self.write(&json!({
            "time": now.to_rfc3339_opts(SecondsFormat::Secs, true),
            "role": caller.role(),
            "tool": action,
            "case_id": draft.case_id,
            "draft_id": draft.id,
            "version": draft.version,
            "status": status,
        }));
    }

    fn write(&self, entry: &Value) {
        let mut file = self.file.lock().expect("log poisoned");
        if let Err(error) = writeln!(file, "{entry}") {
            eprintln!("cannot write the log: {error}");
        }
    }
}

/// The names of the inputs that were set. Names that no ruleset knows are
/// left out, because models sometimes put values into them.
fn fields(arguments: &Map<String, Value>, answer: &Value) -> Vec<String> {
    if let Some(field) = answer
        .get("field")
        .filter(|_| answer.get("error").is_some())
    {
        return field.as_str().map(str::to_owned).into_iter().collect();
    }
    if answer.get("error").is_some() {
        return Vec::new();
    }
    let ignored = answer.get("ignored_fields").and_then(Value::as_array);
    let is_ignored = |name: &str| ignored.is_some_and(|all| all.iter().any(|one| one == name));
    let inputs = arguments.get("inputs").and_then(Value::as_object);
    let mut names: Vec<String> = inputs
        .into_iter()
        .flat_map(Map::keys)
        .filter(|name| !is_ignored(name.trim().trim_matches('"')))
        .cloned()
        .collect();
    if arguments.contains_key("answer") {
        names.push("answer".to_owned());
    }
    names
}
