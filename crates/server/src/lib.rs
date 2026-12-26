//! MCP server that relays between a language model and rule evaluation.
//!
//! The model never calculates, classifies, or interprets; every tool returns
//! wording and numbers it can pass on unchanged.

mod answer;
mod approval;
mod assumptions;
mod audit;
mod caller;
mod case_inputs;
mod case_store;
mod choice;
mod clock;
mod consensus;
mod coverage;
mod draft_store;
mod drafting;
mod evaluator;
mod field_value;
mod german;
mod lookup;
mod mcp;
mod merge;

mod period;
mod platform;
mod records;
mod register;
mod register_file;
mod review;
mod services;
mod tool_error;
mod tools;
mod understand;
mod wording;

use std::sync::Arc;

use axum::Router;
use chrono::{DateTime, NaiveDate, Utc};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};

pub use approval::{APPROVAL_CODE, approval_app};
pub use audit::AuditLog;
pub use caller::{CASEWORKER_CODE, CITIZEN_CODE, Caller};
pub use case_store::{CaseStore, StoreError};
pub use evaluator::{Evaluator, Request};
pub use register_file::{RegisterError, Registers};
pub use services::ServiceCatalog;

/// Path under which the MCP endpoint is served.
pub const MCP_PATH: &str = "/mcp";

/// Largest accepted request body.
const MAX_REQUEST_BYTES: usize = 64 * 1024;

/// What the tools need from their surroundings.
#[derive(Clone)]
pub struct Services {
    /// Returns the current date; injected so that tests are deterministic.
    pub today: fn() -> NaiveDate,
    /// Returns the current time, for the expiry of cases.
    pub now: fn() -> DateTime<Utc>,
    /// Evaluates cases with the loaded rulesets.
    pub evaluator: Arc<Evaluator>,
    /// Records every tool call and every action on the approval page.
    pub audit: Arc<AuditLog>,
    /// The address of the approval page as the citizen's browser reaches it,
    /// without a slash at the end.
    pub approval_url: Arc<str>,
}

/// Builds the HTTP application.
///
/// Only loopback host names are accepted, which prevents DNS rebinding.
pub fn app(services: Services) -> Router {
    let mut config = StreamableHttpServerConfig::default().enforce_origin_validation();
    config.legacy_session_mode = false;
    config.json_response = true;
    config.max_request_body_bytes = MAX_REQUEST_BYTES;
    let service = StreamableHttpService::new(
        move || Ok(mcp::McpServer::new(services.clone())),
        Arc::new(LocalSessionManager::default()),
        config,
    );
    Router::new()
        .nest_service(MCP_PATH, service)
        .layer(axum::middleware::from_fn(caller::identify))
}
