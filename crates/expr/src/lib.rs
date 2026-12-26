//! Typed expression engine for rulesets and the calculation tools.
//!
//! A [`Syntax`] is parsed text. Checking it against the [`Names`] in reach
//! yields an [`Expression`], which can be evaluated in a [`Context`].
//! Numbers are decimals, never floating point, and carry their unit.
//! The engine is pure: it performs no I/O and never reads the clock.

mod ast;
mod check;
pub mod dates;
mod error;
mod eval;
mod function;
mod lexer;
mod names;
mod parser;
pub mod times;
mod unit;
mod value;

use std::collections::BTreeSet;

pub use error::ExprError;
pub use function::MODULES;
pub use names::{Context, Element, EvalError, MissingInput, NameError, Names, TableSignature};
pub use unit::{BaseUnit, Unit};
pub use value::{Type, Value};

use ast::{BinaryOperator, Expr, ExprKind};
use names::{NoNames, NoValues};

/// Longest accepted expression, in bytes.
pub const MAX_EXPRESSION_BYTES: usize = 2_000;

/// Whether `text` can be used as a name in expressions.
#[must_use]
pub fn is_valid_name(text: &str) -> bool {
    let starts_well = text.starts_with(|c: char| c.is_alphabetic() || c == '_');
    starts_well
        && text.chars().all(|c| c.is_alphanumeric() || c == '_')
        && !parser::RESERVED_WORDS.contains(&text)
}

/// Parsed text whose names and types are not checked yet.
#[derive(Debug, Clone)]
pub struct Syntax {
    root: Expr,
}

impl Syntax {
    /// Parses `text`.
    ///
    /// # Errors
    ///
    /// Returns an [`ExprError`] if the text is too long or malformed.
    pub fn parse(text: &str) -> Result<Self, ExprError> {
        if text.len() > MAX_EXPRESSION_BYTES {
            return Err(ExprError::TooLong {
                max: MAX_EXPRESSION_BYTES,
            });
        }
        let root = parser::parse(lexer::tokenize(text)?)?;
        Ok(Self { root })
    }

    /// True if all conditions are true; stops at the first false one.
    ///
    /// Returns `None` if there are no conditions.
    #[must_use]
    pub fn all(conditions: Vec<Self>) -> Option<Self> {
        Self::join(conditions, BinaryOperator::And)
    }

    /// True if any condition is true; stops at the first true one.
    ///
    /// Returns `None` if there are no conditions.
    #[must_use]
    pub fn any(conditions: Vec<Self>) -> Option<Self> {
        Self::join(conditions, BinaryOperator::Or)
    }

    /// The negation of a condition.
    #[must_use]
    pub fn negated(self) -> Self {
        let position = self.root.position;
        Self {
            root: Expr {
                kind: ExprKind::Not(Box::new(self.root)),
                position,
            },
        }
    }

    fn join(conditions: Vec<Self>, operator: BinaryOperator) -> Option<Self> {
        conditions.into_iter().reduce(|left, right| Self {
            root: Expr {
                position: right.root.position,
                kind: ExprKind::Binary {
                    operator,
                    left: Box::new(left.root),
                    right: Box::new(right.root),
                },
            },
        })
    }

    /// All names the expression mentions, including lists but not tables.
    #[must_use]
    pub fn names(&self) -> BTreeSet<String> {
        let mut names = BTreeSet::new();
        self.root.collect_names(&mut names);
        names
    }

    /// Resolves names and checks types.
    ///
    /// `list` is the list whose element is in reach, if any. If `expected` is
    /// given, the result must have that type.
    ///
    /// # Errors
    ///
    /// Returns an [`ExprError`] for unknown names and incompatible types.
    pub fn check(
        self,
        names: &dyn Names,
        list: Option<&str>,
        expected: Option<&Type>,
    ) -> Result<Expression, ExprError> {
        let mut checker = check::Checker::new(names, list);
        let result_type = match expected {
            Some(expected) => {
                checker.conforms(&self.root, expected)?;
                expected.clone()
            }
            None => checker.type_of(&self.root)?,
        };
        Ok(Expression {
            root: self.root,
            result_type,
        })
    }
}

/// A type-checked expression.
#[derive(Debug, Clone)]
pub struct Expression {
    root: Expr,
    result_type: Type,
}

impl Expression {
    /// Parses and checks a calculation that uses no names.
    ///
    /// # Errors
    ///
    /// Returns an [`ExprError`] if the text is too long, is not a valid
    /// expression, or combines incompatible types or units.
    pub fn parse(text: &str) -> Result<Self, ExprError> {
        Syntax::parse(text)?.check(&NoNames, None, None)
    }

    /// All names the expression mentions, including lists but not tables.
    #[must_use]
    pub fn names(&self) -> BTreeSet<String> {
        let mut names = BTreeSet::new();
        self.root.collect_names(&mut names);
        names
    }

    /// The type every successful evaluation yields.
    #[must_use]
    pub fn result_type(&self) -> &Type {
        &self.result_type
    }

    /// Evaluates a calculation that uses no names.
    ///
    /// # Errors
    ///
    /// Returns an [`ExprError`] for failures that depend on values, such as
    /// division by zero, overflow, or a date outside the supported years.
    pub fn evaluate(&self) -> Result<Value, ExprError> {
        self.evaluate_in(&mut NoValues, None)
            .map_err(|error| match error {
                EvalError::Expression(error) => error,
                // Only reachable if the expression was checked with names.
                EvalError::Missing(missing) => ExprError::UnknownName {
                    name: missing.name,
                    position: 0,
                },
                EvalError::NotInTable { table, .. } => ExprError::UnknownTable {
                    name: table,
                    position: 0,
                },
            })
    }

    /// Evaluates the expression for the given list element.
    ///
    /// # Errors
    ///
    /// Returns an [`EvalError`] if an input is missing or the calculation fails.
    pub fn evaluate_in(
        &self,
        context: &mut dyn Context,
        element: Option<Element>,
    ) -> Result<Value, EvalError> {
        eval::Evaluator::new(context, element).evaluate(&self.root)
    }
}
