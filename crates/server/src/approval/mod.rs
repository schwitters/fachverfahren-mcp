//! The page on which the citizen reads, approves, or discards drafts.
//!
//! It is separate from the MCP endpoint on purpose: whoever holds an MCP code,
//! such as the chat program, still cannot approve anything.

mod html;
mod sign_in;

use std::sync::Arc;

use axum::Router;
use axum::extract::{DefaultBodyLimit, Path, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};

use crate::Services;
use crate::caller::Caller;
use crate::draft_store::{Decision, Draft};
use crate::drafting::Closing;
use crate::tool_error::ToolError;
use sign_in::Sessions;

pub use sign_in::APPROVAL_CODE;

/// The forms carry a code and an identifier at most.
const MAX_FORM_BYTES: usize = 1024;

const CONTENT_POLICY: &str = "default-src 'none'; style-src 'self'; form-action 'self'; \
base-uri 'none'; frame-ancestors 'none'";

#[derive(Clone)]
struct Page {
    services: Services,
    sessions: Arc<Sessions>,
}

/// Builds the approval page, which is served on an address of its own.
pub fn approval_app(services: Services) -> Router {
    let page = Page {
        services,
        sessions: Arc::default(),
    };
    Router::new()
        .route("/", get(overview))
        .route("/drafts/{id}", get(show))
        .route("/drafts/{id}/approve", post(approve))
        .route("/drafts/{id}/discard", post(discard))
        .route("/login", post(sign_in))
        .route("/logout", post(sign_out))
        .route("/style.css", get(style))
        .layer(DefaultBodyLimit::max(MAX_FORM_BYTES))
        .layer(middleware::from_fn(guard))
        .with_state(page)
}

/// Refuses forms sent by other sites, and sets the security headers.
async fn guard(request: Request, next: Next) -> Response {
    let mut response = if request.method().is_safe() || is_same_origin(request.headers()) {
        next.run(request).await
    } else {
        let text = "Diese Anfrage kam nicht von der Freigabeseite.";
        (StatusCode::FORBIDDEN, Html(html::notice(text, None))).into_response()
    };
    for (name, value) in [
        (header::CONTENT_SECURITY_POLICY, CONTENT_POLICY),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        // "no-referrer" would make browsers hide the origin of the forms.
        (header::REFERRER_POLICY, "same-origin"),
        (header::CACHE_CONTROL, "no-store"),
    ] {
        let headers = response.headers_mut();
        headers.insert(name, HeaderValue::from_static(value));
    }
    response
}

/// Cookies do not distinguish ports, so `SameSite` alone is not enough.
fn is_same_origin(headers: &HeaderMap) -> bool {
    let text = |name| headers.get(name).and_then(|value| value.to_str().ok());
    let origin = text(header::ORIGIN).and_then(|origin| origin.split_once("://"));
    let host = text(header::HOST);
    host.is_some() && origin.map(|(_, host)| host) == host
}

impl Page {
    fn caller(&self, headers: &HeaderMap) -> Option<Caller> {
        self.sessions.caller(headers, (self.services.now)())
    }

    fn find(&self, id: &str, caller: Caller) -> Result<Draft, Response> {
        let evaluator = &self.services.evaluator;
        let found = evaluator.draft(id, caller, (self.services.now)());
        found.map_err(|error| failure(&error))?.ok_or_else(|| {
            let text = "Diesen Entwurf gibt es nicht, oder er gehört jemand anderem.";
            let page = Html(html::notice(text, Some(caller)));
            (StatusCode::NOT_FOUND, page).into_response()
        })
    }

    fn close(&self, headers: &HeaderMap, id: &str, decision: Decision) -> Response {
        let Some(caller) = self.caller(headers) else {
            return sign_in_first(Some(id));
        };
        let draft = match self.find(id, caller) {
            Ok(draft) => draft,
            Err(response) => return response,
        };
        let services = &self.services;
        let (now, today) = ((services.now)(), (services.today)());
        let evaluator = &services.evaluator;
        let closing = match evaluator.close_draft(&draft, caller, decision, now, today) {
            Ok(closing) => closing,
            Err(error) => return failure(&error),
        };
        let (action, done) = match decision {
            Decision::Approve => ("approve", "approved"),
            Decision::Discard => ("discard", "discarded"),
        };
        let status = match closing {
            Closing::Done => done,
            Closing::Outdated => "outdated",
            Closing::NotOpen => "not_open",
        };
        let audit = &services.audit;
        audit.record_approval(now, caller, action, &draft, status);
        // The draft's own page tells what became of it.
        Redirect::to(&format!("/drafts/{}", draft.id)).into_response()
    }
}

async fn overview(State(page): State<Page>, headers: HeaderMap) -> Response {
    let Some(caller) = page.caller(&headers) else {
        return sign_in_first(None);
    };
    let services = &page.services;
    let drafts = services.evaluator.open_drafts(caller, (services.now)());
    match drafts {
        Ok(drafts) => Html(html::list(&drafts, caller)).into_response(),
        Err(error) => failure(&error),
    }
}

async fn show(State(page): State<Page>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    let Some(caller) = page.caller(&headers) else {
        return sign_in_first(Some(&id));
    };
    let draft = match page.find(&id, caller) {
        Ok(draft) => draft,
        Err(response) => return response,
    };
    let services = &page.services;
    let is_current = services.evaluator.is_current(&draft, (services.today)());
    Html(html::draft(&draft, is_current, caller)).into_response()
}

async fn approve(State(page): State<Page>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    page.close(&headers, &id, Decision::Approve)
}

async fn discard(State(page): State<Page>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    page.close(&headers, &id, Decision::Discard)
}

async fn sign_in(State(page): State<Page>, form: String) -> Response {
    // Codes and identifiers need no percent-encoding.
    let field = |name: &str| {
        let mut pairs = form.split('&').filter_map(|pair| pair.split_once('='));
        pairs.find(|(key, _)| *key == name).map(|(_, value)| value)
    };
    let draft = field("draft").filter(|id| is_identifier(id));
    let started = match sign_in::verify(field("code").unwrap_or_default()) {
        Some(caller) => page.sessions.start(caller, (page.services.now)()),
        None => {
            let body = Html(html::sign_in(draft, true));
            return (StatusCode::UNAUTHORIZED, body).into_response();
        }
    };
    let target = draft.map_or("/".to_owned(), |id| format!("/drafts/{id}"));
    match started {
        Ok(cookie) => ([(header::SET_COOKIE, cookie)], Redirect::to(&target)).into_response(),
        Err(error) => {
            eprintln!("cannot start a session: {error}");
            broken()
        }
    }
}

async fn sign_out(State(page): State<Page>, headers: HeaderMap) -> Response {
    page.sessions.end(&headers);
    Redirect::to("/").into_response()
}

async fn style() -> impl IntoResponse {
    let kind = "text/css; charset=utf-8";
    ([(header::CONTENT_TYPE, kind)], include_str!("style.css"))
}

/// Shows nothing about the draft, not even whether it exists.
fn sign_in_first(draft: Option<&str>) -> Response {
    let draft = draft.filter(|id| is_identifier(id));
    Html(html::sign_in(draft, false)).into_response()
}

fn is_identifier(text: &str) -> bool {
    let is_allowed = |c: char| c.is_ascii_alphanumeric() || c == '_';
    !text.is_empty() && text.chars().all(is_allowed)
}

/// The cause was logged where it occurred.
fn failure(_: &ToolError) -> Response {
    broken()
}

fn broken() -> Response {
    let text = "Die Seite ist gestört. Bitte versuchen Sie es später noch einmal.";
    let page = Html(html::notice(text, None));
    (StatusCode::INTERNAL_SERVER_ERROR, page).into_response()
}
