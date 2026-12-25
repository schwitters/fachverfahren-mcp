//! Evaluates a case in which some days are only roughly known.
//!
//! The case is computed for several days in each period. As long as they all
//! lead to the same outcome, nobody has to look up the exact day.

use chrono::NaiveDate;
use fachverfahren_expr::{Element, EvalError, MissingInput};
use fachverfahren_rules::{Evaluation, Given, Input, Inputs, Outcome, Ruleset};

use crate::case_inputs::CaseInputs;
use crate::evaluator::restore;
use crate::field_value;

/// Beyond this many combinations of days the person is asked right away.
const MAX_COMBINATIONS: usize = 1500;

/// What a case leads to.
#[derive(Debug)]
pub(crate) enum Verdict {
    /// The same for every day that can be meant.
    Settled(Outcome),
    /// It depends on this day, of which only the period is known.
    DependsOn(MissingInput),
}

/// A day that is only roughly known.
struct Rough {
    place: MissingInput,
    samples: Vec<NaiveDate>,
}

/// All roughly known days of a case, in the order of the ruleset.
fn rough(ruleset: &Ruleset, inputs: &CaseInputs) -> Vec<Rough> {
    let mut found = Vec::new();
    for input in &ruleset.inputs {
        // Days outside of lists are treated the same way.
        let (fields, items) = match input {
            Input::Field(field) => (std::slice::from_ref(field), vec![(None, &inputs.fields)]),
            Input::List(list) => {
                let items = inputs.lists.get(&list.name).into_iter().flatten();
                let element = |index| Element {
                    list: list.name.clone(),
                    index,
                };
                let items = items.enumerate();
                let items = items.map(|(index, item)| (Some(element(index)), item));
                (list.fields.as_slice(), items.collect())
            }
        };
        for (element, item) in items {
            for field in fields {
                let stored = item.get(&field.name);
                let period =
                    stored.and_then(|stored| field_value::stored_period(field, &stored.value));
                if let Some(period) = period {
                    found.push(Rough {
                        place: MissingInput {
                            element: element.clone(),
                            name: field.name.clone(),
                        },
                        samples: period.samples(),
                    });
                }
            }
        }
    }
    found
}

/// The first day of the case that is only roughly known.
pub(crate) fn first_rough(ruleset: &Ruleset, inputs: &CaseInputs) -> Option<MissingInput> {
    let rough = rough(ruleset, inputs);
    rough.into_iter().next().map(|one| one.place)
}

/// Evaluates the case for all days that can be meant.
pub(crate) fn evaluate(ruleset: &Ruleset, stored: &CaseInputs) -> Result<Verdict, EvalError> {
    let mut inputs = restore(ruleset, stored);
    let outcome = Evaluation::new(ruleset, &inputs).outcome()?;
    let rough = rough(ruleset, stored);
    // One period after the other first: this tells which day matters.
    for one in &rough {
        let mut common = Some(outcome.clone());
        for day in &one.samples {
            set(&mut inputs, one, *day);
            let other = Evaluation::new(ruleset, &inputs).outcome()?;
            common = common.and_then(|common| common.agree(&other));
            if common.is_none() {
                return Ok(Verdict::DependsOn(one.place.clone()));
            }
        }
        if let Some(first) = one.samples.first() {
            set(&mut inputs, one, *first);
        }
    }
    let widest = rough.iter().max_by_key(|one| one.samples.len());
    let count = rough.iter().try_fold(1_usize, |count, one| {
        count
            .checked_mul(one.samples.len())
            .filter(|count| *count <= MAX_COMBINATIONS)
    });
    let Some(widest) = widest else {
        return Ok(Verdict::Settled(outcome));
    };
    if count.is_none() {
        return Ok(Verdict::DependsOn(widest.place.clone()));
    }
    let common = combine(ruleset, &mut inputs, &rough, Some(outcome))?;
    Ok(common.map_or_else(
        || Verdict::DependsOn(widest.place.clone()),
        Verdict::Settled,
    ))
}

/// Goes through every combination of days until two outcomes differ.
fn combine(
    ruleset: &Ruleset,
    inputs: &mut Inputs,
    rough: &[Rough],
    mut common: Option<Outcome>,
) -> Result<Option<Outcome>, EvalError> {
    let Some((one, rest)) = rough.split_first() else {
        let outcome = Evaluation::new(ruleset, inputs).outcome()?;
        return Ok(common.and_then(|common| common.agree(&outcome)));
    };
    for day in &one.samples {
        set(inputs, one, *day);
        common = combine(ruleset, inputs, rest, common)?;
        if common.is_none() {
            break;
        }
    }
    Ok(common)
}

fn set(inputs: &mut Inputs, rough: &Rough, day: NaiveDate) {
    let value = Given::Value(fachverfahren_expr::Value::Date(day));
    inputs.replace(&rough.place, value);
}
