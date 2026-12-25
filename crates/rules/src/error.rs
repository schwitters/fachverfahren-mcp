//! Why a ruleset was not loaded.

use std::fmt;
use std::io;
use std::path::PathBuf;

/// One defect of a ruleset, with the place where it was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// Path of keys in the file, e.g. `rules.steuerbar.when`.
    pub location: String,
    /// What is wrong.
    pub message: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.location, self.message)
    }
}

/// Why a ruleset was not loaded.
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    /// The file could not be read.
    #[error("cannot read {path}")]
    Read {
        /// The file.
        path: PathBuf,
        /// The cause.
        source: io::Error,
    },
    /// The file is no valid YAML or has unknown, missing, or repeated keys.
    #[error("malformed ruleset: {0}")]
    Malformed(#[from] yaml_serde::Error),
    /// The content is inconsistent.
    #[error("invalid ruleset:{}", list(.0))]
    Invalid(Vec<Problem>),
    /// Another version already applies in the same period.
    #[error("{version} applies in the same period as {other}")]
    Overlapping {
        /// The refused version.
        version: String,
        /// The version that was loaded first.
        other: String,
    },
    /// The ruleset is consistent, but does not produce the expected results.
    #[error("failed test cases:{}", list(.0))]
    FailedTests(Vec<Problem>),
}

fn list(problems: &[Problem]) -> String {
    problems
        .iter()
        .map(|problem| format!("\n  {problem}"))
        .collect()
}

/// Collects defects, so that authors see all of them at once.
#[derive(Debug, Default)]
pub(crate) struct Problems(Vec<Problem>);

impl Problems {
    pub(crate) fn add(&mut self, location: impl Into<String>, message: impl fmt::Display) {
        self.0.push(Problem {
            location: location.into(),
            message: message.to_string(),
        });
    }

    /// Records an error and turns it into `None`.
    pub(crate) fn check<T, E: fmt::Display>(
        &mut self,
        location: &str,
        result: Result<T, E>,
    ) -> Option<T> {
        match result {
            Ok(value) => Some(value),
            Err(error) => {
                self.add(location, error);
                None
            }
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn into_vec(self) -> Vec<Problem> {
        self.0
    }
}
