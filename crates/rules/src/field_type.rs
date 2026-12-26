//! Resolved types and the values they accept.

use std::sync::Arc;

use chrono::NaiveDate;
use fachverfahren_expr::{Type, Unit, Value, dates, times};
use rust_decimal::Decimal;

use crate::error::Problems;
use crate::match_text::MatchText;
use crate::source::{Entries, FieldSpec, TypeSpec};

/// Longest chain of named types.
const MAX_ALIAS_DEPTH: usize = 8;

const BASE_TYPES: [&str; 11] = [
    "bool",
    "number",
    "quantity",
    "amount",
    "date",
    "time",
    "duration",
    "text",
    "enum",
    "object",
    "object_list",
];

const DURATION_UNITS: [&str; 4] = ["day", "month", "year", "h"];

/// The values of an enumeration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnumType {
    /// The internal values.
    pub values: Arc<[String]>,
    /// How the server maps a person's wording, if it does.
    pub match_text: Option<MatchText>,
}

/// The type of a single value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldType {
    /// True or false.
    Bool,
    /// A calendar day.
    Date {
        /// Earliest accepted day.
        min: Option<NaiveDate>,
        /// Latest accepted day.
        max: Option<NaiveDate>,
    },
    /// A time of day.
    Time,
    /// A decimal number; plain numbers have the empty unit.
    Quantity {
        /// The unit.
        unit: Unit,
        /// Smallest accepted number.
        min: Option<Decimal>,
        /// Largest accepted number.
        max: Option<Decimal>,
        /// Whether decimal places are refused.
        integer: bool,
    },
    /// Free text.
    Text {
        /// Largest number of characters.
        max_length: Option<usize>,
    },
    /// One of several values.
    Enum(Arc<EnumType>),
}

impl FieldType {
    /// The type as the expression engine sees it.
    #[must_use]
    pub fn expression_type(&self) -> Type {
        match self {
            Self::Bool => Type::Bool,
            Self::Date { .. } => Type::Date,
            Self::Time => Type::Time,
            Self::Quantity { unit, .. } => Type::Quantity(unit.clone()),
            Self::Text { .. } => Type::Text,
            Self::Enum(enumeration) => Type::Enum(Arc::clone(&enumeration.values)),
        }
    }

    /// Whether only part of the values of the base type are accepted.
    pub(crate) fn has_limits(&self) -> bool {
        match self {
            Self::Bool | Self::Time | Self::Enum(_) => false,
            Self::Date { min, max } => min.is_some() || max.is_some(),
            Self::Quantity {
                min, max, integer, ..
            } => min.is_some() || max.is_some() || *integer,
            Self::Text { max_length } => max_length.is_some(),
        }
    }

    /// Reads a value from its written form.
    ///
    /// # Errors
    ///
    /// Returns a description of what was expected.
    pub fn parse(&self, text: &str) -> Result<Value, String> {
        match self {
            Self::Bool => match text {
                "true" => Ok(Value::Bool(true)),
                "false" => Ok(Value::Bool(false)),
                _ => Err(format!("expected true or false, found {text:?}")),
            },
            Self::Date { min, max } => {
                let date = parse_date(text)?;
                within(&date, min.as_ref(), max.as_ref())?;
                Ok(Value::Date(date))
            }
            Self::Time => {
                let time = times::parse(text);
                time.map(Value::Time)
                    .ok_or_else(|| format!("expected a time HH:MM, found {text:?}"))
            }
            Self::Quantity {
                unit,
                min,
                max,
                integer,
            } => {
                let number = parse_number(text)?;
                if *integer && !number.fract().is_zero() {
                    return Err(format!("expected a whole number, found {text}"));
                }
                within(&number, min.as_ref(), max.as_ref())?;
                Ok(Value::Quantity(number, unit.clone()))
            }
            Self::Text { max_length } => {
                if max_length.is_some_and(|max| text.chars().count() > max) {
                    return Err("text is too long".to_owned());
                }
                Ok(Value::Text(text.to_owned()))
            }
            Self::Enum(enumeration) => {
                if enumeration.values.iter().any(|value| value == text) {
                    return Ok(Value::Text(text.to_owned()));
                }
                let values = enumeration.values.join(", ");
                Err(format!("expected one of {values}, found {text:?}"))
            }
        }
    }
}

fn within<T: PartialOrd + std::fmt::Display>(
    value: &T,
    min: Option<&T>,
    max: Option<&T>,
) -> Result<(), String> {
    if let Some(min) = min.filter(|min| value < min) {
        return Err(format!("{value} is less than {min}"));
    }
    if let Some(max) = max.filter(|max| value > max) {
        return Err(format!("{value} is more than {max}"));
    }
    Ok(())
}

pub(crate) fn parse_date(text: &str) -> Result<NaiveDate, String> {
    dates::parse_iso(text).ok_or_else(|| format!("expected a date YYYY-MM-DD, found {text:?}"))
}

fn parse_number(text: &str) -> Result<Decimal, String> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    let plain = digits.chars().all(|c| c.is_ascii_digit() || c == '.');
    Decimal::from_str_exact(text)
        .ok()
        .filter(|_| plain)
        .ok_or_else(|| format!("expected a decimal number, found {text:?}"))
}

/// What a type specification stands for.
#[derive(Debug, Clone)]
pub(crate) enum Resolved {
    Value(FieldType),
    /// A group of fields; see [`TypeResolver::object`].
    Object,
    /// A list of objects of the named type.
    List(String),
}

/// Resolves type specifications against the named types of the ruleset.
pub(crate) struct TypeResolver<'a> {
    named: &'a Entries<TypeSpec>,
}

impl<'a> TypeResolver<'a> {
    pub(crate) fn new(named: &'a Entries<TypeSpec>) -> Self {
        Self { named }
    }

    /// Checks all named types, including unused ones.
    pub(crate) fn check_named(&self, problems: &mut Problems) {
        for (name, spec) in self.named.iter() {
            let location = format!("types.{name}");
            if BASE_TYPES.contains(&name) {
                problems.add(&location, "redefines a base type");
            }
            self.resolve(spec, &location, problems);
        }
    }

    /// The fields of an object type.
    pub(crate) fn object(
        &self,
        name: &str,
        location: &str,
        problems: &mut Problems,
    ) -> Option<&'a Entries<FieldSpec>> {
        let fields = self
            .named
            .get(name)
            .filter(|spec| spec.kind == "object")
            .and_then(|spec| spec.fields.as_ref());
        if fields.is_none() {
            problems.add(location, format!("`{name}` is not an object type"));
        }
        fields
    }

    /// Resolves a type that must describe a single value.
    pub(crate) fn value(
        &self,
        spec: &TypeSpec,
        location: &str,
        problems: &mut Problems,
    ) -> Option<FieldType> {
        match self.resolve(spec, location, problems)? {
            Resolved::Value(kind) => Some(kind),
            Resolved::Object | Resolved::List(_) => {
                problems.add(location, "must be the type of a single value");
                None
            }
        }
    }

    pub(crate) fn resolve(
        &self,
        spec: &TypeSpec,
        location: &str,
        problems: &mut Problems,
    ) -> Option<Resolved> {
        let mut spec = spec;
        for _ in 0..MAX_ALIAS_DEPTH {
            if BASE_TYPES.contains(&spec.kind.as_str()) {
                return base_type(spec, location, problems);
            }
            if has_details(spec) {
                problems.add(location, format!("`{}` takes no details here", spec.kind));
                return None;
            }
            let Some(named) = self.named.get(&spec.kind) else {
                problems.add(location, format!("unknown type `{}`", spec.kind));
                return None;
            };
            spec = named;
        }
        problems.add(location, "named types refer to each other too deeply");
        None
    }
}

fn has_details(spec: &TypeSpec) -> bool {
    !details(spec).is_empty()
}

/// The names of all details that are present.
fn details(spec: &TypeSpec) -> Vec<&'static str> {
    [
        ("unit", spec.unit.is_some()),
        ("min", spec.min.is_some()),
        ("max", spec.max.is_some()),
        ("integer", spec.integer),
        ("max_length", spec.max_length.is_some()),
        ("values", spec.values.is_some()),
        ("match_text", spec.match_text.is_some()),
        ("fields", spec.fields.is_some()),
        ("of", spec.of.is_some()),
    ]
    .into_iter()
    .filter(|(_, present)| *present)
    .map(|(name, _)| name)
    .collect()
}

fn base_type(spec: &TypeSpec, location: &str, problems: &mut Problems) -> Option<Resolved> {
    let allowed: &[&str] = match spec.kind.as_str() {
        "number" => &["min", "max", "integer"],
        "quantity" => &["unit", "min", "max"],
        "duration" => &["unit"],
        "amount" | "date" => &["min", "max"],
        "text" => &["max_length"],
        "enum" => &["values", "match_text"],
        "object" => &["fields"],
        "object_list" => &["of"],
        _ => &[],
    };
    for detail in details(spec) {
        if !allowed.contains(&detail) {
            problems.add(location, format!("`{}` takes no `{detail}`", spec.kind));
        }
    }
    let value = match spec.kind.as_str() {
        "bool" => FieldType::Bool,
        "time" => FieldType::Time,
        "number" => quantity(spec, Unit::none(), location, problems)?,
        "amount" => quantity(spec, Unit::parse("EUR")?, location, problems)?,
        "quantity" | "duration" => {
            let unit = unit(spec, location, problems)?;
            quantity(spec, unit, location, problems)?
        }
        "date" => {
            let mut bound = |text: &Option<String>| match text {
                Some(text) => problems.check(location, parse_date(text)).map(Some),
                None => Some(None),
            };
            FieldType::Date {
                min: bound(&spec.min)?,
                max: bound(&spec.max)?,
            }
        }
        "text" => FieldType::Text {
            max_length: match &spec.max_length {
                Some(text) => Some(problems.check(location, text.parse::<usize>())?),
                None => None,
            },
        },
        "enum" => enumeration(spec, location, problems)?,
        "object" => {
            if spec.fields.is_none() {
                problems.add(location, "`object` needs `fields`");
            }
            return Some(Resolved::Object);
        }
        _ => {
            let of = spec.of.clone();
            if of.is_none() {
                problems.add(location, "`object_list` needs `of`");
            }
            return of.map(Resolved::List);
        }
    };
    Some(Resolved::Value(value))
}

fn unit(spec: &TypeSpec, location: &str, problems: &mut Problems) -> Option<Unit> {
    let Some(text) = &spec.unit else {
        problems.add(location, format!("`{}` needs `unit`", spec.kind));
        return None;
    };
    if spec.kind == "duration" && !DURATION_UNITS.contains(&text.as_str()) {
        problems.add(location, format!("{text:?} is not a unit of time"));
        return None;
    }
    let unit = Unit::parse(text);
    if unit.is_none() {
        problems.add(location, format!("unknown unit {text:?}"));
    }
    unit
}

fn quantity(
    spec: &TypeSpec,
    unit: Unit,
    location: &str,
    problems: &mut Problems,
) -> Option<FieldType> {
    let mut bound = |text: &Option<String>| match text {
        Some(text) => problems.check(location, parse_number(text)).map(Some),
        None => Some(None),
    };
    let min = bound(&spec.min)?;
    let max = bound(&spec.max)?;
    if let (Some(min), Some(max)) = (min, max)
        && min > max
    {
        problems.add(location, "`min` is more than `max`");
    }
    Some(FieldType::Quantity {
        unit,
        min,
        max,
        integer: spec.integer,
    })
}

fn enumeration(spec: &TypeSpec, location: &str, problems: &mut Problems) -> Option<FieldType> {
    let Some(values) = spec.values.as_ref().filter(|values| !values.is_empty()) else {
        problems.add(location, "`enum` needs `values`");
        return None;
    };
    for (index, value) in values.iter().enumerate() {
        if values
            .iter()
            .skip(index)
            .filter(|other| *other == value)
            .count()
            > 1
        {
            problems.add(location, format!("value `{value}` is repeated"));
        }
    }
    let match_text = spec
        .match_text
        .as_ref()
        .map(|spec| MatchText::compile(spec, values, &format!("{location}.match_text"), problems));
    Some(FieldType::Enum(Arc::new(EnumType {
        values: values.clone().into(),
        match_text,
    })))
}
