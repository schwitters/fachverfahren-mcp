//! Static type and unit check.

use crate::ast::{BinaryOperator, ChainStep, Expr, ExprKind};
use crate::error::ExprError;
use crate::function::{BinaryFunction, UnaryFunction};
use crate::unit::{BaseUnit, Unit};
use crate::value::Type;

/// Determines the type of `expr`, rejecting incompatible operands.
pub(crate) fn type_of(expr: &Expr) -> Result<Type, ExprError> {
    match &expr.kind {
        ExprKind::Literal(value) => Ok(value.value_type()),
        ExprKind::Negate(operand) => Ok(Type::Quantity(quantity(operand)?)),
        ExprKind::Not(operand) => {
            require(operand, &Type::Bool, "bool")?;
            Ok(Type::Bool)
        }
        ExprKind::Binary { .. } => {
            let (first, steps) = expr.chain();
            steps
                .iter()
                .try_fold(type_of(first)?, |left, step| binary(left, step))
        }
        ExprKind::If {
            condition,
            then,
            otherwise,
        } => {
            require(condition, &Type::Bool, "bool")?;
            same_type(type_of(then)?, type_of(otherwise)?, expr.position)
        }
        ExprKind::DateAdd { date, amount, .. } => {
            require(date, &Type::Date, "date")?;
            require(amount, &Type::number(), "number")?;
            Ok(Type::Date)
        }
        ExprKind::CallUnary { function, operand } => call_unary(*function, operand),
        ExprKind::CallBinary {
            function,
            first,
            second,
        } => call_binary(*function, first, second, expr.position),
    }
}

fn binary(left: Type, step: &ChainStep<'_>) -> Result<Type, ExprError> {
    let position = step.position;
    let right = type_of(step.right)?;
    match step.operator {
        BinaryOperator::Add | BinaryOperator::Subtract => same_quantity(left, right, position),
        BinaryOperator::Multiply => {
            let unit = unit_of(left, position)?.multiply(&unit_of(right, position)?);
            unit.map(Type::Quantity).ok_or(ExprError::Overflow)
        }
        BinaryOperator::Divide => {
            let unit = unit_of(left, position)?.divide(&unit_of(right, position)?);
            unit.map(Type::Quantity).ok_or(ExprError::Overflow)
        }
        BinaryOperator::Equal | BinaryOperator::NotEqual => {
            same_type(left, right, position)?;
            Ok(Type::Bool)
        }
        BinaryOperator::Less
        | BinaryOperator::LessOrEqual
        | BinaryOperator::Greater
        | BinaryOperator::GreaterOrEqual => {
            let found = same_type(left, right, position)?;
            if matches!(found, Type::Bool | Type::Text) {
                return Err(ExprError::WrongType {
                    expected: "number, quantity, or date",
                    found,
                    position,
                });
            }
            Ok(Type::Bool)
        }
        BinaryOperator::And | BinaryOperator::Or => {
            expect(left, &Type::Bool, "bool", position)?;
            expect(right, &Type::Bool, "bool", position)?;
            Ok(Type::Bool)
        }
    }
}

fn call_unary(function: UnaryFunction, operand: &Expr) -> Result<Type, ExprError> {
    match function {
        UnaryFunction::Ceil | UnaryFunction::Floor => Ok(Type::Quantity(quantity(operand)?)),
        UnaryFunction::Day | UnaryFunction::Month | UnaryFunction::Year => {
            require(operand, &Type::Date, "date")?;
            Ok(Type::number())
        }
        UnaryFunction::MonthStart | UnaryFunction::MonthEnd | UnaryFunction::NextMonthStart => {
            require(operand, &Type::Date, "date")?;
            Ok(Type::Date)
        }
        UnaryFunction::YearStart => {
            require(operand, &Type::number(), "number")?;
            Ok(Type::Date)
        }
    }
}

fn call_binary(
    function: BinaryFunction,
    first: &Expr,
    second: &Expr,
    position: usize,
) -> Result<Type, ExprError> {
    let result = match function {
        BinaryFunction::Min | BinaryFunction::Max => {
            return same_quantity(type_of(first)?, type_of(second)?, position);
        }
        BinaryFunction::Round => {
            require(second, &Type::number(), "number")?;
            return Ok(Type::Quantity(quantity(first)?));
        }
        BinaryFunction::DaysBetween => Type::Quantity(Unit::base(BaseUnit::Day)),
        BinaryFunction::MonthsBetween => Type::Quantity(Unit::base(BaseUnit::Month)),
        BinaryFunction::Later | BinaryFunction::Earlier => Type::Date,
    };
    require(first, &Type::Date, "date")?;
    require(second, &Type::Date, "date")?;
    Ok(result)
}

fn quantity(expr: &Expr) -> Result<Unit, ExprError> {
    unit_of(type_of(expr)?, expr.position)
}

fn unit_of(found: Type, position: usize) -> Result<Unit, ExprError> {
    match found {
        Type::Quantity(unit) => Ok(unit),
        Type::Bool | Type::Text | Type::Date => Err(ExprError::WrongType {
            expected: "number or quantity",
            found,
            position,
        }),
    }
}

fn require(expr: &Expr, required: &Type, expected: &'static str) -> Result<(), ExprError> {
    expect(type_of(expr)?, required, expected, expr.position)
}

fn expect(
    found: Type,
    required: &Type,
    expected: &'static str,
    position: usize,
) -> Result<(), ExprError> {
    if found == *required {
        return Ok(());
    }
    Err(ExprError::WrongType {
        expected,
        found,
        position,
    })
}

fn same_type(left: Type, right: Type, position: usize) -> Result<Type, ExprError> {
    if left == right {
        return Ok(left);
    }
    Err(ExprError::Incompatible {
        left,
        right,
        position,
    })
}

/// Like [`same_type`], but both operands must be numbers or quantities.
fn same_quantity(left: Type, right: Type, position: usize) -> Result<Type, ExprError> {
    let unit = unit_of(same_type(left, right, position)?, position)?;
    Ok(Type::Quantity(unit))
}
