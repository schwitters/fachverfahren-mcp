//! Inputs a ruleset declares, and the values given for them.

use std::collections::BTreeMap;

use fachverfahren_expr::{Element, MissingInput, Value};

use crate::error::Problems;
use crate::field_type::{FieldType, Resolved, TypeResolver};
use crate::from_model::FromModel;
use crate::from_text::FromText;
use crate::source::{Channel, FieldSpec, Origin, TypeSpec};

/// How a person is asked for an input.
#[derive(Debug, Clone, Default)]
pub struct Question {
    /// The question; present for every input of the channel `citizen`.
    pub text: Option<String>,
    /// An example of an answer.
    pub example: Option<String>,
    /// Other words for the input.
    pub synonyms: Vec<String>,
}

/// An input with a single value.
#[derive(Debug, Clone)]
pub struct Field {
    /// The name in expressions.
    pub name: String,
    /// The accepted values.
    pub kind: FieldType,
    /// Where the value comes from.
    pub origin: Origin,
    /// Who may set the value.
    pub channels: Vec<Channel>,
    /// How a person is asked.
    pub question: Question,
    /// The value that applies if nothing is given; only for optional inputs.
    pub default: Option<Value>,
    /// What it means if nothing is given.
    pub empty_means: Option<String>,
    /// How it is found in free text, if at all.
    pub from_text: Option<FromText>,
    /// Where a register holds it, if any does.
    pub from_model: Option<FromModel>,
    /// The kind of object of the semantic model this text tells apart.
    pub identifies: Option<String>,
}

/// An input that is a list of objects.
#[derive(Debug, Clone)]
pub struct ListInput {
    /// The name in expressions.
    pub name: String,
    /// The fields of every element.
    pub fields: Vec<Field>,
    /// Names a single element in questions.
    pub item_label: Option<String>,
    /// Who may set the number of elements.
    pub channels: Vec<Channel>,
    /// How a person is asked for the number of elements.
    pub question: Question,
    /// How that number is found in free text, if at all.
    pub from_text: Option<FromText>,
}

/// An input of a ruleset.
#[derive(Debug, Clone)]
pub enum Input {
    /// A single value.
    Field(Field),
    /// A list of objects.
    List(ListInput),
}

impl Input {
    /// The name in expressions.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Field(field) => &field.name,
            Self::List(list) => &list.name,
        }
    }

    pub(crate) fn compile(
        name: &str,
        spec: &FieldSpec,
        types: &TypeResolver<'_>,
        location: &str,
        problems: &mut Problems,
    ) -> Option<Self> {
        match types.resolve(&field_type_spec(spec), location, problems)? {
            Resolved::Value(kind) => {
                Field::compile(name, spec, kind, location, problems).map(Self::Field)
            }
            Resolved::Object => {
                problems.add(location, "an input is a single value or an `object_list`");
                None
            }
            Resolved::List(item_type) => {
                for (key, present) in [
                    ("optional", spec.optional),
                    ("default", spec.default.is_some()),
                    ("empty_means", spec.empty_means.is_some()),
                    ("relevant_when", spec.relevant_when.is_some()),
                    ("origin", spec.origin.is_some()),
                ] {
                    if present {
                        problems.add(location, format!("a list takes no `{key}`"));
                    }
                }
                let fields = types.object(&item_type, location, problems)?;
                let compiled = fields
                    .iter()
                    .filter_map(|(field, spec)| {
                        let place = format!("types.{item_type}.fields.{field}");
                        if spec.relevant_when.is_some() {
                            problems.add(&place, "takes no `relevant_when`");
                        }
                        let kind = types.value(&field_type_spec(spec), &place, problems)?;
                        Field::compile(field, spec, kind, &place, problems)
                    })
                    .collect();
                check_question(spec, location, problems);
                if let Some(example) = &spec.example
                    && example.parse::<usize>().is_err()
                {
                    problems.add(location, "`example` must be a number of elements");
                }
                Some(Self::List(ListInput {
                    name: name.to_owned(),
                    fields: compiled,
                    item_label: spec.item_label.clone(),
                    channels: spec.channel.clone(),
                    question: question(spec),
                    from_text: FromText::compile(spec, None, location, problems),
                }))
            }
        }
    }
}

/// The type of a field, whose details may stand beside its `type`.
fn field_type_spec(spec: &FieldSpec) -> TypeSpec {
    let mut kind = spec.kind.0.clone();
    kind.unit = spec.unit.clone().or(kind.unit);
    kind.min = spec.min.clone().or(kind.min);
    kind.max = spec.max.clone().or(kind.max);
    kind.integer |= spec.integer;
    kind.max_length = spec.max_length.clone().or(kind.max_length);
    kind.values = spec.values.clone().or(kind.values);
    kind.of = spec.of.clone().or(kind.of);
    kind
}

fn question(spec: &FieldSpec) -> Question {
    Question {
        text: spec.question.as_deref().map(|text| text.trim().to_owned()),
        example: spec.example.clone(),
        synonyms: spec.synonyms.clone(),
    }
}

fn check_question(spec: &FieldSpec, location: &str, problems: &mut Problems) {
    if spec.channel.is_empty() {
        problems.add(location, "needs `channel`");
    }
    if !spec.channel.contains(&Channel::Citizen) {
        return;
    }
    for (key, missing) in [
        ("question", spec.question.is_none()),
        ("example", spec.example.is_none()),
        ("synonyms", spec.synonyms.is_empty()),
    ] {
        if missing {
            problems.add(location, format!("the channel `citizen` needs `{key}`"));
        }
    }
}

impl Field {
    fn compile(
        name: &str,
        spec: &FieldSpec,
        kind: FieldType,
        location: &str,
        problems: &mut Problems,
    ) -> Option<Self> {
        check_question(spec, location, problems);
        if spec.item_label.is_some() {
            problems.add(location, "only a list takes `item_label`");
        }
        let Some(origin) = spec.origin else {
            problems.add(location, "needs `origin`");
            return None;
        };
        if origin == Origin::Human && spec.channel.contains(&Channel::Citizen) {
            problems.add(location, "`origin: human` excludes the channel `citizen`");
        }
        if spec.optional != spec.default.is_some() || spec.optional != spec.empty_means.is_some() {
            problems.add(
                location,
                "`optional: true`, `default`, and `empty_means` belong together",
            );
        }
        let default = match &spec.default {
            Some(text) => Some(problems.check(&format!("{location}.default"), kind.parse(text))?),
            None => None,
        };
        let from_text = FromText::compile(spec, Some(&kind), location, problems);
        let field = Self {
            name: name.to_owned(),
            kind,
            origin,
            channels: spec.channel.clone(),
            question: question(spec),
            default,
            empty_means: spec.empty_means.clone(),
            from_text,
            from_model: FromModel::compile(spec, location, problems),
            identifies: spec.identifies.clone(),
        };
        if let (Some(example), Some(channel)) = (&spec.example, spec.channel.first()) {
            let place = format!("{location}.example");
            // A citizen's example must work the way a citizen would send it.
            let channel = if spec.channel.contains(&Channel::Citizen) {
                Channel::Citizen
            } else {
                *channel
            };
            if let Some(Given::Unclassified(_)) =
                problems.check(&place, field.accept(channel, example))
            {
                problems.add(&place, "is not among the wordings of `match_text`");
            }
        }
        Some(field)
    }

    /// Reads a value sent through `channel`.
    ///
    /// # Errors
    ///
    /// Returns an [`InputError`] if the channel may not set this input or the
    /// value does not fit its type.
    pub fn accept(&self, channel: Channel, text: &str) -> Result<Given, InputError> {
        if !self.channels.contains(&channel) {
            return Err(InputError::NotAllowed);
        }
        if channel == Channel::Citizen
            && let FieldType::Enum(enumeration) = &self.kind
            && let Some(match_text) = &enumeration.match_text
        {
            return Ok(match match_text.find(text) {
                Some(value) => Given::Value(Value::Text(value.to_owned())),
                None => Given::Unclassified(text.to_owned()),
            });
        }
        self.kind
            .parse(text)
            .map(Given::Value)
            .map_err(InputError::Invalid)
    }
}

/// Why a value was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InputError {
    /// The channel may not set this input.
    #[error("this channel may not set the input")]
    NotAllowed,
    /// The value does not fit the type.
    #[error("{0}")]
    Invalid(String),
}

/// What was given for an input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Given {
    /// A usable value.
    Value(Value),
    /// A wording the ruleset does not map to a value; a human must do it.
    Unclassified(String),
}

/// All values given for a case.
#[derive(Debug, Clone, Default)]
pub struct Inputs {
    fields: BTreeMap<String, Given>,
    lists: BTreeMap<String, Vec<BTreeMap<String, Given>>>,
}

impl Inputs {
    /// Sets an input with a single value.
    pub fn set(&mut self, name: &str, given: Given) {
        self.fields.insert(name.to_owned(), given);
    }

    /// Replaces a list; each element holds the fields given for it.
    pub fn set_list(&mut self, name: &str, elements: Vec<BTreeMap<String, Given>>) {
        self.lists.insert(name.to_owned(), elements);
    }

    /// Puts another value in place of one that was given.
    pub fn replace(&mut self, input: &MissingInput, given: Given) {
        let fields = match &input.element {
            Some(element) => self
                .lists
                .get_mut(&element.list)
                .and_then(|items| items.get_mut(element.index)),
            None => Some(&mut self.fields),
        };
        if let Some(value) = fields.and_then(|fields| fields.get_mut(&input.name)) {
            *value = given;
        }
    }

    /// What was given for an input, or `None`.
    #[must_use]
    pub fn get(&self, input: &MissingInput) -> Option<&Given> {
        self.find(input.element.as_ref(), &input.name)
    }

    pub(crate) fn find(&self, element: Option<&Element>, name: &str) -> Option<&Given> {
        match element {
            Some(element) => self.lists.get(&element.list)?.get(element.index)?.get(name),
            None => self.fields.get(name),
        }
    }

    /// The number of elements of a list, or `None` if it was not given.
    #[must_use]
    pub fn list_length(&self, list: &str) -> Option<usize> {
        self.lists.get(list).map(Vec::len)
    }
}
