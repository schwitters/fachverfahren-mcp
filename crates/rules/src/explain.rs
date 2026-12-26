//! Everything an answer says besides the bare result.

use chrono::NaiveDate;
use fachverfahren_expr::{Element, EvalError, ExprError, Value, dates};
use rust_decimal::prelude::ToPrimitive;

use crate::evaluate::{Evaluation, RuleValue, known};
use crate::ruleset::{AnswerText, Deadline, DeadlineTime, Rule, Step, StepPart};
use crate::template::Segment;

/// A complete result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Computed {
    /// The rules from `outputs.result` with their values.
    pub result: Vec<(String, RuleValue)>,
    /// The rules from `outputs.derived`. A value is `None` if an input for it
    /// is missing or if it is a date that follows only from defaults.
    pub derived: Vec<(String, RuleValue<Option<Value>>)>,
    /// What the result rests on.
    pub reasoning: Vec<Reason>,
    /// How this ruleset answers the open questions the case touches.
    pub assumptions: Vec<Assumption>,
    /// Deadlines that apply to the case.
    pub deadlines: Vec<DueDate>,
    /// The answer template with its values.
    pub answer: Vec<AnswerPart>,
    /// How the result comes about, step by step.
    pub explanation: Vec<Explained>,
}

/// A step of the explanation that applies to the case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Explained {
    /// The list element it is about.
    pub element: Option<Element>,
    /// Where the reason is found in the law.
    pub legal_ref: String,
    /// The sentence with its values.
    pub text: Vec<AnswerPart>,
}

/// One step on which a result rests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    /// The value of a rule.
    Rule {
        /// The rule.
        name: String,
        /// The list element it was evaluated for.
        element: Option<Element>,
        /// Where the rule is found in the law.
        legal_ref: String,
        /// Its value.
        value: Value,
    },
    /// A cell of a table.
    Table {
        /// The table.
        name: String,
        /// Where the table is found in the law.
        legal_ref: String,
        /// One key per axis.
        keys: Vec<Value>,
        /// The cell.
        value: Value,
    },
}

/// The ruleset's answer to a question the law leaves open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assumption {
    /// The identifier of the question.
    pub question: String,
    /// The answer.
    pub assumption: String,
}

/// When a deadline ends in this case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DueTime {
    /// On a known day.
    Day(NaiveDate),
    /// Some time after an event outside the case.
    AfterEvent {
        /// The event.
        event: String,
        /// The time after it, in days, months, or years.
        duration: Value,
    },
    /// On the same day every year.
    Annual {
        /// 1 to 12.
        month: u32,
        /// 1 to 31.
        day: u32,
    },
}

/// A deadline that applies to the case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueDate {
    /// The deadline's name.
    pub name: String,
    /// The list element it applies to.
    pub element: Option<Element>,
    /// Where it is found in the law.
    pub legal_ref: String,
    /// When it ends.
    pub time: DueTime,
    /// Required form.
    pub form: Option<String>,
    /// Further remarks.
    pub note: Option<String>,
}

/// A piece of the answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnswerPart {
    /// Fixed text.
    Text(String),
    /// A value to be rendered.
    Value(Value),
    /// Some day in this period; which one makes no difference.
    Days(NaiveDate, NaiveDate),
}

impl<'a> Evaluation<'a> {
    /// Fails with [`EvalError::Missing`] only for inputs that the result or
    /// the answer itself needs; everything else is left out instead.
    pub(crate) fn compute(&mut self) -> Result<Computed, EvalError> {
        let outputs = &self.ruleset.outputs;
        let mut result = Vec::new();
        for name in &outputs.result {
            result.push((name.clone(), self.rule(name)?));
        }
        let answer = self.answer(&outputs.answer_template)?;
        let mut derived = Vec::new();
        for name in &outputs.derived {
            if let Some(rule) = self.ruleset.rules.get(name) {
                derived.push((name.clone(), self.derived(rule)?));
            }
        }
        let assumptions = self.assumptions()?;
        let mut deadlines = Vec::new();
        for deadline in &self.ruleset.deadlines {
            self.due_dates(deadline, &mut deadlines)?;
        }
        // Lookups made only for the explanation are no reasons.
        let reasoning = self.reasoning(&result, &derived);
        let mut explanation = Vec::new();
        let steps = &self.ruleset.explanation;
        for steps in steps.chunk_by(|one, next| one.for_each == next.for_each) {
            let mut part = Vec::new();
            for step in steps {
                self.explain(step, &mut part)?;
            }
            // All about the first element, then all about the second.
            part.sort_by_key(|one| one.element.as_ref().map(|element| element.index));
            explanation.append(&mut part);
        }
        Ok(Computed {
            reasoning,
            result,
            derived,
            assumptions,
            deadlines,
            answer,
            explanation,
        })
    }

    fn answer(&mut self, template: &[AnswerText]) -> Result<Vec<AnswerPart>, EvalError> {
        use fachverfahren_expr::Context;
        let mut answer = Vec::new();
        for part in template {
            if let Some(condition) = &part.applies_when
                && condition.evaluate_in(self, None)? != Value::Bool(true)
            {
                continue;
            }
            if !answer.is_empty() {
                answer.push(AnswerPart::Text(" ".to_owned()));
            }
            for segment in &part.segments {
                answer.push(match segment {
                    Segment::Text(text) => AnswerPart::Text(text.clone()),
                    Segment::Placeholder(name) => AnswerPart::Value(self.value(name, &[])?),
                });
            }
        }
        Ok(answer)
    }

    /// The positions a rule or deadline applies to: one per list element, or
    /// a single `None` without a list. Empty if the list is not known.
    fn positions(&mut self, list: Option<&str>) -> Result<Vec<Option<usize>>, EvalError> {
        use fachverfahren_expr::Context;
        let Some(list) = list else {
            return Ok(vec![None]);
        };
        match self.list_length(list) {
            Ok(length) => Ok((0..length).map(Some).collect()),
            Err(EvalError::Missing(_)) => Ok(Vec::new()),
            Err(error) => Err(error),
        }
    }

    fn derived(&mut self, rule: &'a Rule) -> Result<RuleValue<Option<Value>>, EvalError> {
        if rule.for_each.is_none() {
            return self.shown_value(rule, None).map(RuleValue::Single);
        }
        self.positions(rule.for_each.as_deref())?
            .into_iter()
            .map(|index| self.shown_value(rule, index))
            .collect::<Result<_, _>>()
            .map(RuleValue::Each)
    }

    /// The tables used, then all outputs, from the details to the result.
    fn reasoning(
        &self,
        result: &[(String, RuleValue)],
        derived: &[(String, RuleValue<Option<Value>>)],
    ) -> Vec<Reason> {
        let mut reasons = self.lookups.clone();
        for (name, value) in derived {
            match value {
                RuleValue::Single(value) => reasons.extend(self.reason(name, None, value.as_ref())),
                RuleValue::Each(values) => {
                    for (index, value) in values.iter().enumerate() {
                        reasons.extend(self.reason(name, Some(index), value.as_ref()));
                    }
                }
            }
        }
        for (name, value) in result {
            match value {
                RuleValue::Single(value) => reasons.extend(self.reason(name, None, Some(value))),
                RuleValue::Each(values) => {
                    for (index, value) in values.iter().enumerate() {
                        reasons.extend(self.reason(name, Some(index), Some(value)));
                    }
                }
            }
        }
        reasons
    }

    fn reason(&self, name: &str, index: Option<usize>, value: Option<&Value>) -> Option<Reason> {
        let rule = self.ruleset.rules.get(name)?;
        Some(Reason::Rule {
            name: name.to_owned(),
            element: element(rule.for_each.as_deref(), index),
            legal_ref: rule.legal_ref.clone(),
            value: value?.clone(),
        })
    }

    fn assumptions(&mut self) -> Result<Vec<Assumption>, EvalError> {
        let mut assumptions = Vec::new();
        for question in &self.ruleset.open_questions {
            let Some(assumption) = &question.assumption else {
                continue;
            };
            let touched = match &question.applies_when {
                Some(condition) => {
                    known(condition.evaluate_in(self, None))? == Some(Value::Bool(true))
                }
                None => true,
            };
            if touched {
                assumptions.push(Assumption {
                    question: question.id.clone(),
                    assumption: assumption.clone(),
                });
            }
        }
        Ok(assumptions)
    }

    /// Says a step for each element it applies to. What a missing input would
    /// be needed for is left out.
    fn explain(&mut self, step: &'a Step, explained: &mut Vec<Explained>) -> Result<(), EvalError> {
        'elements: for index in self.positions(step.for_each.as_deref())? {
            let element = element(step.for_each.as_deref(), index);
            if let Some(condition) = &step.applies_when
                && known(condition.evaluate_in(self, element.clone()))? != Some(Value::Bool(true))
            {
                continue;
            }
            let mut text = Vec::new();
            for part in &step.text {
                text.push(match part {
                    StepPart::Text(text) => AnswerPart::Text(text.clone()),
                    StepPart::Value(value) => {
                        match known(value.evaluate_in(self, element.clone()))? {
                            Some(value) => AnswerPart::Value(value),
                            None => continue 'elements,
                        }
                    }
                });
            }
            explained.push(Explained {
                element,
                legal_ref: step.legal_ref.clone(),
                text,
            });
        }
        Ok(())
    }

    fn due_dates(
        &mut self,
        deadline: &'a Deadline,
        due: &mut Vec<DueDate>,
    ) -> Result<(), EvalError> {
        for index in self.positions(deadline.for_each.as_deref())? {
            let element = element(deadline.for_each.as_deref(), index);
            if let Some(condition) = &deadline.applies_when
                && known(condition.evaluate_in(self, element.clone()))? != Some(Value::Bool(true))
            {
                continue;
            }
            let Some(time) = self.due_time(&deadline.time, element.as_ref())? else {
                continue;
            };
            due.push(DueDate {
                name: deadline.name.clone(),
                element,
                legal_ref: deadline.legal_ref.clone(),
                time,
                form: deadline.form.clone(),
                note: deadline.note.clone(),
            });
        }
        Ok(())
    }

    fn due_time(
        &mut self,
        time: &DeadlineTime,
        element: Option<&Element>,
    ) -> Result<Option<DueTime>, EvalError> {
        match time {
            DeadlineTime::AfterDay { from, duration } => {
                let start = known(from.evaluate_in(self, element.cloned()))?;
                let duration = known(duration.evaluate_in(self, None))?;
                let (Some(Value::Date(start)), Some(duration)) = (start, duration) else {
                    return Ok(None);
                };
                Ok(Some(DueTime::Day(add(start, &duration)?)))
            }
            DeadlineTime::AfterEvent { event, duration } => {
                let duration = known(duration.evaluate_in(self, None))?;
                Ok(duration.map(|duration| DueTime::AfterEvent {
                    event: event.clone(),
                    duration,
                }))
            }
            DeadlineTime::Annual { month, day } => Ok(Some(DueTime::Annual {
                month: *month,
                day: *day,
            })),
        }
    }
}

fn element(list: Option<&str>, index: Option<usize>) -> Option<Element> {
    Some(Element {
        list: list?.to_owned(),
        index: index?,
    })
}

fn add(start: NaiveDate, duration: &Value) -> Result<NaiveDate, ExprError> {
    let not_whole = || ExprError::NotAWholeNumber {
        found: "duration".to_owned(),
    };
    let Value::Quantity(number, unit) = duration else {
        return Err(not_whole());
    };
    let amount = number.to_i32().filter(|_| number.fract().is_zero());
    let (Some(amount), Some(unit)) = (amount, unit.as_date_unit()) else {
        return Err(not_whole());
    };
    dates::add(start, amount, unit)
}
