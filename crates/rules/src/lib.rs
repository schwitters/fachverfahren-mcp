//! Loads, checks, and evaluates rulesets.
//!
//! A [`Ruleset`] exists only if its file is well-formed, all names and types
//! fit together, and all of its own test cases pass.

mod agreement;
mod catalog;
mod compile;
mod error;
mod evaluate;
mod explain;
mod field_type;
mod from_model;
mod from_text;
mod input;
mod law_text;
mod match_text;
mod ruleset;
mod scope;
mod self_test;
mod source;
mod table;
mod template;

pub use catalog::Catalog;
pub use error::{LoadError, Problem};
pub use evaluate::{Evaluation, Outcome, RuleValue};
pub use explain::{AnswerPart, Assumption, Computed, DueDate, DueTime, Explained, Reason};
pub use field_type::{EnumType, FieldType};
pub use from_model::FromModel;
pub use from_text::FromText;
pub use input::{Field, Given, Input, InputError, Inputs, ListInput, Question};
pub use law_text::{LawText, Passage, Section};
pub use match_text::{MatchText, comparable_text};
pub use ruleset::{
    AnswerText, Deadline, DeadlineTime, Header, OpenQuestion, Outputs, Parameter, Rule, RuleType,
    Ruleset, Step, Term,
};
pub use source::{Channel, Origin, RuleKind};
pub use table::Table;
pub use template::Segment;
