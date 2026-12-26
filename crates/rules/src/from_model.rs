//! Inputs whose values the server can look up in a register.
//!
//! A ruleset names an attribute of the semantic model, never a register. Which
//! one knows the attribute is up to the server; without any it asks a person.

use crate::error::Problems;
use crate::field_type::FieldType;
use crate::input::Input;
use crate::source::{Channel, FieldSpec, FromModelSpec};

/// The attribute that holds the value of an input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FromModel {
    /// A kind of object in the semantic model, e.g. `Grundstueck`.
    pub object: String,
    /// One of its attributes, e.g. `flaeche`.
    pub attribute: String,
    /// What the person should consider before confirming the value.
    pub note: Option<String>,
}

impl FromModel {
    pub(crate) fn compile(
        spec: &FieldSpec,
        location: &str,
        problems: &mut Problems,
    ) -> Option<Self> {
        let FromModelSpec { attribute, note } = spec.from_model.as_ref()?;
        let place = format!("{location}.from_model");
        if !spec.channel.contains(&Channel::Citizen) {
            problems.add(&place, "is only for the channel `citizen`");
        }
        let Some((object, attribute)) = attribute.split_once('.') else {
            problems.add(&place, "`attribute` must look like `Object.attribute`");
            return None;
        };
        Some(Self {
            object: object.to_owned(),
            attribute: attribute.to_owned(),
            note: note.as_deref().map(|note| note.trim().to_owned()),
        })
    }
}

/// Every object needs exactly one input that tells which one is meant.
pub(crate) fn check(inputs: &[Input], problems: &mut Problems) {
    let fields = || {
        inputs.iter().filter_map(|input| match input {
            Input::Field(field) => Some(field),
            Input::List(_) => None,
        })
    };
    for input in inputs {
        let Input::List(list) = input else { continue };
        for field in &list.fields {
            if field.from_model.is_some() || field.identifies.is_some() {
                let place = format!("inputs.{}.{}", list.name, field.name);
                problems.add(place, "a list takes no `from_model` or `identifies`");
            }
        }
    }
    for field in fields() {
        if let Some(from_model) = &field.from_model {
            let object = &from_model.object;
            let identifying = fields().filter(|one| one.identifies.as_ref() == Some(object));
            if identifying.count() != 1 {
                problems.add(
                    format!("inputs.{}.from_model", field.name),
                    format!("exactly one input needs `identifies: {object}`"),
                );
            }
        }
        if let Some(object) = &field.identifies {
            let place = format!("inputs.{}.identifies", field.name);
            let is_text = matches!(field.kind, FieldType::Text { .. });
            if !is_text || !field.channels.contains(&Channel::Citizen) || field.default.is_some() {
                problems.add(
                    &place,
                    "is only for a required text of the channel `citizen`",
                );
            }
            let is_used = |one: &FromModel| one.object == *object;
            if !fields().any(|one| one.from_model.as_ref().is_some_and(is_used)) {
                problems.add(&place, format!("no input is taken from `{object}`"));
            }
        }
    }
}
