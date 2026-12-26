//! Runs the test cases a ruleset brings along.

use std::collections::BTreeMap;

use fachverfahren_expr::{Value, times};

use crate::error::Problem;
use crate::evaluate::{Evaluation, Outcome, RuleValue};
use crate::field_type::parse_date;
use crate::input::{Field, Given, Input, Inputs};
use crate::ruleset::{RuleType, Ruleset};
use crate::source::{Channel, Node, TestSpec};

const STATUS: &str = "status";
const FIELD: &str = "field";

/// Returns one problem per failed test case.
pub(crate) fn run(ruleset: &Ruleset, tests: &[TestSpec]) -> Vec<Problem> {
    tests
        .iter()
        .filter_map(|test| {
            let message = run_one(ruleset, test).err()?;
            Some(Problem {
                location: format!("tests.{}", test.id),
                message,
            })
        })
        .collect()
}

fn run_one(ruleset: &Ruleset, test: &TestSpec) -> Result<(), String> {
    let channel = test.channel.unwrap_or(Channel::Caseworker);
    let inputs = read_inputs(ruleset, test, channel)?;
    let mut evaluation = Evaluation::new(ruleset, &inputs);

    let as_of = test.as_of.as_deref().map(parse_date).transpose()?;
    let version_date = evaluation
        .version_date()
        .map_err(|error| error.to_string())?;
    if let Some(day) = version_date.or(as_of)
        && !ruleset.is_valid_on(day)
    {
        return Err(format!("the ruleset does not apply on {day}"));
    }

    let outcome = evaluation.outcome().map_err(|error| error.to_string())?;
    let (status, field) = match outcome {
        Outcome::InputsMissing(field) => ("inputs_missing", Some(field.to_string())),
        Outcome::HumanDecides { field, .. } => ("human_decides", Some(field.to_string())),
        Outcome::InterpretationOpen { .. } => ("interpretation_open", None),
        Outcome::Computed(_) => ("computed", None),
    };
    let found = match &field {
        Some(field) => format!("{status} for {field}"),
        None => status.to_owned(),
    };
    let expected_status = test.expected.get(STATUS).ok_or("expected needs `status`")?;
    if scalar(expected_status)? != status {
        return Err(format!(
            "expected {}, found {found}",
            scalar(expected_status)?
        ));
    }
    for (name, expected) in test.expected.iter() {
        match name {
            STATUS => {}
            FIELD => {
                let expected = scalar(expected)?;
                if field.as_deref() != Some(expected) {
                    return Err(format!("expected the field {expected}, found {found}"));
                }
            }
            _ => check_rule(ruleset, &mut evaluation, name, expected)?,
        }
    }
    Ok(())
}

fn check_rule(
    ruleset: &Ruleset,
    evaluation: &mut Evaluation<'_>,
    name: &str,
    expected: &Node,
) -> Result<(), String> {
    let rule = ruleset
        .rules
        .get(name)
        .ok_or_else(|| format!("expected names `{name}`, which is not a rule"))?;
    let RuleType::Value(kind) = &rule.result else {
        return Err(format!("`{name}` is a list and cannot be compared"));
    };
    let parse = |node: &Node| {
        kind.parse(scalar(node)?)
            .map_err(|message| format!("expected {name}: {message}"))
    };
    let expected = match expected {
        Node::List(items) => RuleValue::Each(items.iter().map(parse).collect::<Result<_, _>>()?),
        Node::Scalar(_) | Node::Map(_) => RuleValue::Single(parse(expected)?),
    };
    let found = evaluation
        .rule(name)
        .map_err(|error| format!("{name}: {error}"))?;
    if found != expected {
        return Err(format!(
            "{name}: expected {}, found {}",
            describe(&expected),
            describe(&found)
        ));
    }
    Ok(())
}

fn describe(value: &RuleValue) -> String {
    match value {
        RuleValue::Single(value) => describe_one(value),
        RuleValue::Each(values) => {
            let values: Vec<String> = values.iter().map(describe_one).collect();
            format!("[{}]", values.join(", "))
        }
    }
}

fn describe_one(value: &Value) -> String {
    match value {
        Value::Bool(value) => value.to_string(),
        Value::Text(text) => text.clone(),
        Value::Date(day) => day.to_string(),
        Value::Time(time) => times::written(*time),
        Value::Quantity(number, unit) if unit.is_none() => number.normalize().to_string(),
        Value::Quantity(number, unit) => format!("{} {unit}", number.normalize()),
        Value::Months(year) => format!("months of {year}"),
    }
}

fn read_inputs(ruleset: &Ruleset, test: &TestSpec, channel: Channel) -> Result<Inputs, String> {
    let mut inputs = Inputs::default();
    for (name, node) in test.inputs.iter() {
        match ruleset.input(name) {
            Some(Input::Field(field)) => inputs.set(name, accept(field, node, channel, name)?),
            Some(Input::List(list)) => {
                let Node::List(items) = node else {
                    return Err(format!("{name}: expected a list"));
                };
                let mut elements = Vec::new();
                for (index, item) in items.iter().enumerate() {
                    let place = format!("{name}[{index}]");
                    elements.push(read_element(&list.fields, item, channel, &place)?);
                }
                inputs.set_list(name, elements);
            }
            None => return Err(format!("unknown input `{name}`")),
        }
    }
    Ok(inputs)
}

fn read_element(
    fields: &[Field],
    node: &Node,
    channel: Channel,
    place: &str,
) -> Result<BTreeMap<String, Given>, String> {
    let Node::Map(entries) = node else {
        return Err(format!("{place}: expected fields"));
    };
    entries
        .iter()
        .map(|(name, node)| {
            let place = format!("{place}.{name}");
            let field = fields
                .iter()
                .find(|field| field.name == name)
                .ok_or_else(|| format!("unknown input `{place}`"))?;
            Ok((name.to_owned(), accept(field, node, channel, &place)?))
        })
        .collect()
}

fn accept(field: &Field, node: &Node, channel: Channel, place: &str) -> Result<Given, String> {
    field
        .accept(channel, scalar(node)?)
        .map_err(|error| format!("{place}: {error}"))
}

fn scalar(node: &Node) -> Result<&str, String> {
    match node {
        Node::Scalar(text) => Ok(text),
        Node::List(_) | Node::Map(_) => Err("expected a single value".to_owned()),
    }
}
