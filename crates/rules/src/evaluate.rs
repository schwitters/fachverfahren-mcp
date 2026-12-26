//! Evaluates a ruleset for the inputs of one case.
//!
//! Rules are evaluated on demand. An input is therefore asked for only if the
//! result really depends on it.

use std::collections::HashMap;
use std::mem;

use chrono::NaiveDate;
use fachverfahren_expr::{Context, Element, EvalError, ExprError, MissingInput, Value, dates};

use crate::explain::{Computed, Reason};
use crate::input::{Field, Given, Input, Inputs};
use crate::ruleset::{Rule, RuleType, Ruleset};
use crate::source::Channel;

/// The value of a rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleValue<T = Value> {
    /// A rule for the whole case.
    Single(T),
    /// A rule with `for_each`: one value per element.
    Each(Vec<T>),
}

/// Where the inputs behind a value came from.
#[derive(Debug, Clone, Copy, Default)]
struct Trace {
    given: bool,
    defaulted: bool,
}

impl Trace {
    fn merge(&mut self, other: Self) {
        self.given |= other.given;
        self.defaulted |= other.defaulted;
    }
}

/// What an evaluation led to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The person must answer this input first.
    InputsMissing(MissingInput),
    /// Staff must establish or classify this input.
    HumanDecides {
        /// The input.
        field: MissingInput,
        /// The person's wording, if it could not be classified.
        wording: Option<String>,
        /// Where the rule that needs the input is found in the law.
        legal_ref: Option<String>,
    },
    /// The law leaves a question open that this case touches.
    InterpretationOpen {
        /// The identifier of the question.
        question: String,
    },
    /// The result is known.
    Computed(Computed),
}

/// Evaluates rules for one case; every rule is computed at most once.
#[derive(Debug)]
pub struct Evaluation<'a> {
    pub(crate) ruleset: &'a Ruleset,
    inputs: &'a Inputs,
    /// Known values by rule and position of the element.
    values: HashMap<(&'a str, Option<usize>), (Value, Trace)>,
    /// The inputs behind the rule being evaluated.
    trace: Trace,
    /// Every table cell that was read, once.
    pub(crate) lookups: Vec<Reason>,
    /// The rules being evaluated, outermost first.
    active: Vec<&'a Rule>,
    /// The rule that needed the last missing input.
    stopped_in: Option<&'a Rule>,
}

impl<'a> Evaluation<'a> {
    /// Prepares the evaluation of a case.
    #[must_use]
    pub fn new(ruleset: &'a Ruleset, inputs: &'a Inputs) -> Self {
        Self {
            ruleset,
            inputs,
            values: HashMap::new(),
            trace: Trace::default(),
            lookups: Vec::new(),
            active: Vec::new(),
            stopped_in: None,
        }
    }

    /// Computes the result or determines what stands in its way.
    ///
    /// # Errors
    ///
    /// Returns an [`EvalError`] if a calculation fails, e.g. by overflow.
    pub fn outcome(&mut self) -> Result<Outcome, EvalError> {
        // Without it, nobody knows whether this version applies at all, even if
        // no rule needs the input.
        if let Some(expression) = &self.ruleset.version_date
            && let Err(EvalError::Missing(field)) = expression.evaluate_in(self, None)
        {
            return Ok(self.stopped_at(field));
        }
        // No answer to further questions could settle an open interpretation.
        if let Some(question) = self.unanswerable_question()? {
            return Ok(Outcome::InterpretationOpen { question });
        }
        match self.compute() {
            Ok(computed) => Ok(Outcome::Computed(computed)),
            Err(EvalError::Missing(field)) => Ok(self.stopped_at(field)),
            Err(error) => Err(error),
        }
    }

    /// The day that determines the version, or `None` if the ruleset does not
    /// say or the inputs for it are missing.
    ///
    /// # Errors
    ///
    /// Returns an [`EvalError`] if the calculation fails.
    pub fn version_date(&mut self) -> Result<Option<NaiveDate>, EvalError> {
        let Some(expression) = &self.ruleset.version_date else {
            return Ok(None);
        };
        match known(expression.evaluate_in(self, None))? {
            Some(Value::Date(day)) => Ok(Some(day)),
            _ => Ok(None),
        }
    }

    /// Whether an optional input can matter in this case. In doubt it can.
    pub fn is_relevant(&mut self, input: &str) -> bool {
        let ruleset = self.ruleset;
        let condition = ruleset.relevance.get(input);
        condition.is_none_or(|condition| {
            !matches!(condition.evaluate_in(self, None), Ok(Value::Bool(false)))
        })
    }

    /// The value of a rule, for all elements if it has `for_each`.
    ///
    /// # Errors
    ///
    /// Returns an [`EvalError`] if an input is missing, the rule does not
    /// exist, or the calculation fails.
    pub fn rule(&mut self, name: &str) -> Result<RuleValue, EvalError> {
        let ruleset = self.ruleset;
        let rule = ruleset.rules.get(name).ok_or_else(|| unknown(name))?;
        let Some(list) = &rule.for_each else {
            return self.rule_value(rule, None).map(RuleValue::Single);
        };
        (0..self.list_length(list)?)
            .map(|index| self.rule_value(rule, Some(index)))
            .collect::<Result<_, _>>()
            .map(RuleValue::Each)
    }

    /// The value of a rule for display, or `None` if an input is missing or
    /// the value is a date that follows only from defaults: such dates stand
    /// for "never" or "unlimited".
    pub(crate) fn shown_value(
        &mut self,
        rule: &'a Rule,
        index: Option<usize>,
    ) -> Result<Option<Value>, EvalError> {
        let value = known(self.rule_value(rule, index))?;
        let trace = self.values.get(&(rule.name.as_str(), index));
        let only_defaults = trace.is_some_and(|(_, trace)| trace.defaulted && !trace.given);
        Ok(value.filter(|value| !(only_defaults && matches!(value, Value::Date(_)))))
    }

    fn unanswerable_question(&mut self) -> Result<Option<String>, EvalError> {
        let ruleset = self.ruleset;
        for question in &ruleset.open_questions {
            if question.assumption.is_some() {
                continue;
            }
            let touched = match &question.applies_when {
                Some(condition) => {
                    known(condition.evaluate_in(self, None))? == Some(Value::Bool(true))
                }
                None => true,
            };
            if touched {
                return Ok(Some(question.id.clone()));
            }
        }
        Ok(None)
    }

    fn stopped_at(&self, field: MissingInput) -> Outcome {
        let legal_ref = self.stopped_in.map(|rule| rule.legal_ref.clone());
        if let Some(Given::Unclassified(wording)) = self.inputs.get(&field) {
            return Outcome::HumanDecides {
                wording: Some(wording.clone()),
                field,
                legal_ref,
            };
        }
        let channels = match (self.field(&field), self.ruleset.input(&field.name)) {
            (Some(definition), _) => definition.channels.as_slice(),
            (None, Some(Input::List(list))) => list.channels.as_slice(),
            (None, _) => &[],
        };
        if channels.contains(&Channel::Citizen) {
            Outcome::InputsMissing(field)
        } else {
            Outcome::HumanDecides {
                field,
                wording: None,
                legal_ref,
            }
        }
    }

    fn field(&self, input: &MissingInput) -> Option<&'a Field> {
        let list = input.element.as_ref().map(|element| element.list.as_str());
        match (self.ruleset.input(list.unwrap_or(&input.name))?, list) {
            (Input::Field(field), None) => Some(field),
            (Input::List(list), Some(_)) => {
                list.fields.iter().find(|field| field.name == input.name)
            }
            (Input::Field(_), Some(_)) | (Input::List(_), None) => None,
        }
    }

    fn rule_value(&mut self, rule: &'a Rule, index: Option<usize>) -> Result<Value, EvalError> {
        let key = (rule.name.as_str(), index);
        if let Some((value, trace)) = self.values.get(&key) {
            self.trace.merge(*trace);
            return Ok(value.clone());
        }
        let element = match (&rule.for_each, index) {
            (Some(list), Some(index)) => Some(Element {
                list: list.clone(),
                index,
            }),
            _ => None,
        };
        self.active.push(rule);
        let outer = mem::take(&mut self.trace);
        let value = rule.expression.evaluate_in(self, element);
        let trace = mem::replace(&mut self.trace, outer);
        self.trace.merge(trace);
        self.active.pop();
        let value = value?;
        self.values.insert(key, (value.clone(), trace));
        Ok(value)
    }

    fn missing(&mut self, element: Option<&Element>, name: &str) -> EvalError {
        self.stopped_in = self.active.last().copied();
        EvalError::Missing(MissingInput {
            element: element.cloned(),
            name: name.to_owned(),
        })
    }

    fn input_value(
        &mut self,
        field: &Field,
        element: Option<&Element>,
    ) -> Result<Value, EvalError> {
        match (self.inputs.find(element, &field.name), &field.default) {
            (Some(Given::Value(value)), _) => {
                self.trace.given = true;
                Ok(value.clone())
            }
            (None, Some(value)) => {
                self.trace.defaulted = true;
                Ok(value.clone())
            }
            (Some(Given::Unclassified(_)), _) | (None, None) => {
                Err(self.missing(element, &field.name))
            }
        }
    }

    /// `first` or `last` of a month in a computed list.
    fn month_field(&mut self, name: &str, element: &Element) -> Result<Value, EvalError> {
        let ruleset = self.ruleset;
        let rule = ruleset.rules.get(&element.list);
        let rule = rule.ok_or_else(|| unknown(name))?;
        let Value::Months(year) = self.rule_value(rule, None)? else {
            return Err(unknown(name));
        };
        let (first, last) = dates::month_of_year(year, element.index)?;
        Ok(Value::Date(if name == "first" { first } else { last }))
    }
}

impl Context for Evaluation<'_> {
    fn value(&mut self, name: &str, elements: &[Element]) -> Result<Value, EvalError> {
        let ruleset = self.ruleset;
        if let Some(rule) = ruleset.rules.get(name) {
            let index = rule.for_each.as_ref().and_then(|list| {
                let element = elements.iter().find(|element| element.list == *list);
                element.map(|element| element.index)
            });
            return self.rule_value(rule, index);
        }
        if let Some(parameter) = ruleset.parameters.get(name) {
            return Ok(parameter.value.clone());
        }
        if let Some(Input::Field(field)) = ruleset.input(name) {
            return self.input_value(field, None);
        }
        for element in elements {
            match ruleset.input(&element.list) {
                Some(Input::List(list)) => {
                    if let Some(field) = list.fields.iter().find(|field| field.name == name) {
                        return self.input_value(field, Some(element));
                    }
                }
                Some(Input::Field(_)) => {}
                None if matches!(name, "first" | "last") => {
                    return self.month_field(name, element);
                }
                None => {}
            }
        }
        Err(unknown(name))
    }

    fn list_length(&mut self, list: &str) -> Result<usize, EvalError> {
        let ruleset = self.ruleset;
        if let Some(rule) = ruleset.rules.get(list) {
            if !matches!(rule.result, RuleType::Months) {
                return Err(unknown(list));
            }
            // The year may depend on a missing input.
            self.rule_value(rule, None)?;
            return Ok(dates::MONTHS_IN_YEAR);
        }
        match self.inputs.list_length(list) {
            Some(length) => Ok(length),
            None => Err(self.missing(None, list)),
        }
    }

    fn is_set(&self, name: &str, elements: &[Element]) -> bool {
        self.inputs.find(None, name).is_some()
            || self.inputs.list_length(name).is_some()
            || elements
                .iter()
                .any(|element| self.inputs.find(Some(element), name).is_some())
    }

    fn lookup(&mut self, table: &str, keys: &[Value]) -> Result<Value, EvalError> {
        let found = self.ruleset.tables.get(table);
        let found = found.ok_or_else(|| unknown(table))?;
        let value = found.lookup(table, keys)?;
        let reason = Reason::Table {
            name: table.to_owned(),
            legal_ref: found.legal_ref.clone(),
            keys: keys.to_vec(),
            value: value.clone(),
        };
        if !self.lookups.contains(&reason) {
            self.lookups.push(reason);
        }
        Ok(value)
    }
}

/// Turns a missing input into `None`; other errors remain.
pub(crate) fn known(result: Result<Value, EvalError>) -> Result<Option<Value>, EvalError> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(EvalError::Missing(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Cannot occur for checked rulesets, whose names are all resolved.
fn unknown(name: &str) -> EvalError {
    EvalError::Expression(ExprError::UnknownName {
        name: name.to_owned(),
        position: 0,
    })
}
