//! Evaluation of a type-checked syntax tree.

use std::cmp::Ordering;

use chrono::{Datelike, NaiveDate};
use rust_decimal::{Decimal, RoundingStrategy};

use crate::ast::{BinaryOperator, ChainStep, Expr, ExprKind};
use crate::dates;
use crate::error::ExprError;
use crate::function::{BinaryFunction, UnaryFunction};
use crate::unit::{BaseUnit, Unit};
use crate::value::{Type, Value};

pub(crate) fn evaluate(expr: &Expr) -> Result<Value, ExprError> {
    match &expr.kind {
        ExprKind::Literal(value) => Ok(value.clone()),
        ExprKind::Negate(operand) => {
            let (number, unit) = quantity(operand)?;
            let negated = Decimal::ZERO.checked_sub(number);
            Ok(Value::Quantity(negated.ok_or(ExprError::Overflow)?, unit))
        }
        ExprKind::Not(operand) => Ok(Value::Bool(!boolean(operand)?)),
        ExprKind::Binary { .. } => {
            let (first, steps) = expr.chain();
            steps
                .iter()
                .try_fold(evaluate(first)?, |left, step| binary(left, step))
        }
        ExprKind::If {
            condition,
            then,
            otherwise,
        } => {
            if boolean(condition)? {
                evaluate(then)
            } else {
                evaluate(otherwise)
            }
        }
        ExprKind::DateAdd { date, amount, unit } => {
            let start = calendar_day(date)?;
            let amount = whole_number(amount)?;
            Ok(Value::Date(dates::add(start, amount, *unit)?))
        }
        ExprKind::CallUnary { function, operand } => call_unary(*function, operand),
        ExprKind::CallBinary {
            function,
            first,
            second,
        } => call_binary(*function, first, second),
    }
}

fn binary(left: Value, step: &ChainStep<'_>) -> Result<Value, ExprError> {
    // `and` and `or` evaluate the right side only if it can change the result.
    match (step.operator, &left) {
        (BinaryOperator::And, Value::Bool(false)) | (BinaryOperator::Or, Value::Bool(true)) => {
            return Ok(left);
        }
        _ => {}
    }
    let right = evaluate(step.right)?;
    let ordering = || compare(&left, &right, step.position);
    let value = match step.operator {
        BinaryOperator::Add
        | BinaryOperator::Subtract
        | BinaryOperator::Multiply
        | BinaryOperator::Divide => return arithmetic(left, right, step),
        BinaryOperator::Equal => left == right,
        BinaryOperator::NotEqual => left != right,
        BinaryOperator::Less => ordering()?.is_lt(),
        BinaryOperator::LessOrEqual => ordering()?.is_le(),
        BinaryOperator::Greater => ordering()?.is_gt(),
        BinaryOperator::GreaterOrEqual => ordering()?.is_ge(),
        // The left side did not decide, so the right side is the result.
        BinaryOperator::And | BinaryOperator::Or => return Ok(right),
    };
    Ok(Value::Bool(value))
}

fn arithmetic(left: Value, right: Value, step: &ChainStep<'_>) -> Result<Value, ExprError> {
    let (left, left_unit) = into_quantity(left, step.position)?;
    let (right, right_unit) = into_quantity(right, step.position)?;
    let (result, unit) = match step.operator {
        BinaryOperator::Add => (left.checked_add(right), Some(left_unit)),
        BinaryOperator::Subtract => (left.checked_sub(right), Some(left_unit)),
        BinaryOperator::Divide => {
            if right.is_zero() {
                return Err(ExprError::DivisionByZero);
            }
            (left.checked_div(right), left_unit.divide(&right_unit))
        }
        // `binary` passes no other operator than multiplication here.
        BinaryOperator::Multiply
        | BinaryOperator::Equal
        | BinaryOperator::NotEqual
        | BinaryOperator::Less
        | BinaryOperator::LessOrEqual
        | BinaryOperator::Greater
        | BinaryOperator::GreaterOrEqual
        | BinaryOperator::And
        | BinaryOperator::Or => (left.checked_mul(right), left_unit.multiply(&right_unit)),
    };
    match (result, unit) {
        (Some(result), Some(unit)) => Ok(Value::Quantity(result, unit)),
        _ => Err(ExprError::Overflow),
    }
}

fn compare(left: &Value, right: &Value, position: usize) -> Result<Ordering, ExprError> {
    match (left, right) {
        (Value::Quantity(left, _), Value::Quantity(right, _)) => Ok(left.cmp(right)),
        (Value::Date(left), Value::Date(right)) => Ok(left.cmp(right)),
        _ => Err(ExprError::Incompatible {
            left: left.value_type(),
            right: right.value_type(),
            position,
        }),
    }
}

fn call_unary(function: UnaryFunction, operand: &Expr) -> Result<Value, ExprError> {
    let value = match function {
        UnaryFunction::Ceil => {
            let (number, unit) = quantity(operand)?;
            Value::Quantity(number.ceil(), unit)
        }
        UnaryFunction::Floor => {
            let (number, unit) = quantity(operand)?;
            Value::Quantity(number.floor(), unit)
        }
        UnaryFunction::Day => Value::number(calendar_day(operand)?.day().into()),
        UnaryFunction::Month => Value::number(calendar_day(operand)?.month().into()),
        UnaryFunction::Year => Value::number(calendar_day(operand)?.year().into()),
        UnaryFunction::MonthStart => Value::Date(dates::month_start(calendar_day(operand)?)?),
        UnaryFunction::MonthEnd => Value::Date(dates::month_end(calendar_day(operand)?)?),
        UnaryFunction::NextMonthStart => {
            Value::Date(dates::next_month_start(calendar_day(operand)?)?)
        }
        UnaryFunction::YearStart => Value::Date(dates::year_start(whole_number(operand)?)?),
    };
    Ok(value)
}

fn call_binary(function: BinaryFunction, first: &Expr, second: &Expr) -> Result<Value, ExprError> {
    match function {
        BinaryFunction::Min => extreme(first, second, Decimal::min),
        BinaryFunction::Max => extreme(first, second, Decimal::max),
        BinaryFunction::Round => round(first, second),
        BinaryFunction::Later => {
            let later = calendar_day(first)?.max(calendar_day(second)?);
            Ok(Value::Date(later))
        }
        BinaryFunction::Earlier => {
            let earlier = calendar_day(first)?.min(calendar_day(second)?);
            Ok(Value::Date(earlier))
        }
        BinaryFunction::DaysBetween => {
            let days = dates::days_between(calendar_day(first)?, calendar_day(second)?);
            Ok(Value::Quantity(days.into(), Unit::base(BaseUnit::Day)))
        }
        BinaryFunction::MonthsBetween => {
            let months = dates::months_between(calendar_day(first)?, calendar_day(second)?)?;
            Ok(Value::Quantity(months.into(), Unit::base(BaseUnit::Month)))
        }
    }
}

fn extreme(
    first: &Expr,
    second: &Expr,
    select: fn(Decimal, Decimal) -> Decimal,
) -> Result<Value, ExprError> {
    let (first, unit) = quantity(first)?;
    let (second, _) = quantity(second)?;
    Ok(Value::Quantity(select(first, second), unit))
}

/// Rounds half away from zero, as usual for amounts of money.
fn round(operand: &Expr, digits: &Expr) -> Result<Value, ExprError> {
    let (number, unit) = quantity(operand)?;
    let digits = whole_number(digits)?;
    let places = u32::try_from(digits)
        .ok()
        .filter(|places| *places <= Decimal::MAX_SCALE)
        .ok_or_else(|| ExprError::NotAWholeNumber {
            found: digits.to_string(),
        })?;
    let rounded = number.round_dp_with_strategy(places, RoundingStrategy::MidpointAwayFromZero);
    Ok(Value::Quantity(rounded, unit))
}

fn boolean(expr: &Expr) -> Result<bool, ExprError> {
    match evaluate(expr)? {
        Value::Bool(value) => Ok(value),
        other @ (Value::Text(_) | Value::Date(_) | Value::Quantity(..)) => {
            Err(wrong_type("bool", other.value_type(), expr))
        }
    }
}

fn calendar_day(expr: &Expr) -> Result<NaiveDate, ExprError> {
    match evaluate(expr)? {
        Value::Date(date) => Ok(date),
        other @ (Value::Bool(_) | Value::Text(_) | Value::Quantity(..)) => {
            Err(wrong_type("date", other.value_type(), expr))
        }
    }
}

fn quantity(expr: &Expr) -> Result<(Decimal, Unit), ExprError> {
    into_quantity(evaluate(expr)?, expr.position)
}

fn into_quantity(value: Value, position: usize) -> Result<(Decimal, Unit), ExprError> {
    match value {
        Value::Quantity(number, unit) => Ok((number, unit)),
        Value::Bool(_) | Value::Text(_) | Value::Date(_) => Err(ExprError::WrongType {
            expected: "number or quantity",
            found: value.value_type(),
            position,
        }),
    }
}

fn whole_number(expr: &Expr) -> Result<i32, ExprError> {
    let (number, _) = quantity(expr)?;
    let not_whole = || ExprError::NotAWholeNumber {
        found: number.normalize().to_string(),
    };
    if !number.fract().is_zero() {
        return Err(not_whole());
    }
    i32::try_from(number).map_err(|_| not_whole())
}

fn wrong_type(expected: &'static str, found: Type, expr: &Expr) -> ExprError {
    ExprError::WrongType {
        expected,
        found,
        position: expr.position,
    }
}
