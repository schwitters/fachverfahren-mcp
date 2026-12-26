//! The YAML form of a ruleset, before any check of its meaning.
//!
//! Scalars are read as text, so that numbers never pass through floating point.

use std::collections::BTreeSet;
use std::fmt;
use std::marker::PhantomData;

use serde::de::value::MapAccessDeserializer;
use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};

/// A mapping in the order of the file; repeated keys are errors.
#[derive(Debug, Clone)]
pub(crate) struct Entries<T>(pub(crate) Vec<(String, T)>);

impl<T> Default for Entries<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T> Entries<T> {
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&str, &T)> {
        self.0.iter().map(|(key, value)| (key.as_str(), value))
    }

    pub(crate) fn get(&self, key: &str) -> Option<&T> {
        self.iter()
            .find(|(candidate, _)| *candidate == key)
            .map(|(_, value)| value)
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Entries<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct EntriesVisitor<T>(PhantomData<T>);

        impl<'de, T: Deserialize<'de>> Visitor<'de> for EntriesVisitor<T> {
            type Value = Entries<T>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a mapping")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut seen = BTreeSet::new();
                let mut entries = Vec::new();
                while let Some((key, value)) = map.next_entry::<String, T>()? {
                    if !seen.insert(key.clone()) {
                        return Err(de::Error::custom(format!("duplicate key {key:?}")));
                    }
                    entries.push((key, value));
                }
                Ok(Entries(entries))
            }
        }

        deserializer.deserialize_map(EntriesVisitor(PhantomData))
    }
}

/// A value whose shape is known only after its type: a scalar, list, or mapping.
#[derive(Debug, Clone)]
pub(crate) enum Node {
    Scalar(String),
    List(Vec<Node>),
    Map(Entries<Node>),
}

impl<'de> Deserialize<'de> for Node {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct NodeVisitor;

        impl<'de> Visitor<'de> for NodeVisitor {
            type Value = Node;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a value, a list, or a mapping")
            }

            fn visit_bool<E: de::Error>(self, value: bool) -> Result<Node, E> {
                Ok(Node::Scalar(value.to_string()))
            }

            fn visit_u64<E: de::Error>(self, value: u64) -> Result<Node, E> {
                Ok(Node::Scalar(value.to_string()))
            }

            fn visit_i64<E: de::Error>(self, value: i64) -> Result<Node, E> {
                Ok(Node::Scalar(value.to_string()))
            }

            fn visit_f64<E: de::Error>(self, _value: f64) -> Result<Node, E> {
                // The parser has already rounded the number to binary.
                Err(E::custom(
                    "write numbers with decimal places in quotes here, e.g. \"2.50\"",
                ))
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<Node, E> {
                Ok(Node::Scalar(value.to_owned()))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Node, A::Error> {
                let mut items = Vec::new();
                while let Some(item) = seq.next_element()? {
                    items.push(item);
                }
                Ok(Node::List(items))
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Node, A::Error> {
                Entries::deserialize(MapAccessDeserializer::new(map)).map(Node::Map)
            }
        }

        deserializer.deserialize_any(NodeVisitor)
    }
}

/// A type: a name, or a mapping with details.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TypeSpec {
    #[serde(rename = "type")]
    pub(crate) kind: String,
    pub(crate) unit: Option<String>,
    pub(crate) min: Option<String>,
    pub(crate) max: Option<String>,
    #[serde(default)]
    pub(crate) integer: bool,
    pub(crate) max_length: Option<String>,
    pub(crate) values: Option<Vec<String>>,
    pub(crate) match_text: Option<MatchTextSpec>,
    pub(crate) fields: Option<Entries<FieldSpec>>,
    pub(crate) of: Option<String>,
}

/// Where a type is written either as a name or as a [`TypeSpec`].
#[derive(Debug, Clone)]
pub(crate) struct TypeRef(pub(crate) TypeSpec);

impl<'de> Deserialize<'de> for TypeRef {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct TypeVisitor;

        impl<'de> Visitor<'de> for TypeVisitor {
            type Value = TypeRef;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("the name of a type or a mapping with `type`")
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<TypeRef, E> {
                Ok(TypeRef(TypeSpec {
                    kind: value.to_owned(),
                    ..TypeSpec::default()
                }))
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<TypeRef, A::Error> {
                TypeSpec::deserialize(MapAccessDeserializer::new(map)).map(TypeRef)
            }
        }

        deserializer.deserialize_any(TypeVisitor)
    }
}

/// A condition: an expression, or `all`, `any`, `not` around conditions.
#[derive(Debug, Clone)]
pub(crate) enum Condition {
    Expression(String),
    All(Vec<Condition>),
    Any(Vec<Condition>),
    Not(Box<Condition>),
}

impl<'de> Deserialize<'de> for Condition {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ConditionVisitor;

        impl<'de> Visitor<'de> for ConditionVisitor {
            type Value = Condition;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an expression or a mapping with `all`, `any`, or `not`")
            }

            fn visit_bool<E: de::Error>(self, value: bool) -> Result<Condition, E> {
                Ok(Condition::Expression(value.to_string()))
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<Condition, E> {
                Ok(Condition::Expression(value.to_owned()))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Condition, A::Error> {
                let missing = || de::Error::custom("expected `all`, `any`, or `not`");
                let key: String = map.next_key()?.ok_or_else(missing)?;
                let condition = match key.as_str() {
                    "all" => Condition::All(map.next_value()?),
                    "any" => Condition::Any(map.next_value()?),
                    "not" => Condition::Not(Box::new(map.next_value()?)),
                    _ => return Err(missing()),
                };
                if map.next_key::<String>()?.is_some() {
                    return Err(de::Error::custom("a condition has exactly one key"));
                }
                Ok(condition)
            }
        }

        deserializer.deserialize_any(ConditionVisitor)
    }
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MatchTextSpec {
    pub(crate) unmatched: String,
    /// What to offer a person, if not the first wording of each value.
    pub(crate) options: Option<Vec<String>>,
    /// The option for everything the values do not cover.
    pub(crate) other: Option<String>,
    pub(crate) synonyms: Entries<Vec<String>>,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FieldSpec {
    #[serde(rename = "type")]
    pub(crate) kind: TypeRef,
    pub(crate) unit: Option<String>,
    pub(crate) min: Option<String>,
    pub(crate) max: Option<String>,
    #[serde(default)]
    pub(crate) integer: bool,
    pub(crate) max_length: Option<String>,
    pub(crate) values: Option<Vec<String>>,
    pub(crate) of: Option<String>,
    pub(crate) origin: Option<Origin>,
    #[serde(default)]
    pub(crate) channel: Vec<Channel>,
    pub(crate) question: Option<String>,
    pub(crate) example: Option<String>,
    #[serde(default)]
    pub(crate) synonyms: Vec<String>,
    #[serde(default)]
    pub(crate) optional: bool,
    pub(crate) default: Option<String>,
    pub(crate) empty_means: Option<String>,
    pub(crate) relevant_when: Option<String>,
    pub(crate) item_label: Option<String>,
    pub(crate) from_text: Option<FromTextSpec>,
    pub(crate) from_model: Option<FromModelSpec>,
    pub(crate) identifies: Option<String>,
}

/// Which attribute of the semantic model holds the value.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FromModelSpec {
    pub(crate) attribute: String,
    pub(crate) note: Option<String>,
}

/// How the server finds an input in free text.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FromTextSpec {
    pub(crate) statement: String,
    #[serde(default)]
    pub(crate) cues: Vec<String>,
    #[serde(default)]
    pub(crate) unless: Vec<String>,
    #[serde(default)]
    pub(crate) several_wordings: bool,
}

/// Where the value of a field comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// It can be read from data.
    Register,
    /// A person at the authority establishes or judges it.
    Human,
}

/// Through which channel a field may be set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    /// The citizen, through the assistant.
    Citizen,
    /// The authority's staff.
    Caseworker,
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Source {
    pub(crate) language: String,
    #[serde(default)]
    pub(crate) uses: Vec<String>,
    pub(crate) ruleset: HeaderSpec,
    pub(crate) terms: Entries<TermSpec>,
    #[serde(default)]
    pub(crate) types: Entries<TypeSpec>,
    pub(crate) inputs: Entries<FieldSpec>,
    #[serde(default)]
    pub(crate) parameters: Entries<ParameterSpec>,
    #[serde(default)]
    pub(crate) tables: Entries<TableSpec>,
    pub(crate) rules: Entries<RuleSpec>,
    pub(crate) outputs: OutputSpec,
    #[serde(default)]
    pub(crate) explanation: Vec<StepSpec>,
    #[serde(default)]
    pub(crate) deadlines: Entries<DeadlineSpec>,
    pub(crate) human_decision: HumanDecisionSpec,
    #[serde(default)]
    pub(crate) open_questions: Vec<QuestionSpec>,
    pub(crate) tests: Vec<TestSpec>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HeaderSpec {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) name: Option<String>,
    pub(crate) summary: Option<String>,
    #[serde(default)]
    pub(crate) examples: Vec<String>,
    #[serde(default)]
    pub(crate) shared_words: Vec<String>,
    #[serde(default)]
    pub(crate) own_words: Vec<String>,
    #[serde(default)]
    pub(crate) not_covered: Vec<String>,
    pub(crate) issuer: String,
    pub(crate) enacted: Option<String>,
    pub(crate) valid_from: String,
    pub(crate) valid_to: Option<String>,
    pub(crate) version_date: Option<String>,
    pub(crate) replaces: Option<String>,
    pub(crate) legal_basis: Vec<String>,
    pub(crate) source: String,
    /// File with the wording of the law, in the directory of the ruleset.
    pub(crate) text_file: Option<String>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TermSpec {
    pub(crate) description: String,
    pub(crate) legal_ref: Option<String>,
    #[serde(default)]
    pub(crate) synonyms: Vec<String>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ParameterSpec {
    #[serde(rename = "type")]
    pub(crate) kind: TypeRef,
    pub(crate) value: String,
    pub(crate) legal_ref: Option<String>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TableSpec {
    pub(crate) legal_ref: String,
    pub(crate) result: TypeRef,
    pub(crate) axes: Vec<AxisSpec>,
    pub(crate) cells: Node,
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AxisSpec {
    pub(crate) name: String,
    #[serde(rename = "type")]
    pub(crate) kind: TypeRef,
    #[serde(rename = "match")]
    pub(crate) matching: Matching,
    pub(crate) keys: Option<Vec<String>>,
    pub(crate) bounds: Option<Vec<String>>,
    pub(crate) otherwise: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Matching {
    Exact,
    Range,
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RuleSpec {
    pub(crate) legal_ref: String,
    #[serde(rename = "type")]
    pub(crate) kind: TypeRef,
    #[serde(rename = "kind")]
    pub(crate) application: Option<RuleKind>,
    pub(crate) for_each: Option<String>,
    pub(crate) when: Option<Condition>,
    pub(crate) value: Option<String>,
}

/// When a rule applies at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleKind {
    /// Only if it was applied for.
    OnApplication,
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OutputSpec {
    pub(crate) result: Vec<String>,
    #[serde(default)]
    pub(crate) derived: Vec<String>,
    pub(crate) answer_template: AnswerSpec,
}

/// One text, or several of which each may depend on a condition.
#[derive(Debug, serde::Deserialize)]
#[serde(untagged)]
pub(crate) enum AnswerSpec {
    Text(String),
    Parts(Vec<AnswerPartSpec>),
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AnswerPartSpec {
    pub(crate) text: String,
    pub(crate) applies_when: Option<String>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StepSpec {
    pub(crate) text: String,
    pub(crate) legal_ref: String,
    pub(crate) for_each: Option<String>,
    pub(crate) applies_when: Option<String>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DeadlineSpec {
    pub(crate) legal_ref: String,
    pub(crate) for_each: Option<String>,
    pub(crate) applies_when: Option<String>,
    pub(crate) from: Option<String>,
    pub(crate) from_event: Option<String>,
    pub(crate) duration: Option<String>,
    pub(crate) annual: Option<String>,
    pub(crate) form: Option<String>,
    pub(crate) note: Option<String>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HumanDecisionSpec {
    pub(crate) fields: Vec<String>,
    #[serde(default)]
    pub(crate) steps: Vec<String>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct QuestionSpec {
    pub(crate) id: String,
    pub(crate) legal_ref: String,
    pub(crate) question: String,
    pub(crate) affects: Vec<String>,
    pub(crate) applies_when: Option<String>,
    pub(crate) assumption: Option<String>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TestSpec {
    pub(crate) id: String,
    #[serde(rename = "title")]
    pub(crate) _title: Option<String>,
    #[serde(rename = "note")]
    pub(crate) _note: Option<String>,
    pub(crate) channel: Option<Channel>,
    pub(crate) inputs: Entries<Node>,
    #[serde(rename = "as_of")]
    pub(crate) as_of: Option<String>,
    pub(crate) expected: Entries<Node>,
}
