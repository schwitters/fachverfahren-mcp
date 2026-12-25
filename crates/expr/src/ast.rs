//! Syntax tree of an expression.

use crate::dates::DateUnit;
use crate::function::{BinaryFunction, UnaryFunction};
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
