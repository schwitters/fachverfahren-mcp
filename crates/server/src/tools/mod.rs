//! The tools: what the model reads about them, and what they do.

pub(crate) mod calculate;
pub(crate) mod calculate_date;
pub(crate) mod cases;
pub(crate) mod entities;
pub(crate) mod evaluate;
pub(crate) mod propose;

use rmcp::model::JsonObject;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::tool_error::{ErrorCode, ToolError};

/// Reads tool arguments; `expected` describes them for the model.
fn arguments<T: DeserializeOwned>(arguments: JsonObject, expected: &str) -> Result<T, ToolError> {
    let received = Value::Object(arguments);
    T::deserialize(&received).map_err(|error| {
        ToolError::new(
            ErrorCode::InvalidFormat,
            format!("Korrigiere die Argumente und rufe das Werkzeug erneut auf ({error})."),
        )
        .expected(expected)
        .received(received.clone())
    })
}
