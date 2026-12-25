//! Syntax tree of an expression.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use crate::dates::DateUnit;
use crate::function::{BinaryFunction, UnaryFunction};
use crate::unit::Unit;
use crate::value::Value;

/// A node of the syntax tree.
#[derive(Debug, Clone)]
pub(crate) struct Expr {
    pub(crate) kind: ExprKind,
    /// Byte offset used in error messages.
    pub(crate) position: usize,
}

#[derive(Debug, Clone)]
pub(crate) enum ExprKind {
    Literal(Value),
    /// An input, parameter, or rule.
    Name(String),
    Negate(Box<Expr>),
    Not(Box<Expr>),
    Binary {
        operator: BinaryOperator,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    If {
        condition: Box<Expr>,
        then: Box<Expr>,
        otherwise: Box<Expr>,
    },
    /// Separate from `Call` because the last argument is a unit, not a value.
    DateAdd {
        date: Box<Expr>,
        amount: Box<Expr>,
        unit: DateUnit,
    },
    /// Whether an input was given and not only its default applies.
    IsSet(String),
    /// Reads a table, with one key per axis.
    Lookup {
        table: String,
        keys: Vec<Expr>,
    },
    /// Number of elements of a list that meet a condition.
    Count {
        list: String,
        condition: Box<Expr>,
    },
    Sum {
        list: String,
        term: Box<Expr>,
        /// Set by the type check; an empty sum is zero in this unit.
        unit: OnceLock<Unit>,
    },
    /// The twelve months of a year.
    MonthsOf(Box<Expr>),
    /// `monthly_share(annual_amount, from, to, year)`
    MonthlyShare(Box<[Expr; 4]>),
    CallUnary {
        function: UnaryFunction,
        operand: Box<Expr>,
    },
    CallBinary {
        function: BinaryFunction,
        first: Box<Expr>,
        second: Box<Expr>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BinaryOperator {
    Add,
    Subtract,
    Multiply,
    Divide,
    Equal,
    NotEqual,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
    And,
    Or,
}

/// One step of a chain: `operator right`, applied to everything before it.
pub(crate) struct ChainStep<'a> {
    pub(crate) operator: BinaryOperator,
    pub(crate) right: &'a Expr,
    pub(crate) position: usize,
}

impl Expr {
    /// Splits a chain such as `a + b - c` into its first operand and its steps
    /// in evaluation order.
    ///
    /// Chains are trees as high as they are long. Walking them in a loop keeps
    /// the recursion depth independent of the chain length.
    pub(crate) fn chain(&self) -> (&Expr, Vec<ChainStep<'_>>) {
        let mut first = self;
        let mut steps = Vec::new();
        while let ExprKind::Binary {
            operator,
            left,
            right,
        } = &first.kind
        {
            steps.push(ChainStep {
                operator: *operator,
                right,
                position: first.position,
            });
            first = left;
        }
        steps.reverse();
        (first, steps)
    }
}

impl Expr {
    /// Adds every mentioned name to `names`; tables have their own namespace.
    pub(crate) fn collect_names(&self, names: &mut BTreeSet<String>) {
        match &self.kind {
            ExprKind::Literal(_) => {}
            ExprKind::Name(name) | ExprKind::IsSet(name) => {
                names.insert(name.clone());
            }
            ExprKind::Negate(operand)
            | ExprKind::Not(operand)
            | ExprKind::MonthsOf(operand)
            | ExprKind::CallUnary { operand, .. } => operand.collect_names(names),
            ExprKind::Binary { .. } => {
                let (first, steps) = self.chain();
                first.collect_names(names);
                for step in steps {
                    step.right.collect_names(names);
                }
            }
            ExprKind::If {
                condition,
                then,
                otherwise,
            } => {
                condition.collect_names(names);
                then.collect_names(names);
                otherwise.collect_names(names);
            }
            ExprKind::DateAdd {
                date: first,
                amount: second,
                ..
            }
            | ExprKind::CallBinary { first, second, .. } => {
                first.collect_names(names);
                second.collect_names(names);
            }
            ExprKind::Lookup { keys, .. } => {
                for key in keys {
                    key.collect_names(names);
                }
            }
            ExprKind::Count {
                list,
                condition: body,
            }
            | ExprKind::Sum {
                list, term: body, ..
            } => {
                names.insert(list.clone());
                body.collect_names(names);
            }
            ExprKind::MonthlyShare(arguments) => {
                for argument in arguments.iter() {
                    argument.collect_names(names);
                }
            }
        }
    }
}
