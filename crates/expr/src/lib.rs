//! Typed expression engine for rulesets and the calculation tools.
//!
//! An [`Expression`] is parsed and type-checked once and can then be evaluated.
//! Numbers are decimals, never floating point, and carry their unit.
//! The engine is pure: it performs no I/O and never reads the clock.

mod ast;
mod check;
pub mod dates;
mod error;
mod eval;
mod function;
mod lexer;
mod parser;
mod unit;
mod value;

pub use error::ExprError;
pub use unit::{BaseUnit, Unit};
pub use value::{Type, Value};

/// Longest accepted expression, in bytes.
pub const MAX_EXPRESSION_BYTES: usize = 2_000;

/// A parsed and type-checked expression.
#[derive(Debug, Clone)]
pub struct Expression {
    root: ast::Expr,
    result_type: Type,
}

impl Expression {
    /// Parses and type-checks `text`.
    ///
    /// # Errors
    ///
    /// Returns an [`ExprError`] if the text is too long, is not a valid
    /// expression, or combines incompatible types or units.
    pub fn parse(text: &str) -> Result<Self, ExprError> {
        if text.len() > MAX_EXPRESSION_BYTES {
            return Err(ExprError::TooLong {
                max: MAX_EXPRESSION_BYTES,
            });
        }
        let root = parser::parse(lexer::tokenize(text)?)?;
        let result_type = check::type_of(&root)?;
        Ok(Self { root, result_type })
    }

    /// The type every successful evaluation yields.
    #[must_use]
    pub fn result_type(&self) -> &Type {
        &self.result_type
    }

    /// Evaluates the expression.
    ///
    /// # Errors
    ///
    /// Returns an [`ExprError`] for failures that depend on values, such as
    /// division by zero, overflow, or a date outside the supported years.
    pub fn evaluate(&self) -> Result<Value, ExprError> {
        eval::evaluate(&self.root)
    }
}
