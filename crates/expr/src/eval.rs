//! Evaluation of a type-checked syntax tree.

use std::cmp::Ordering;

use chrono::{Datelike, NaiveDate};
use rust_decimal::{Decimal, RoundingStrategy};

use crate::ast::{BinaryOperator, ChainStep, Expr, ExprKind};
use crate::dates;
use crate::error::ExprError;
use crate::function::{BinaryFunction, UnaryFunction};
use crate::names::{Context, Element, EvalError};
use crate::unit::{BaseUnit, Unit};
use crate::value::{Type, Value};

const MONTHS_PER_YEAR: Decimal = Decimal::from_parts(12, 0, 0, false, 0);

/// Evaluates one expression in its context.
pub(crate) struct Evaluator<'a> {
    context: &'a mut dyn Context,
    /// The current elements of the lists in reach, outermost first.
    elements: Vec<Element>,
}

impl<'a> Evaluator<'a> {
    pub(crate) fn new(context: &'a mut dyn Context, element: Option<Element>) -> Self {
        Self {
            context,
            elements: element.into_iter().collect(),
        }
    }

    pub(crate) fn evaluate(&mut self, expr: &Expr) -> Result<Value, EvalError> {
        match &expr.kind {
            ExprKind::Literal(value) => Ok(value.clone()),
            ExprKind::Name(name) => self.context.value(name, &self.elements),
            ExprKind::Negate(operand) => self.negate(operand),
            ExprKind::Not(operand) => Ok(Value::Bool(!self.boolean(operand)?)),
            ExprKind::Binary { .. } => self.chain(expr),
            ExprKind::If {
                condition,
                then,
                otherwise,
            } => {
                if self.boolean(condition)? {
                    self.evaluate(then)
                } else {
                    self.evaluate(otherwise)
                }
            }
            ExprKind::DateAdd { date, amount, unit } => {
                let start = self.calendar_day(date)?;
                let amount = self.whole_number(amount)?;
                Ok(Value::Date(dates::add(start, amount, *unit)?))
            }
            ExprKind::IsSet(name) => Ok(Value::Bool(self.context.is_set(name, &self.elements))),
            ExprKind::Lookup { table, keys } => self.lookup(table, keys),
            ExprKind::Count { list, condition } => self.count(list, condition),
            ExprKind::Sum { list, term, unit } => {
                self.sum(list, term, unit.get().cloned().unwrap_or_default())
            }
            ExprKind::MonthsOf(year) => {
                let year = self.whole_number(year)?;
                // Rejects years outside the supported range.
                dates::year_start(year)?;
                Ok(Value::Months(year))
            }
            ExprKind::MonthlyShare(arguments) => self.monthly_share(arguments),
            ExprKind::CallUnary { function, operand } => self.call_unary(*function, operand),
            ExprKind::CallBinary {
                function,
                first,
                second,
            } => self.call_binary(*function, first, second),
        }
    }

    fn negate(&mut self, operand: &Expr) -> Result<Value, EvalError> {
        let (number, unit) = self.quantity(operand)?;
        let negated = Decimal::ZERO.checked_sub(number);
        Ok(Value::Quantity(negated.ok_or(ExprError::Overflow)?, unit))
    }

    fn chain(&mut self, expr: &Expr) -> Result<Value, EvalError> {
        let (first, steps) = expr.chain();
        let mut left = self.evaluate(first)?;
        for step in &steps {
            // `and` and `or` evaluate the right side only if it can change
            // the result.
            let decided = matches!(
                (step.operator, &left),
                (BinaryOperator::And, Value::Bool(false)) | (BinaryOperator::Or, Value::Bool(true))
            );
            if !decided {
                let right = self.evaluate(step.right)?;
                left = binary(left, right, step)?;
            }
        }
        Ok(left)
    }

    fn lookup(&mut self, table: &str, keys: &[Expr]) -> Result<Value, EvalError> {
        let keys = keys
            .iter()
            .map(|key| self.evaluate(key))
            .collect::<Result<Vec<_>, _>>()?;
        self.context.lookup(table, &keys)
    }

    fn count(&mut self, list: &str, condition: &Expr) -> Result<Value, EvalError> {
        let mut count = 0_u32;
        for index in 0..self.context.list_length(list)? {
            if self.with_element(list, index, |inner| inner.boolean(condition))? {
                count = count.checked_add(1).ok_or(ExprError::Overflow)?;
            }
        }
        Ok(Value::number(count.into()))
    }

    fn sum(&mut self, list: &str, term: &Expr, unit: Unit) -> Result<Value, EvalError> {
        let mut total = Decimal::ZERO;
        for index in 0..self.context.list_length(list)? {
            let (number, _) = self.with_element(list, index, |inner| inner.quantity(term))?;
            total = total.checked_add(number).ok_or(ExprError::Overflow)?;
        }
        Ok(Value::Quantity(total, unit))
    }

    fn with_element<T>(
        &mut self,
        list: &str,
        index: usize,
        evaluate: impl FnOnce(&mut Self) -> Result<T, EvalError>,
    ) -> Result<T, EvalError> {
        self.elements.push(Element {
            list: list.to_owned(),
            index,
        });
        let result = evaluate(self);
        self.elements.pop();
        result
    }

    fn call_unary(&mut self, function: UnaryFunction, operand: &Expr) -> Result<Value, EvalError> {
        let value = match function {
            UnaryFunction::Ceil => {
                let (number, unit) = self.quantity(operand)?;
                Value::Quantity(number.ceil(), unit)
            }
            UnaryFunction::Floor => {
                let (number, unit) = self.quantity(operand)?;
                Value::Quantity(number.floor(), unit)
            }
            UnaryFunction::Day => Value::number(self.calendar_day(operand)?.day().into()),
            UnaryFunction::Month => Value::number(self.calendar_day(operand)?.month().into()),
            UnaryFunction::Year => Value::number(self.calendar_day(operand)?.year().into()),
            UnaryFunction::MonthStart => {
                Value::Date(dates::month_start(self.calendar_day(operand)?)?)
            }
            UnaryFunction::MonthEnd => Value::Date(dates::month_end(self.calendar_day(operand)?)?),
            UnaryFunction::NextMonthStart => {
                Value::Date(dates::next_month_start(self.calendar_day(operand)?)?)
            }
            UnaryFunction::YearStart => {
                Value::Date(dates::year_start(self.whole_number(operand)?)?)
            }
        };
        Ok(value)
    }

    fn call_binary(
        &mut self,
        function: BinaryFunction,
        first: &Expr,
        second: &Expr,
    ) -> Result<Value, EvalError> {
        match function {
            BinaryFunction::Min => self.extreme(first, second, Decimal::min),
            BinaryFunction::Max => self.extreme(first, second, Decimal::max),
            BinaryFunction::Round => self.round(first, second),
            BinaryFunction::PerStarted => {
                let (number, _) = self.quantity(first)?;
                let (size, _) = self.quantity(second)?;
                Ok(Value::number(checked_quotient(number, size)?.ceil()))
            }
            BinaryFunction::Deadline => self.deadline(first, second),
            BinaryFunction::Later
            | BinaryFunction::Earlier
            | BinaryFunction::DaysBetween
            | BinaryFunction::MonthsBetween => {
                let first = self.calendar_day(first)?;
                let second = self.calendar_day(second)?;
                Ok(relate_dates(function, first, second)?)
            }
        }
    }

    fn deadline(&mut self, from: &Expr, duration: &Expr) -> Result<Value, EvalError> {
        let start = self.calendar_day(from)?;
        let (_, unit) = self.quantity(duration)?;
        let amount = self.whole_number(duration)?;
        let unit = unit.as_date_unit().ok_or_else(|| {
            wrong_type(
                "duration in day, month, or year",
                Type::Quantity(unit),
                duration.position,
            )
        })?;
        Ok(Value::Date(dates::add(start, amount, unit)?))
    }

    /// The annual amount times the full months of `[from, to]` in `year`, by 12.
    fn monthly_share(&mut self, arguments: &[Expr; 4]) -> Result<Value, EvalError> {
        let [annual_amount, from, to, year] = arguments;
        let (annual_amount, _) = self.quantity(annual_amount)?;
        let from = self.calendar_day(from)?;
        let to = self.calendar_day(to)?;
        let year = self.whole_number(year)?;
        let mut full_months = 0_u32;
        for index in 0..dates::MONTHS_IN_YEAR {
            let (first, last) = dates::month_of_year(year, index)?;
            if from <= first && last <= to {
                full_months = full_months.checked_add(1).ok_or(ExprError::Overflow)?;
            }
        }
        let share = annual_amount
            .checked_mul(full_months.into())
            .and_then(|total| total.checked_div(MONTHS_PER_YEAR))
            .ok_or(ExprError::Overflow)?;
        Ok(Value::Quantity(share, Unit::base(BaseUnit::Euro)))
    }

    fn extreme(
        &mut self,
        first: &Expr,
        second: &Expr,
        select: fn(Decimal, Decimal) -> Decimal,
    ) -> Result<Value, EvalError> {
        let (first, unit) = self.quantity(first)?;
        let (second, _) = self.quantity(second)?;
        Ok(Value::Quantity(select(first, second), unit))
    }

    /// Rounds half away from zero, as usual for amounts of money.
    fn round(&mut self, operand: &Expr, digits: &Expr) -> Result<Value, EvalError> {
        let (number, unit) = self.quantity(operand)?;
        let digits = self.whole_number(digits)?;
        let places = u32::try_from(digits)
            .ok()
            .filter(|places| *places <= Decimal::MAX_SCALE)
            .ok_or_else(|| ExprError::NotAWholeNumber {
                found: digits.to_string(),
            })?;
        let rounded = number.round_dp_with_strategy(places, RoundingStrategy::MidpointAwayFromZero);
        Ok(Value::Quantity(rounded, unit))
    }

    fn boolean(&mut self, expr: &Expr) -> Result<bool, EvalError> {
        let value = self.evaluate(expr)?;
        if let Value::Bool(value) = value {
            return Ok(value);
        }
        Err(wrong_type("bool", value.value_type(), expr.position).into())
    }

    fn calendar_day(&mut self, expr: &Expr) -> Result<NaiveDate, EvalError> {
        let value = self.evaluate(expr)?;
        if let Value::Date(date) = value {
            return Ok(date);
        }
        Err(wrong_type("date", value.value_type(), expr.position).into())
    }

    fn quantity(&mut self, expr: &Expr) -> Result<(Decimal, Unit), EvalError> {
        Ok(into_quantity(self.evaluate(expr)?, expr.position)?)
    }

    fn whole_number(&mut self, expr: &Expr) -> Result<i32, EvalError> {
        let (number, _) = self.quantity(expr)?;
        let not_whole = || ExprError::NotAWholeNumber {
            found: number.normalize().to_string(),
        };
        if !number.fract().is_zero() {
            return Err(not_whole().into());
        }
        Ok(i32::try_from(number).map_err(|_| not_whole())?)
    }
}

fn relate_dates(
    function: BinaryFunction,
    first: NaiveDate,
    second: NaiveDate,
) -> Result<Value, ExprError> {
    if function == BinaryFunction::Later {
        return Ok(Value::Date(first.max(second)));
    }
    if function == BinaryFunction::Earlier {
        return Ok(Value::Date(first.min(second)));
    }
    if function == BinaryFunction::MonthsBetween {
        let months = dates::months_between(first, second)?;
        return Ok(Value::Quantity(months.into(), Unit::base(BaseUnit::Month)));
    }
    let days = dates::days_between(first, second);
    Ok(Value::Quantity(days.into(), Unit::base(BaseUnit::Day)))
}

fn binary(left: Value, right: Value, step: &ChainStep<'_>) -> Result<Value, ExprError> {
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
            let quotient = checked_quotient(left, right)?;
            (Some(quotient), left_unit.divide(&right_unit))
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

fn checked_quotient(dividend: Decimal, divisor: Decimal) -> Result<Decimal, ExprError> {
    if divisor.is_zero() {
        return Err(ExprError::DivisionByZero);
    }
    dividend.checked_div(divisor).ok_or(ExprError::Overflow)
}

fn compare(left: &Value, right: &Value, position: usize) -> Result<Ordering, ExprError> {
    match (left, right) {
        (Value::Quantity(left, _), Value::Quantity(right, _)) => Ok(left.cmp(right)),
        (Value::Date(left), Value::Date(right)) => Ok(left.cmp(right)),
        (Value::Time(left), Value::Time(right)) => Ok(left.cmp(right)),
        _ => Err(ExprError::Incompatible {
            left: left.value_type(),
            right: right.value_type(),
            position,
        }),
    }
}

fn into_quantity(value: Value, position: usize) -> Result<(Decimal, Unit), ExprError> {
    if let Value::Quantity(number, unit) = value {
        return Ok((number, unit));
    }
    Err(wrong_type(
        "number or quantity",
        value.value_type(),
        position,
    ))
}

fn wrong_type(expected: &'static str, found: Type, position: usize) -> ExprError {
    ExprError::WrongType {
        expected,
        found,
        position,
    }
}
