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
}

/// Builds the HTTP application.
pub fn app(assistant: Assistant) -> Router {
    Router::new()
        .route("/", get(page))
        .route("/step", post(step))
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
    match assistant.step(&conversation.messages).await {
        Ok(step) => Json(step).into_response(),
        Err(error) => {
            let body = json!({"error": error.to_string()});
            (StatusCode::BAD_GATEWAY, Json(body)).into_response()
        }
    }
}
