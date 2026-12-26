//! A checked ruleset.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use chrono::NaiveDate;
use fachverfahren_expr::{Expression, Value};

use crate::error::LoadError;
use crate::field_type::FieldType;
use crate::input::Input;
use crate::law_text::LawText;
use crate::source::{RuleKind, Source};
use crate::table::Table;
use crate::template::Segment;
use crate::{compile, self_test};

/// What a ruleset is and when it applies.
#[derive(Debug, Clone)]
pub struct Header {
    /// Stable identifier, the same for all versions.
    pub id: String,
    /// Official title.
    pub title: String,
    /// Short name for lists; the title without one.
    pub name: String,
    /// Questions citizens typically ask.
    pub examples: Vec<String>,
    /// Words that may mean this service as well as others that list them:
    /// `Betreuung`.
    pub shared_words: Vec<String>,
    /// Words that settle in such a case that this service is meant: `Kita`.
    pub own_words: Vec<String>,
    /// Words for matters people ask about here, but no service covers:
    /// `Reisepass`.
    pub not_covered: Vec<String>,
    /// What can be computed, in the words of citizens. The title alone does
    /// not tell a model which requests belong here.
    pub summary: Option<String>,
    /// Who enacted the rules.
    pub issuer: String,
    /// Day of the resolution.
    pub enacted: Option<NaiveDate>,
    /// First day on which this version applies.
    pub valid_from: NaiveDate,
    /// Last day on which this version applies.
    pub valid_to: Option<NaiveDate>,
    /// What this version replaces.
    pub replaces: Option<String>,
    /// Higher-ranking law the rules rest on.
    pub legal_basis: Vec<String>,
    /// Where the text of the rules is published.
    pub source: String,
}

/// A legal term.
#[derive(Debug, Clone)]
pub struct Term {
    /// The term.
    pub name: String,
    /// What it means and what it does not mean.
    pub description: String,
    /// Where it is defined.
    pub legal_ref: Option<String>,
    /// Other words for it.
    pub synonyms: Vec<String>,
}

/// A constant.
#[derive(Debug, Clone)]
pub struct Parameter {
    /// Its value.
    pub value: Value,
    /// Where it is found in the law.
    pub legal_ref: Option<String>,
}

/// What a rule yields.
#[derive(Debug, Clone)]
pub enum RuleType {
    /// A single value.
    Value(FieldType),
    /// The months of a year, for use with `for_each`, `count`, and `sum`.
    Months,
}

/// A rule: a condition or a calculation.
#[derive(Debug, Clone)]
pub struct Rule {
    /// The rule's name.
    pub name: String,
    /// Where it is found in the law.
    pub legal_ref: String,
    /// What it yields.
    pub result: RuleType,
    /// When it applies at all.
    pub kind: Option<RuleKind>,
    /// The list for whose elements it is evaluated.
    pub for_each: Option<String>,
    pub(crate) expression: Expression,
}

/// What an answer contains.
#[derive(Debug, Clone)]
pub struct Outputs {
    /// Rules that are the result.
    pub result: Vec<String>,
    /// Rules that are shown in addition.
    pub derived: Vec<String>,
    /// The wording of the answer.
    pub answer_template: Vec<AnswerText>,
}

/// A part of the answer.
#[derive(Debug, Clone)]
pub struct AnswerText {
    /// It is left out unless this is true.
    pub applies_when: Option<Expression>,
    /// The wording.
    pub segments: Vec<Segment>,
}

/// A sentence that explains the result.
#[derive(Debug, Clone)]
pub struct Step {
    /// Where the reason is found in the law.
    pub legal_ref: String,
    /// The list for whose elements it is said.
    pub for_each: Option<String>,
    /// It is said only if this is true.
    pub applies_when: Option<Expression>,
    /// Text and expressions in turn.
    pub(crate) text: Vec<StepPart>,
}

/// A piece of the sentence.
#[derive(Debug, Clone)]
pub(crate) enum StepPart {
    Text(String),
    Value(Expression),
}

/// When a deadline ends.
#[derive(Debug, Clone)]
pub enum DeadlineTime {
    /// A duration after a day of the case.
    AfterDay {
        /// The day.
        from: Expression,
        /// The duration.
        duration: Expression,
    },
    /// A duration after an event outside the case.
    AfterEvent {
        /// The event.
        event: String,
        /// The duration.
        duration: Expression,
    },
    /// The same day every year.
    Annual {
        /// 1 to 12.
        month: u32,
        /// 1 to 31.
        day: u32,
    },
}

/// A deadline.
#[derive(Debug, Clone)]
pub struct Deadline {
    /// The deadline's name.
    pub name: String,
    /// Where it is found in the law.
    pub legal_ref: String,
    /// The list for whose elements it applies.
    pub for_each: Option<String>,
    /// Applies only if this is true.
    pub applies_when: Option<Expression>,
    /// When it ends.
    pub time: DeadlineTime,
    /// Required form.
    pub form: Option<String>,
    /// Further remarks.
    pub note: Option<String>,
}

/// A question the law leaves open.
#[derive(Debug, Clone)]
pub struct OpenQuestion {
    /// Short identifier.
    pub id: String,
    /// Where the question arises.
    pub legal_ref: String,
    /// The question.
    pub question: String,
    /// The rules it concerns.
    pub affects: Vec<String>,
    /// The case touches the question only if this is true.
    pub applies_when: Option<Expression>,
    /// How this ruleset answers it; without, no result can be computed.
    pub assumption: Option<String>,
}

/// A checked ruleset whose own test cases pass.
#[derive(Debug, Clone)]
pub struct Ruleset {
    /// What the ruleset is and when it applies.
    pub header: Header,
    /// Legal terms.
    pub terms: Vec<Term>,
    /// Inputs in the order of the file.
    pub inputs: Vec<Input>,
    /// The wording of the law, if the ruleset comes with it.
    pub law: Option<LawText>,
    /// Constants.
    pub parameters: BTreeMap<String, Parameter>,
    /// Tables by name.
    pub tables: BTreeMap<String, Table>,
    /// Rules by name.
    pub rules: BTreeMap<String, Rule>,
    /// What an answer contains.
    pub outputs: Outputs,
    /// How a result comes about, in the order of the file.
    pub explanation: Vec<Step>,
    /// Deadlines in the order of the file.
    pub deadlines: Vec<Deadline>,
    /// Steps a human always decides.
    pub human_steps: Vec<String>,
    /// Questions the law leaves open.
    pub open_questions: Vec<OpenQuestion>,
    /// How many test cases the ruleset has passed.
    pub passed_tests: usize,
    pub(crate) version_date: Option<Expression>,
    /// When an optional input matters, by its name.
    pub(crate) relevance: BTreeMap<String, Expression>,
}

impl Ruleset {
    /// Reads, checks, and tests a ruleset file.
    ///
    /// # Errors
    ///
    /// Returns a [`LoadError`] that lists all defects found.
    pub fn load(path: &Path) -> Result<Self, LoadError> {
        let text = fs::read_to_string(path).map_err(|source| LoadError::Read {
            path: path.to_owned(),
            source,
        })?;
        let source: Source = yaml_serde::from_str(&text)?;
        let law = match &source.ruleset.text_file {
            // Anything but a plain name could lead out of the directory.
            Some(name) if Path::new(name).file_name() == Some(name.as_ref()) => {
                let path = path.with_file_name(name);
                let read = fs::read_to_string(&path);
                Some(read.map_err(|source| LoadError::Read { path, source })?)
            }
            Some(_) | None => None,
        };
        Self::build(&source, law.as_deref())
    }

    /// Checks and tests a ruleset given as YAML text. It cannot refer to a
    /// file with the wording of the law.
    ///
    /// # Errors
    ///
    /// Returns a [`LoadError`] that lists all defects found.
    pub fn parse(text: &str) -> Result<Self, LoadError> {
        Self::build(&yaml_serde::from_str(text)?, None)
    }

    fn build(source: &Source, law: Option<&str>) -> Result<Self, LoadError> {
        let mut ruleset = compile::compile(source, law).map_err(LoadError::Invalid)?;
        let failures = self_test::run(&ruleset, &source.tests);
        if !failures.is_empty() {
            return Err(LoadError::FailedTests(failures));
        }
        ruleset.passed_tests = source.tests.len();
        Ok(ruleset)
    }

    /// Identifier and version, e.g. `stadt.gebuehr@2026-01-01`.
    #[must_use]
    pub fn version(&self) -> String {
        format!("{}@{}", self.header.id, self.header.valid_from)
    }

    /// Whether this version applies on `day`.
    #[must_use]
    pub fn is_valid_on(&self, day: NaiveDate) -> bool {
        self.header.valid_from <= day && self.header.valid_to.is_none_or(|last| day <= last)
    }

    /// Whether the inputs of a case determine the version, not the day of the
    /// request.
    #[must_use]
    pub fn has_version_date(&self) -> bool {
        self.version_date.is_some()
    }

    /// The names the day that determines the version is computed from.
    #[must_use]
    pub fn version_inputs(&self) -> BTreeSet<String> {
        let expression = self.version_date.as_ref();
        expression.map(Expression::names).unwrap_or_default()
    }

    /// The input with this name.
    #[must_use]
    pub fn input(&self, name: &str) -> Option<&Input> {
        self.inputs.iter().find(|input| input.name() == name)
    }
}
