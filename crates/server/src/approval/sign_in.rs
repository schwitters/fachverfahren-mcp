//! Signing in to the approval page.
//!
//! This is a proof of concept with one fixed code, which is no secret. A real
//! installation replaces [`verify`], for example by an electronic identity
//! card or a wallet; the sessions can stay.

use std::collections::HashMap;
use std::io;
use std::sync::Mutex;

use axum::http::{HeaderMap, header};
use chrono::{DateTime, TimeDelta, Utc};

use crate::caller::Caller;
use crate::case_store::new_id;

/// The code of the demo citizen on the approval page. It differs from the MCP
/// code, which the chat program knows.
pub const APPROVAL_CODE: &str = "freigabe-demo";

const COOKIE: &str = "approval_session";
const LIFETIME: TimeDelta = TimeDelta::minutes(30);

/// Tells who signs in with a code.
pub(super) fn verify(code: &str) -> Option<Caller> {
    (code == APPROVAL_CODE).then_some(Caller::Citizen)
}

/// Who is signed in. Lost when the server stops, which only means signing in
/// again.
#[derive(Debug, Default)]
pub(super) struct Sessions {
    by_token: Mutex<HashMap<String, Session>>,
}

#[derive(Debug)]
struct Session {
    caller: Caller,
    ends_at: DateTime<Utc>,
}

impl Sessions {
    /// Starts a session and returns the cookie that proves it.
    pub(super) fn start(&self, caller: Caller, now: DateTime<Utc>) -> Result<String, io::Error> {
        let token = new_id("s_")?;
        let ends_at = now.checked_add_signed(LIFETIME).unwrap_or(now);
        let mut sessions = self.by_token.lock().expect("sessions poisoned");
        sessions.retain(|_, session| session.ends_at > now);
        sessions.insert(token.clone(), Session { caller, ends_at });
        // Without `Secure`, because the prototype has no TLS.
        Ok(format!(
            "{COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={}",
            LIFETIME.num_seconds()
        ))
    }

    pub(super) fn caller(&self, headers: &HeaderMap, now: DateTime<Utc>) -> Option<Caller> {
        let sessions = self.by_token.lock().expect("sessions poisoned");
        let session = sessions.get(token(headers)?)?;
        (session.ends_at > now).then_some(session.caller)
    }

    pub(super) fn end(&self, headers: &HeaderMap) {
        if let Some(token) = token(headers) {
            let mut sessions = self.by_token.lock().expect("sessions poisoned");
            sessions.remove(token);
        }
    }
}

fn token(headers: &HeaderMap) -> Option<&str> {
    let cookies = headers.get(header::COOKIE)?.to_str().ok()?;
    let mut pairs = cookies
        .split(';')
        .filter_map(|pair| pair.trim().split_once('='));
    pairs
        .find(|(name, _)| *name == COOKIE)
        .map(|(_, value)| value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_ends_after_half_an_hour_or_on_request() {
        let sessions = Sessions::default();
        let start = DateTime::UNIX_EPOCH;
        let cookie = sessions.start(Caller::Citizen, start).unwrap();
        let mut headers = HeaderMap::new();
        let value = format!("other=1; {}", cookie.split(';').next().unwrap());
        headers.insert(header::COOKIE, value.parse().unwrap());
        let after = |minutes| sessions.caller(&headers, start + TimeDelta::minutes(minutes));
        assert_eq!(after(29), Some(Caller::Citizen));
        assert_eq!(after(30), None);
        sessions.end(&headers);
        assert_eq!(after(1), None);
        assert_eq!(sessions.caller(&HeaderMap::new(), start), None);
    }
}
