//! What can go wrong in an import.

use std::path::PathBuf;

/// Why an import failed. The previous file stays as it was.
#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    /// A file could not be read or written.
    #[error("{}: {source}", path.display())]
    File {
        /// The file.
        path: PathBuf,
        /// The cause.
        source: std::io::Error,
    },
    /// The description is no valid YAML or has unknown or missing keys.
    #[error("the description is malformed: {0}")]
    Malformed(#[from] yaml_serde::Error),
    /// The description contradicts itself.
    #[error("{place}: {problem}")]
    Description {
        /// Where in the description.
        place: String,
        /// What is wrong.
        problem: String,
    },
    /// `curl` could not be started or reported an error.
    #[error("request for {what} failed: {message}")]
    Request {
        /// The requested type.
        what: String,
        /// What `curl` says.
        message: String,
    },
    /// The answer is no JSON.
    #[error("{layer}: the answer is no JSON: {source}; it starts with {start:?}")]
    NoJson {
        /// The layer.
        layer: String,
        /// The cause.
        source: serde_json::Error,
        /// Services report errors as XML.
        start: String,
    },
    /// The data is not as described.
    #[error("{layer}: {problem}")]
    Data {
        /// The layer.
        layer: String,
        /// What is wrong.
        problem: String,
    },
    /// The target file could not be written.
    #[error("the GeoPackage could not be written: {0}")]
    Store(#[from] rusqlite::Error),
}
