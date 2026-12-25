//! Who calls: nobody in particular, the citizen, or the staff.
//!
//! This is a proof of concept with one fixed code for each side. The codes
//! are no secrets; a real installation needs real identities here.

use axum::Json;
use axum::extract::Request;
use axum::http::{StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use fachverfahren_rules::Channel;
use serde_json::json;

/// The code of the demo citizen.
pub const CITIZEN_CODE: &str = "buerger-demo";

/// The code of the demo staff.
pub const CASEWORKER_CODE: &str = "sachbearbeitung-demo";

/// The caller of a tool, as the server has established it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Caller {
    /// Came without a code.
    Anonymous,
    /// The citizen, who sees their own cases.
    Citizen,
    /// The staff, who see all cases and decide what only humans may decide.
    Caseworker,
}

impl Caller {
    fn from_code(code: &str) -> Option<Self> {
        match code {
            CITIZEN_CODE => Some(Self::Citizen),
            CASEWORKER_CODE => Some(Self::Caseworker),
            _ => None,
        }
    }

    /// Which inputs the caller may set.
    pub(crate) fn channel(self) -> Channel {
        match self {
            Self::Anonymous | Self::Citizen => Channel::Citizen,
            Self::Caseworker => Channel::Caseworker,
        }
    }

    /// The name in the database and in the log.
    pub(crate) fn role(self) -> &'static str {
        match self {
            Self::Anonymous => "anonymous",
            Self::Citizen => "citizen",
            Self::Caseworker => "caseworker",
        }
    }

    /// The name shown to people.
    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Anonymous => "nicht angemeldet",
            Self::Citizen => "Bürger",
            Self::Caseworker => "Sachbearbeitung",
        }
    }

    /// The owner of the cases this caller creates; nobody owns anonymous ones.
    pub(crate) fn owner(self) -> Option<&'static str> {
        match self {
            Self::Anonymous => None,
            Self::Citizen | Self::Caseworker => Some(self.role()),
        }
    }

    /// Whether the caller may continue a case whose identifier they know.
    pub(crate) fn may_open(self, owner: Option<&str>) -> bool {
        match (self, owner) {
            (Self::Caseworker, _) | (_, None) => true,
            (_, Some(owner)) => self.owner() == Some(owner),
        }
    }

    /// Tells the model whom it is talking to.
    pub(crate) fn instructions(self) -> &'static str {
        match self {
            Self::Anonymous => {
                "Die Person ist nicht angemeldet. Fälle speichern und einen Antrag stellen kann sie \
                 erst nach der Anmeldung als Bürger."
            }
            Self::Citizen => {
                "Die Person ist als Bürger angemeldet. Ihre gespeicherten Fälle findest du mit \
                 find_records und entity case. Einen Antrag gibt sie selbst auf einer Seite der Stadt \
                 frei; du legst nur den Entwurf an."
            }
            Self::Caseworker => {
                "Du sprichst mit der Sachbearbeitung, nicht mit einem Bürger. Sie sieht alle Fälle \
                 (find_records mit entity case) und trifft die Feststellungen, nach denen der Server \
                 fragt. Triff nie selbst eine Feststellung und schlage keine vor. \
                 Teilt sie dir eine Entscheidung mit, rufe immer zuerst evaluate auf; nur das speichert sie."
            }
        }
    }
}

/// Establishes the caller from the header `Authorization: Bearer <code>`.
///
/// A wrong code is refused. Treating it as anonymous would hide the mistake.
pub(crate) async fn identify(mut request: Request, next: Next) -> Response {
    let caller = match request.headers().get(header::AUTHORIZATION) {
        None => Some(Caller::Anonymous),
        Some(value) => value
            .to_str()
            .ok()
            .and_then(|value| value.strip_prefix("Bearer "))
            .and_then(|code| Caller::from_code(code.trim())),
    };
    let Some(caller) = caller else {
        let body = json!({"error": "key_invalid", "hint": "Der Code ist falsch."});
        return (StatusCode::UNAUTHORIZED, Json(body)).into_response();
    };
    request.extensions_mut().insert(caller);
    next.run(request).await
}
