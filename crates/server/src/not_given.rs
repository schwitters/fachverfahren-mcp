//! Optional inputs nobody mentioned, and what the calculation assumes instead.
//!
//! The server never asks for them one by one, so without this list a remark
//! such as "the dog died in August" would be lost silently.

use std::collections::BTreeSet;

use fachverfahren_rules::{Channel, Field, Input, Ruleset};
use serde_json::{Map, Value, json};

use crate::case_inputs::{CaseInputs, item_path};
use crate::drafting;
use crate::field_value;

/// Comes with a result as long as something was assumed.
const HINT: &str = "Zu den Feldern in not_given hat niemand etwas angegeben; die Berechnung \
geht jeweils von assumed aus. Hat die Person im Gespräch etwas gesagt, das davon abweicht, ist das \
Ergebnis falsch: Rufe dann sofort evaluate mit dieser case_id auf und trage es in inputs unter field \
nach. Sonst gib answer_text wieder.";

/// Shorter words are mostly articles and auxiliary verbs.
const MIN_WORD_LENGTH: usize = 5;

/// Longer words without a meaning of their own.
const COMMON_WORDS: [&str; 5] = ["keine", "keinen", "nicht", "einen", "liegt"];

/// An optional input that was not given.
#[derive(Debug)]
pub(crate) struct NotGiven<'a> {
    path: String,
    field: &'a Field,
    /// Names the list element, if there are several.
    prefix: String,
    /// How many elements the list has; 1 for a field outside of lists.
    siblings: usize,
}

impl<'a> NotGiven<'a> {
    pub(crate) fn path(&self) -> &str {
        &self.path
    }

    pub(crate) fn field(&self) -> &'a Field {
        self.field
    }

    pub(crate) fn prefix(&self) -> &str {
        &self.prefix
    }

    /// What applies instead, in words.
    fn assumed(&self) -> &str {
        self.field.empty_means.as_deref().unwrap_or_default()
    }

    /// The same, with the list element it is about.
    pub(crate) fn label(&self) -> String {
        format!("{}{}", self.prefix, self.assumed())
    }

    /// What people may call it.
    pub(crate) fn words(&self) -> BTreeSet<String> {
        let mut words = telling_words(self.assumed());
        for synonym in &self.field.question.synonyms {
            words.extend(telling_words(synonym));
        }
        words
    }

    pub(crate) fn for_the_model(&self) -> Value {
        json!({
            "field": self.path,
            "assumed": self.assumed(),
            "expected": field_value::expected(&Input::Field(self.field.clone()), Channel::Citizen),
        })
    }
}

/// The words that tell sentences apart; short ones hardly ever do.
pub(crate) fn telling_words(text: &str) -> BTreeSet<String> {
    let words = text.split(|c: char| !c.is_alphanumeric());
    words
        .filter(|word| word.chars().count() >= MIN_WORD_LENGTH)
        .map(str::to_lowercase)
        .filter(|word| !COMMON_WORDS.contains(&word.as_str()))
        .collect()
}

/// The assumptions in words. What applies to all elements of a list is said
/// once.
pub(crate) fn sentences(assumed: &[NotGiven<'_>]) -> Vec<String> {
    let mut sentences = Vec::new();
    for one in assumed {
        let same = assumed
            .iter()
            .filter(|other| other.assumed() == one.assumed());
        let sentence = if same.count() == one.siblings {
            one.assumed().to_owned()
        } else {
            one.label()
        };
        if !sentences.contains(&sentence) {
            sentences.push(sentence);
        }
    }
    sentences
}

/// Adds the open optional inputs to a result.
pub(crate) fn add(answer: &mut Map<String, Value>, assumed: &[NotGiven<'_>]) {
    if assumed.is_empty() || !drafting::is_computed(answer) {
        return;
    }
    // Said to the person as well: the draft must show what it rests on.
    let told = answer.get("answer_text").and_then(Value::as_str);
    let told = format!(
        "{} Angenommen ist dabei: {}",
        told.unwrap_or_default(),
        sentences(assumed).join(" ")
    );
    let listed: Vec<Value> = assumed.iter().map(NotGiven::for_the_model).collect();
    answer.insert("answer_text".to_owned(), json!(told));
    answer.insert("not_given".to_owned(), json!(listed));
    answer.insert("hint".to_owned(), json!(HINT));
}

/// The optional inputs a citizen could have given but did not. Findings of
/// the staff are left out: nobody but them may think of those.
pub(crate) fn find<'a>(ruleset: &'a Ruleset, inputs: &CaseInputs) -> Vec<NotGiven<'a>> {
    let is_open =
        |field: &Field| field.default.is_some() && field.channels.contains(&Channel::Citizen);
    let mut found = Vec::new();
    for input in &ruleset.inputs {
        let list = match input {
            Input::Field(field) => {
                if is_open(field) && !inputs.fields.contains_key(&field.name) {
                    found.push(NotGiven {
                        path: field.name.clone(),
                        field,
                        prefix: String::new(),
                        siblings: 1,
                    });
                }
                continue;
            }
            Input::List(list) => list,
        };
        let siblings = inputs.list_length(&list.name).unwrap_or_default();
        let items = inputs.lists.get(&list.name).into_iter().flatten();
        for (index, item) in items.enumerate() {
            let prefix = match &list.item_label {
                Some(label) if siblings > 1 => format!("{label} {}: ", index.saturating_add(1)),
                _ => String::new(),
            };
            let open = list.fields.iter().filter(|field| is_open(field));
            for field in open.filter(|field| !item.contains_key(&field.name)) {
                found.push(NotGiven {
                    path: item_path(&list.name, index, &field.name),
                    field,
                    prefix: prefix.clone(),
                    siblings,
                });
            }
        }
    }
    found
}
