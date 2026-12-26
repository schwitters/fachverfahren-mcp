//! Values and their types.

use std::fmt;
use std::sync::Arc;

use chrono::{NaiveDate, NaiveTime};
use rust_decimal::Decimal;

use crate::unit::Unit;

/// The result of an expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    /// True or false.
    Bool(bool),
    /// Text.
    Text(String),
    /// A calendar day.
    Date(NaiveDate),
    /// A time of day.
    Time(NaiveTime),
    /// A decimal number with its unit; plain numbers have the empty unit.
    Quantity(Decimal, Unit),
    /// The twelve months of a year, as a list.
    Months(i32),
}

impl Value {
    /// A number without unit.
    #[must_use]
    pub fn number(value: Decimal) -> Self {
        Self::Quantity(value, Unit::none())
    }

    /// The type of this value.
    #[must_use]
    pub fn value_type(&self) -> Type {
        match self {
            Self::Bool(_) => Type::Bool,
            Self::Text(_) => Type::Text,
            Self::Date(_) => Type::Date,
            Self::Time(_) => Type::Time,
            Self::Quantity(_, unit) => Type::Quantity(unit.clone()),
            Self::Months(_) => Type::Months,
        }
    }
}

/// The type of an expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Type {
    /// True or false.
    Bool,
    /// Text.
    Text,
    /// A calendar day.
    Date,
    /// A time of day.
    Time,
    /// One of a fixed set of texts.
    Enum(Arc<[String]>),
    /// A decimal number with this unit; plain numbers have the empty unit.
    Quantity(Unit),
    /// The months of a year.
    Months,
    /// A list of objects from the inputs; usable only by `count`, `sum`, and `is_set`.
    List,
}

impl Type {
    /// The type of numbers without unit.
    #[must_use]
    pub fn number() -> Self {
        Self::Quantity(Unit::none())
    }
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bool => f.write_str("bool"),
            Self::Text => f.write_str("text"),
            Self::Date => f.write_str("date"),
            Self::Time => f.write_str("time"),
            Self::Enum(values) => write!(f, "one of {}", values.join(", ")),
            Self::Months => f.write_str("months of a year"),
            Self::List => f.write_str("list"),
            Self::Quantity(unit) if unit.is_none() => f.write_str("number"),
            Self::Quantity(unit) => write!(f, "quantity in {unit}"),
        }
    }
}
