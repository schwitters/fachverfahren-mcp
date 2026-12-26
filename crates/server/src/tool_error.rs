//! Errors as the model sees them: every one says how to continue.

use serde::Serialize;
use serde_json::Value;

/// Error codes of the specification, section 9.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ErrorCode {
    InvalidFormat,
    FieldNotAllowed,
    ValueNotAllowed,
    UnknownService,
    UnknownCase,
    UnknownRecord,
    ListConflict,
    NoVersion,
    InvalidExpression,
    /// Only callers with a code may do this.
    KeyRequired,
    /// The caller is known but may not do this.
    RoleNotAllowed,
    CaseNotComputed,
    ResultChanged,
    /// The server failed; retrying with other arguments does not help.
    Internal,
}

/// An error answer of a tool.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct ToolError {
    pub(crate) error: ErrorCode,
    /// Boxed to keep `Result`s small.
    #[serde(flatten)]
    pub(crate) details: Box<Details>,
    pub(crate) hint: String,
}

/// What exactly was wrong, as far as it applies.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub(crate) struct Details {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) case_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) field: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) expected: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) received: Option<Value>,
    /// What to ask the person now, for clients that show controls.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) next_question: Option<Value>,
}

impl ToolError {
    pub(crate) fn new(error: ErrorCode, hint: impl Into<String>) -> Self {
        Self {
            error,
            details: Box::default(),
            hint: hint.into(),
        }
    }

    pub(crate) fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = hint.into();
        self
    }

    pub(crate) fn case_id(mut self, case_id: impl Into<String>) -> Self {
        self.details.case_id = Some(case_id.into());
        self
    }

    pub(crate) fn field(mut self, field: impl Into<String>) -> Self {
        self.details.field = Some(field.into());
        self
    }

    pub(crate) fn expected(mut self, expected: impl Into<String>) -> Self {
        self.details.expected = Some(expected.into());
        self
    }

    pub(crate) fn received(mut self, received: Value) -> Self {
        self.details.received = Some(received);
        self
    }

    pub(crate) fn next_question(mut self, question: Value) -> Self {
        self.details.next_question = Some(question);
        self
    }
}
