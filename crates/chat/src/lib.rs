//! Chat page for trying out the MCP server with a language model.
//!
//! A development tool: the page shows the conversation next to every tool
//! call. The browser keeps the conversation; this server keeps nothing.

mod assistant;
mod http_client;

use std::sync::Arc;

use axum::extract::{DefaultBodyLimit, State};
use axum::http::{StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

pub use assistant::{Assistant, Step, StepError, ToolCall};
pub use http_client::HttpError;

const PAGE: &str = include_str!("page.html");
const MAX_CONVERSATION_BYTES: usize = 2 * 1024 * 1024;

/// The page loads nothing from elsewhere and sends nothing elsewhere.
const CONTENT_SECURITY_POLICY: &str = "default-src 'none'; style-src 'unsafe-inline'; \
script-src 'unsafe-inline'; connect-src 'self'";

#[derive(Deserialize)]
struct Conversation {
    messages: Vec<Value>,
    /// The person's code. It goes to the MCP server, never to the model.
    code: Option<String>,
}

#[derive(Deserialize)]
struct Login {
    code: String,
}

/// Builds the HTTP application.
pub fn app(assistant: Assistant) -> Router {
    Router::new()
        .route("/", get(page))
        .route("/step", post(step))
        .route("/login", post(login))
        .layer(DefaultBodyLimit::max(MAX_CONVERSATION_BYTES))
        .with_state(Arc::new(assistant))
}

async fn page() -> impl IntoResponse {
    let headers = [(header::CONTENT_SECURITY_POLICY, CONTENT_SECURITY_POLICY)];
    (headers, Html(PAGE))
}

async fn step(
    State(assistant): State<Arc<Assistant>>,
    Json(conversation): Json<Conversation>,
) -> Response {
    let code = conversation.code.as_deref();
    match assistant.step(&conversation.messages, code).await {
        Ok(step) => Json(step).into_response(),
        Err(error) => failure(&error),
    }
}

/// Tells who the code belongs to.
async fn login(State(assistant): State<Arc<Assistant>>, Json(login): Json<Login>) -> Response {
    match assistant.caller(&login.code).await {
        Ok(caller) => Json(caller).into_response(),
        Err(error) => failure(&error),
    }
}

fn failure(error: &StepError) -> Response {
    let status = match error {
        StepError::WrongCode => StatusCode::UNAUTHORIZED,
        StepError::Http(_) | StepError::Mcp { .. } | StepError::NoMessage => {
            StatusCode::BAD_GATEWAY
        }
    };
    let body = json!({"error": error.to_string()});
    (status, Json(body)).into_response()
}
