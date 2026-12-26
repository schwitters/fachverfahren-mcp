//! Static type and unit check.

use crate::ast::{BinaryOperator, ChainStep, Expr, ExprKind};
use crate::error::ExprError;
use crate::function::{BinaryFunction, MODULE_LEVY, UnaryFunction};
use crate::names::{NameError, Names};
use crate::unit::{BaseUnit, Unit};
use crate::value::{Type, Value};

/// Checks one expression against the names in reach.
pub(crate) struct Checker<'a> {
    names: &'a dyn Names,
    /// Lists whose elements are in reach, outermost first.
    lists: Vec<String>,
}

impl<'a> Checker<'a> {
    pub(crate) fn new(names: &'a dyn Names, list: Option<&str>) -> Self {
        Self {
            names,
            lists: list.map(str::to_owned).into_iter().collect(),
        }
    }

    /// Determines the type of `expr`, rejecting incompatible operands.
    pub(crate) fn type_of(&mut self, expr: &Expr) -> Result<Type, ExprError> {
        match &expr.kind {
            ExprKind::Literal(value) => Ok(value.value_type()),
            ExprKind::Name(name) => self.name(name, expr.position),
            ExprKind::Negate(operand) => Ok(Type::Quantity(self.quantity(operand)?)),
            ExprKind::Not(operand) => {
                self.require(operand, &Type::Bool, "bool")?;
                Ok(Type::Bool)
            }
            ExprKind::Binary { .. } => self.chain(expr),
            ExprKind::If {
                condition,
                then,
                otherwise,
            } => {
                self.require(condition, &Type::Bool, "bool")?;
                same_type(self.type_of(then)?, self.type_of(otherwise)?, expr.position)
            }
            ExprKind::DateAdd { date, amount, .. } => {
                self.require(date, &Type::Date, "date")?;
                self.require(amount, &Type::number(), "number")?;
                Ok(Type::Date)
            }
            ExprKind::MonthsOf(year) => {
                self.require(year, &Type::number(), "number")?;
                Ok(Type::Months)
            }
            ExprKind::IsSet(_)
            | ExprKind::Lookup { .. }
            | ExprKind::Count { .. }
            | ExprKind::Sum { .. } => self.surroundings(expr),
            ExprKind::MonthlyShare(arguments) => self.monthly_share(arguments, expr.position),
            ExprKind::CallUnary { function, operand } => self.call_unary(*function, operand),
            ExprKind::CallBinary {
                function,
                first,
                second,
            } => self.call_binary(*function, first, second, expr.position),
        }
    }

    /// Requires `expr` to have the type `expected`.
    ///
    /// Texts are accepted for an enumeration if they are among its values.
    pub(crate) fn conforms(&mut self, expr: &Expr, expected: &Type) -> Result<(), ExprError> {
        if let Type::Enum(values) = expected {
            if let ExprKind::Literal(Value::Text(text)) = &expr.kind {
                return allowed(text, values, expr.position);
            }
            if let ExprKind::If {
                condition,
                then,
                otherwise,
            } = &expr.kind
            {
                self.require(condition, &Type::Bool, "bool")?;
                self.conforms(then, expected)?;
                return self.conforms(otherwise, expected);
            }
        }
        same_type(self.type_of(expr)?, expected.clone(), expr.position)?;
        Ok(())
    }

    fn name(&self, name: &str, position: usize) -> Result<Type, ExprError> {
        self.names
            .type_of(name, &self.lists)
            .map_err(|error| match error {
                NameError::Unknown => ExprError::UnknownName {
                    name: name.to_owned(),
                    position,
                },
                NameError::Ambiguous => ExprError::AmbiguousName {
                    name: name.to_owned(),
                    position,
                },
            })
    }

    /// Expressions that refer to inputs, tables, or lists by name.
    fn surroundings(&mut self, expr: &Expr) -> Result<Type, ExprError> {
        let position = expr.position;
        match &expr.kind {
            ExprKind::IsSet(name) => {
                self.name(name, position)?;
                if !self.names.is_input(name, &self.lists) {
                    return Err(ExprError::NotAnInput {
                        name: name.clone(),
                        position,
                    });
                }
                Ok(Type::Bool)
            }
            ExprKind::Lookup { table, keys } => self.lookup(table, keys, position),
            ExprKind::Count { list, condition } => {
                let found = self.for_each(list, condition, position)?;
                expect(found, &Type::Bool, "bool", condition.position)?;
                Ok(Type::number())
            }
            ExprKind::Sum { list, term, unit } => {
                let found = self.for_each(list, term, position)?;
                let found = unit_of(found, term.position)?;
                // A second check of the same expression finds the same unit.
                Ok(Type::Quantity(unit.get_or_init(|| found).clone()))
            }
            ExprKind::Literal(_)
            | ExprKind::Name(_)
            | ExprKind::Negate(_)
            | ExprKind::Not(_)
            | ExprKind::Binary { .. }
            | ExprKind::If { .. }
            | ExprKind::DateAdd { .. }
            | ExprKind::MonthsOf(_)
            | ExprKind::MonthlyShare(_)
            | ExprKind::CallUnary { .. }
            | ExprKind::CallBinary { .. } => self.type_of(expr),
        }
    }

    fn lookup(&mut self, table: &str, keys: &[Expr], position: usize) -> Result<Type, ExprError> {
        let names = self.names;
        let Some(signature) = names.table(table) else {
            return Err(ExprError::UnknownTable {
                name: table.to_owned(),
                position,
            });
        };
        if keys.len() != signature.keys.len() {
            return Err(ExprError::ArgumentCount {
                function: format!("lookup in {table}"),
                expected: signature.keys.len(),
                found: keys.len(),
            });
        }
        for (key, expected) in keys.iter().zip(&signature.keys) {
            self.conforms(key, expected)?;
        }
        Ok(signature.result.clone())
    }

    /// The type of `body` with an element of `list` in reach.
    fn for_each(&mut self, list: &str, body: &Expr, position: usize) -> Result<Type, ExprError> {
        if !self.names.is_list(list) {
            return Err(ExprError::NotAList {
                name: list.to_owned(),
                position,
            });
        }
        if self.lists.iter().any(|outer| outer == list) {
            // Inner and outer element would have the same names.
            return Err(ExprError::AmbiguousName {
                name: list.to_owned(),
                position,
            });
        }
        self.lists.push(list.to_owned());
        let result = self.type_of(body);
        self.lists.pop();
        result
    }

    fn chain(&mut self, expr: &Expr) -> Result<Type, ExprError> {
        let (first, steps) = expr.chain();
        let mut left = self.type_of(first)?;
        // Only the very first operand can be a literal on the left-hand side.
        let mut left_literal = literal_text(first);
        for step in &steps {
            let right = self.type_of(step.right)?;
            left = match step.operator {
                BinaryOperator::Equal | BinaryOperator::NotEqual => {
                    comparable(left, left_literal, right, step)?;
                    Type::Bool
                }
                BinaryOperator::Add
                | BinaryOperator::Subtract
                | BinaryOperator::Multiply
                | BinaryOperator::Divide
                | BinaryOperator::Less
                | BinaryOperator::LessOrEqual
                | BinaryOperator::Greater
                | BinaryOperator::GreaterOrEqual
                | BinaryOperator::And
                | BinaryOperator::Or => binary(left, right, step)?,
            };
            left_literal = None;
        }
        Ok(left)
    }

    fn call_unary(&mut self, function: UnaryFunction, operand: &Expr) -> Result<Type, ExprError> {
        match function {
            UnaryFunction::Ceil | UnaryFunction::Floor => {
                Ok(Type::Quantity(self.quantity(operand)?))
            }
            UnaryFunction::Day | UnaryFunction::Month | UnaryFunction::Year => {
                self.require(operand, &Type::Date, "date")?;
                Ok(Type::number())
            }
            UnaryFunction::MonthStart | UnaryFunction::MonthEnd | UnaryFunction::NextMonthStart => {
                self.require(operand, &Type::Date, "date")?;
                Ok(Type::Date)
            }
            UnaryFunction::YearStart => {
                self.require(operand, &Type::number(), "number")?;
                Ok(Type::Date)
            }
        }
    }

    fn call_binary(
        &mut self,
        function: BinaryFunction,
        first: &Expr,
        second: &Expr,
        position: usize,
    ) -> Result<Type, ExprError> {
        if let Some(module) = function.module() {
            self.require_module(module, function.name(), position)?;
        }
        let result = match function {
            BinaryFunction::Min | BinaryFunction::Max => {
                return same_quantity(self.type_of(first)?, self.type_of(second)?, position);
            }
            BinaryFunction::Round => {
                self.require(second, &Type::number(), "number")?;
                return Ok(Type::Quantity(self.quantity(first)?));
            }
            BinaryFunction::PerStarted => {
                self.require(first, &Type::number(), "number")?;
                self.require(second, &Type::number(), "number")?;
                return Ok(Type::number());
            }
            BinaryFunction::Deadline => {
                self.require(first, &Type::Date, "date")?;
                let unit = self.quantity(second)?;
                if unit.as_date_unit().is_none() {
                    return Err(ExprError::WrongType {
                        expected: "duration in day, month, or year",
                        found: Type::Quantity(unit),
                        position: second.position,
                    });
                }
                return Ok(Type::Date);
            }
            BinaryFunction::DaysBetween => Type::Quantity(Unit::base(BaseUnit::Day)),
            BinaryFunction::MonthsBetween => Type::Quantity(Unit::base(BaseUnit::Month)),
            BinaryFunction::Later | BinaryFunction::Earlier => Type::Date,
        };
        self.require(first, &Type::Date, "date")?;
        self.require(second, &Type::Date, "date")?;
        Ok(result)
    }

    fn monthly_share(&mut self, arguments: &[Expr; 4], position: usize) -> Result<Type, ExprError> {
        self.require_module(MODULE_LEVY, "monthly_share", position)?;
        let [annual_amount, from, to, year] = arguments;
        let per_year = Type::Quantity(Unit::euro_per_year());
        self.require(annual_amount, &per_year, "quantity in EUR/year")?;
        self.require(from, &Type::Date, "date")?;
        self.require(to, &Type::Date, "date")?;
        self.require(year, &Type::number(), "number")?;
        Ok(Type::Quantity(Unit::base(BaseUnit::Euro)))
    }

    fn require_module(
        &self,
        module: &str,
        function: &str,
        position: usize,
    ) -> Result<(), ExprError> {
        if self.names.has_module(module) {
            return Ok(());
        }
        Err(ExprError::UnknownFunction {
            name: function.to_owned(),
            position,
        })
    }

    fn quantity(&mut self, expr: &Expr) -> Result<Unit, ExprError> {
        unit_of(self.type_of(expr)?, expr.position)
    }

    fn require(
        &mut self,
        expr: &Expr,
        required: &Type,
        expected: &'static str,
    ) -> Result<(), ExprError> {
        expect(self.type_of(expr)?, required, expected, expr.position)
    }
}

fn binary(left: Type, right: Type, step: &ChainStep<'_>) -> Result<Type, ExprError> {
    let position = step.position;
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
        BinaryOperator::Equal
        | BinaryOperator::NotEqual
        | BinaryOperator::Less
        | BinaryOperator::LessOrEqual
        | BinaryOperator::Greater
        | BinaryOperator::GreaterOrEqual => {
            let found = same_type(left, right, position)?;
            if !matches!(found, Type::Quantity(_) | Type::Date | Type::Time) {
                return Err(ExprError::WrongType {
                    expected: "number, quantity, date, or time",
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

/// Checks `=` and `!=`, where texts may meet an enumeration that allows them.
fn comparable(
    left: Type,
    left_literal: Option<&str>,
    right: Type,
    step: &ChainStep<'_>,
) -> Result<(), ExprError> {
    if let (Type::Enum(values), Some(text)) = (&left, literal_text(step.right)) {
        return allowed(text, values, step.right.position);
    }
    if let (Some(text), Type::Enum(values)) = (left_literal, &right) {
        return allowed(text, values, step.position);
    }
    let found = same_type(left, right, step.position)?;
    if matches!(found, Type::Months | Type::List) {
        return Err(ExprError::WrongType {
            expected: "single value",
            found,
            position: step.position,
        });
    }
    Ok(())
}

fn literal_text(expr: &Expr) -> Option<&str> {
    if let ExprKind::Literal(Value::Text(text)) = &expr.kind {
        Some(text)
    } else {
        None
    }
}

fn allowed(text: &str, values: &[String], position: usize) -> Result<(), ExprError> {
    if values.iter().any(|value| value == text) {
        return Ok(());
    }
    Err(ExprError::NotAnAllowedValue {
        value: text.to_owned(),
        position,
    })
}

fn unit_of(found: Type, position: usize) -> Result<Unit, ExprError> {
    if let Type::Quantity(unit) = found {
        return Ok(unit);
    }
    Err(ExprError::WrongType {
        expected: "number or quantity",
        found,
        position,
    })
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
