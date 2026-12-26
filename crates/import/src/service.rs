//! Fetches objects from a Web Feature Service.

use std::process::Command;

use crate::error::ImportError;

/// Seconds for one request; services prepare large answers slowly.
const TIMEOUT: &str = "120";
const RETRIES: &str = "3";
/// In bytes; a page has a few megabytes.
const MAX_ANSWER: &str = "268435456";

/// One page of the objects of a type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    /// The type name of the service.
    pub type_name: String,
    /// The condition in CQL.
    pub filter: Option<String>,
    /// Without an order, pages may overlap.
    pub sort_by: String,
    /// The number of objects to skip.
    pub start: usize,
    /// The most objects to return.
    pub count: usize,
    /// EPSG code of the coordinates.
    pub crs: i32,
}

/// Answers queries; tests need no network.
pub trait Service {
    /// The answer as `GeoJSON`.
    ///
    /// # Errors
    ///
    /// Returns an error if there is no answer.
    fn fetch(&self, query: &Query) -> Result<Vec<u8>, ImportError>;
}

/// A service on the internet, asked with `curl`.
#[derive(Debug, Clone)]
pub struct Wfs {
    /// The address without parameters.
    pub url: String,
}

impl Service for Wfs {
    fn fetch(&self, query: &Query) -> Result<Vec<u8>, ImportError> {
        let failed = |message: String| ImportError::Request {
            what: query.type_name.clone(),
            message,
        };
        let output = Command::new("curl")
            .args(["--silent", "--show-error", "--fail", "--location", "--get"])
            .args(["--proto", "=https", "--proto-redir", "=https"])
            .args(["--max-time", TIMEOUT, "--retry", RETRIES])
            .args(["--max-filesize", MAX_ANSWER])
            .args(parameters(query).iter().flat_map(|(name, value)| {
                ["--data-urlencode".to_owned(), format!("{name}={value}")]
            }))
            .arg("--url")
            .arg(&self.url)
            .output()
            .map_err(|error| failed(format!("curl could not be started: {error}")))?;
        if output.status.success() {
            Ok(output.stdout)
        } else {
            let message = String::from_utf8_lossy(&output.stderr);
            Err(failed(message.trim().to_owned()))
        }
    }
}

fn parameters(query: &Query) -> Vec<(&'static str, String)> {
    let mut parameters = vec![
        ("SERVICE", "WFS".to_owned()),
        ("VERSION", "2.0.0".to_owned()),
        ("REQUEST", "GetFeature".to_owned()),
        ("OUTPUTFORMAT", "application/json".to_owned()),
        ("TYPENAMES", query.type_name.clone()),
        ("SRSNAME", format!("EPSG:{}", query.crs)),
        ("SORTBY", query.sort_by.clone()),
        ("STARTINDEX", query.start.to_string()),
        ("COUNT", query.count.to_string()),
    ];
    if let Some(filter) = &query.filter {
        parameters.push(("CQL_FILTER", filter.clone()));
    }
    parameters
}
