//! Tables with one to three axes.

use std::cmp::Ordering;

use fachverfahren_expr::{EvalError, TableSignature, Value, times};

use crate::error::Problems;
use crate::field_type::{FieldType, TypeResolver};
use crate::source::{AxisSpec, Matching, Node, TableSpec};

const MAX_AXES: usize = 3;

/// A complete table: every combination of keys has exactly one cell.
#[derive(Debug, Clone)]
pub struct Table {
    /// Where the table is found in the law.
    pub legal_ref: String,
    axes: Vec<Axis>,
    /// Row by row; the last axis varies fastest.
    cells: Vec<Value>,
}

#[derive(Debug, Clone)]
struct Axis {
    kind: FieldType,
    steps: Steps,
}

#[derive(Debug, Clone)]
enum Steps {
    Exact {
        keys: Vec<Value>,
        otherwise: Otherwise,
    },
    /// Ascending upper bounds; a bound belongs to the lower step.
    Range { bounds: Vec<Value> },
}

/// What applies to a key that is not listed.
#[derive(Debug, Clone)]
enum Otherwise {
    Error,
    Last,
    Fixed(Value),
}

impl Axis {
    fn length(&self) -> usize {
        match &self.steps {
            Steps::Exact { keys, .. } => keys.len(),
            Steps::Range { bounds } => bounds.len().saturating_add(1),
        }
    }
}

impl Table {
    pub(crate) fn compile(
        name: &str,
        spec: &TableSpec,
        types: &TypeResolver<'_>,
        problems: &mut Problems,
    ) -> Option<(Self, TableSignature)> {
        let location = format!("tables.{name}");
        let result = types.value(&spec.result.0, &format!("{location}.result"), problems)?;
        if spec.axes.is_empty() || spec.axes.len() > MAX_AXES {
            problems.add(format!("{location}.axes"), "a table has one to three axes");
            return None;
        }
        let axes: Vec<Option<Axis>> = spec
            .axes
            .iter()
            .map(|axis| {
                let place = format!("{location}.axes.{}", axis.name);
                compile_axis(axis, &result, types, &place, problems)
            })
            .collect();
        let axes: Vec<Axis> = axes.into_iter().collect::<Option<_>>()?;
        let mut cells = Vec::new();
        let place = format!("{location}.cells");
        collect_cells(&spec.cells, &axes, &result, &place, &mut cells, problems)?;
        let signature = TableSignature {
            keys: axes
                .iter()
                .map(|axis| axis.kind.expression_type())
                .collect(),
            result: result.expression_type(),
        };
        let table = Self {
            legal_ref: spec.legal_ref.clone(),
            axes,
            cells,
        };
        Some((table, signature))
    }

    /// Reads the cell for one key per axis.
    pub(crate) fn lookup(&self, name: &str, keys: &[Value]) -> Result<Value, EvalError> {
        let missing = |key: &Value| EvalError::NotInTable {
            table: name.to_owned(),
            key: written(key),
        };
        let mut cell = 0_usize;
        for (axis, key) in self.axes.iter().zip(keys) {
            let step = match &axis.steps {
                Steps::Range { bounds } => bounds
                    .iter()
                    .position(|bound| ascending(key, bound) != Some(Ordering::Greater))
                    .unwrap_or(bounds.len()),
                Steps::Exact { keys, otherwise } => {
                    match (
                        keys.iter().position(|candidate| candidate == key),
                        otherwise,
                    ) {
                        (Some(step), _) => step,
                        (None, Otherwise::Last) => keys.len().saturating_sub(1),
                        (None, Otherwise::Fixed(value)) => return Ok(value.clone()),
                        (None, Otherwise::Error) => return Err(missing(key)),
                    }
                }
            };
            // Cannot overflow: the product of the lengths is the cell count.
            cell = cell.saturating_mul(axis.length()).saturating_add(step);
        }
        let last_key = keys.last().map_or_else(String::new, written);
        self.cells.get(cell).cloned().ok_or(EvalError::NotInTable {
            table: name.to_owned(),
            key: last_key,
        })
    }
}

fn written(value: &Value) -> String {
    match value {
        Value::Bool(value) => value.to_string(),
        Value::Text(text) => text.clone(),
        Value::Date(date) => date.to_string(),
        Value::Time(time) => times::written(*time),
        Value::Quantity(number, _) => number.normalize().to_string(),
        Value::Months(year) => year.to_string(),
    }
}

fn ascending(left: &Value, right: &Value) -> Option<Ordering> {
    match (left, right) {
        (Value::Quantity(left, _), Value::Quantity(right, _)) => Some(left.cmp(right)),
        (Value::Date(left), Value::Date(right)) => Some(left.cmp(right)),
        (Value::Time(left), Value::Time(right)) => Some(left.cmp(right)),
        _ => None,
    }
}

fn compile_axis(
    spec: &AxisSpec,
    result: &FieldType,
    types: &TypeResolver<'_>,
    location: &str,
    problems: &mut Problems,
) -> Option<Axis> {
    let kind = types.value(&spec.kind.0, location, problems)?;
    let steps = match spec.matching {
        Matching::Exact => {
            if spec.bounds.is_some() {
                problems.add(location, "`match: exact` takes `keys`, not `bounds`");
            }
            let keys = steps(spec.keys.as_ref(), "keys", &kind, location, problems)?;
            for (index, key) in keys.iter().enumerate() {
                if keys.iter().take(index).any(|earlier| earlier == key) {
                    problems.add(location, format!("key {} is repeated", written(key)));
                }
            }
            let otherwise = match spec.otherwise.as_deref() {
                None | Some("error") => Otherwise::Error,
                Some("last") => Otherwise::Last,
                Some(text) => Otherwise::Fixed(problems.check(location, result.parse(text))?),
            };
            Steps::Exact { keys, otherwise }
        }
        Matching::Range => {
            if spec.keys.is_some() || spec.otherwise.is_some() {
                problems.add(location, "`match: range` takes only `bounds`");
            }
            let bounds = steps(spec.bounds.as_ref(), "bounds", &kind, location, problems)?;
            let ordered = bounds
                .iter()
                .zip(bounds.iter().skip(1))
                .all(|(lower, upper)| ascending(lower, upper) == Some(Ordering::Less));
            let comparable = matches!(
                kind,
                FieldType::Quantity { .. } | FieldType::Date { .. } | FieldType::Time
            );
            if !comparable {
                problems.add(location, "`match: range` needs numbers, dates, or times");
            } else if !ordered {
                problems.add(location, "`bounds` must be strictly ascending");
            }
            Steps::Range { bounds }
        }
    };
    Some(Axis { kind, steps })
}

fn steps(
    texts: Option<&Vec<String>>,
    name: &str,
    kind: &FieldType,
    location: &str,
    problems: &mut Problems,
) -> Option<Vec<Value>> {
    let Some(texts) = texts.filter(|texts| !texts.is_empty()) else {
        problems.add(location, format!("needs `{name}`"));
        return None;
    };
    texts
        .iter()
        .map(|text| problems.check(location, kind.parse(text)))
        .collect()
}

fn collect_cells(
    node: &Node,
    axes: &[Axis],
    result: &FieldType,
    location: &str,
    cells: &mut Vec<Value>,
    problems: &mut Problems,
) -> Option<()> {
    let Some((axis, inner)) = axes.split_first() else {
        let Node::Scalar(text) = node else {
            problems.add(location, "expected a single value");
            return None;
        };
        cells.push(problems.check(location, result.parse(text))?);
        return Some(());
    };
    let Node::List(items) = node else {
        problems.add(location, "expected a list");
        return None;
    };
    if items.len() != axis.length() {
        problems.add(
            location,
            format!("expected {} entries, found {}", axis.length(), items.len()),
        );
        return None;
    }
    for (index, item) in items.iter().enumerate() {
        let place = format!("{location}[{index}]");
        collect_cells(item, inner, result, &place, cells, problems)?;
    }
    Some(())
}
