//! What a calculation rests on although nobody entered it: optional inputs not
//! given, and inputs the server found in free text.
//!
//! The server never asks for optional inputs one by one, so without this list
//! a remark such as "the dog died in August" would be lost silently.

use std::collections::BTreeSet;

use fachverfahren_rules::{Channel, Evaluation, Field, FromText, Input, ListInput, Ruleset};
use serde_json::{Map, Value, json};

use crate::case_inputs::{CaseInputs, FieldPath, item_path};
use crate::drafting;
use crate::evaluator::restore;
use crate::field_value;
use crate::german;

/// Comes with a result as long as something was assumed.
const HINT: &str = "Zu den Feldern in not_given hat niemand etwas angegeben; die Berechnung \
geht jeweils von assumed aus. Hat die Person im Gespräch etwas gesagt, das davon abweicht, ist das \
Ergebnis falsch: Rufe dann sofort evaluate mit dieser case_id auf und trage es in inputs unter field \
nach. Sonst gib answer_text wieder.";

/// Shorter words are mostly articles and auxiliary verbs.
const MIN_WORD_LENGTH: usize = 5;

/// Longer words without a meaning of their own.
const COMMON_WORDS: [&str; 5] = ["keine", "keinen", "nicht", "einen", "liegt"];

/// The input an assumption is about.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Subject<'a> {
    Field(&'a Field),
    List(&'a ListInput),
}

impl<'a> Subject<'a> {
    pub(crate) fn name(self) -> &'a str {
        match self {
            Self::Field(field) => &field.name,
            Self::List(list) => &list.name,
        }
    }

    fn synonyms(self) -> &'a [String] {
        match self {
            Self::Field(field) => &field.question.synonyms,
            Self::List(list) => &list.question.synonyms,
        }
    }

    fn found_by(self) -> Option<&'a FromText> {
        match self {
            Self::Field(field) => field.from_text.as_ref(),
            Self::List(list) => list.from_text.as_ref(),
        }
    }

    /// What to consider about a value from a register.
    fn note(self) -> Option<&'a str> {
        match self {
            Self::Field(field) => field.from_model.as_ref()?.note.as_deref(),
            Self::List(_) => None,
        }
    }

    fn expected(self) -> String {
        let input = match self {
            Self::Field(field) => Input::Field(field.clone()),
            Self::List(list) => Input::List(list.clone()),
        };
        field_value::expected(&input, Channel::Citizen)
    }

    pub(crate) fn question(self, path: &str, prefix: &str) -> Value {
        match self {
            Self::Field(field) => {
                field_value::field_question(field, Channel::Citizen, path, prefix)
            }
            Self::List(list) => field_value::list_question(list),
        }
    }
}

/// Why something applies although nobody entered it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Basis {
    /// The server took it from what the person wrote.
    Understood,
    /// The server took it from a register.
    Found,
    /// It is an optional input nobody mentioned.
    NotGiven,
}

/// Something the person has to confirm.
#[derive(Debug)]
pub(crate) struct Assumption<'a> {
    path: String,
    subject: Subject<'a>,
    /// What applies, in words.
    statement: String,
    basis: Basis,
    /// What to consider before confirming it.
    note: Option<&'a str>,
    /// Names the list element, if there are several.
    prefix: String,
    /// How many elements the list has; 1 for a field outside of lists.
    siblings: usize,
}

impl<'a> Assumption<'a> {
    pub(crate) fn path(&self) -> &str {
        &self.path
    }

    pub(crate) fn subject(&self) -> Subject<'a> {
        self.subject
    }

    pub(crate) fn prefix(&self) -> &str {
        &self.prefix
    }

    /// What applies, in words.
    fn assumed(&self) -> &str {
        &self.statement
    }

    /// The same, with the list element it is about.
    pub(crate) fn label(&self) -> String {
        format!("{}{}", self.prefix, self.assumed())
    }

    /// What people may call it.
    pub(crate) fn words(&self) -> BTreeSet<String> {
        let mut words = telling_words(self.assumed());
        for synonym in self.subject.synonyms() {
            words.extend(telling_words(synonym));
        }
        words
    }

    pub(crate) fn for_the_model(&self) -> Value {
        json!({
            "field": self.path,
            "assumed": self.assumed(),
            "expected": self.subject.expected(),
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
pub(crate) fn sentences(assumed: &[Assumption<'_>], basis: Basis) -> Vec<String> {
    let mut sentences = Vec::new();
    for one in assumed.iter().filter(|one| one.basis == basis) {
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
            sentences.extend(one.note.map(str::to_owned));
        }
    }
    sentences
}

/// Adds the open optional inputs to a result.
pub(crate) fn add(answer: &mut Map<String, Value>, assumed: &[Assumption<'_>]) {
    // What was understood is an input like any other once it is confirmed.
    let open = || assumed.iter().filter(|one| one.basis == Basis::NotGiven);
    if open().count() == 0 || !drafting::is_computed(answer) {
        return;
    }
    // Said to the person as well: the draft must show what it rests on.
    let told = answer.get("answer_text").and_then(Value::as_str);
    let told = format!(
        "{} Angenommen ist dabei: {}",
        told.unwrap_or_default(),
        sentences(assumed, Basis::NotGiven).join(" ")
    );
    let listed: Vec<Value> = open().map(Assumption::for_the_model).collect();
    answer.insert("answer_text".to_owned(), json!(told));
    answer.insert("not_given".to_owned(), json!(listed));
    answer.insert("hint".to_owned(), json!(HINT));
}

/// Everything the person has to confirm before the first result.
pub(crate) fn find<'a>(ruleset: &'a Ruleset, inputs: &CaseInputs) -> Vec<Assumption<'a>> {
    let mut found = understood(ruleset, inputs);
    found.extend(not_given(ruleset, inputs));
    found
}

/// The inputs found in free text, in the order of the ruleset.
fn understood<'a>(ruleset: &'a Ruleset, inputs: &CaseInputs) -> Vec<Assumption<'a>> {
    let mut found: Vec<(usize, Assumption<'a>)> = Vec::new();
    for path in &inputs.understood {
        let (name, item) = match FieldPath::parse(path) {
            Some(FieldPath::Field(name)) => (name, None),
            Some(FieldPath::ItemField { list, index, field }) => (list, Some((index, field))),
            Some(FieldPath::Item { .. }) | None => continue,
        };
        let position = ruleset.inputs.iter().position(|input| input.name() == name);
        let subject = match (ruleset.input(&name), &item) {
            (Some(Input::Field(field)), None) => Some(Subject::Field(field)),
            (Some(Input::List(list)), None) => Some(Subject::List(list)),
            (Some(Input::List(list)), Some((_, field))) => {
                let field = list.fields.iter().find(|one| one.name == *field);
                field.map(Subject::Field)
            }
            (Some(Input::Field(_)), Some(_)) | (None, _) => None,
        };
        let siblings = inputs.list_length(&name).filter(|_| item.is_some());
        let prefix = match (ruleset.input(&name), &item) {
            (Some(Input::List(list)), Some((index, _))) => {
                prefix(list, *index, siblings.unwrap_or(1))
            }
            _ => String::new(),
        };
        if let (Some(position), Some(subject), Some(value)) =
            (position, subject, inputs.value(path))
        {
            let finding = inputs.found.get(path);
            let statement = match (finding, subject.found_by()) {
                (Some(finding), _) => finding.statement.clone(),
                (None, Some(from_text)) => from_text.statement(&german::plain(&value)),
                (None, None) => continue,
            };
            let note = subject.note().filter(|_| finding.is_some());
            let one = Assumption {
                path: path.clone(),
                subject,
                statement,
                basis: finding.map_or(Basis::Understood, |_| Basis::Found),
                note,
                prefix,
                siblings: siblings.unwrap_or(1),
            };
            found.push((position, one));
        }
    }
    found.sort_by_key(|(position, _)| *position);
    found.into_iter().map(|(_, one)| one).collect()
}

/// Names an element of a list, if there are several.
fn prefix(list: &ListInput, index: usize, siblings: usize) -> String {
    match &list.item_label {
        Some(label) if siblings > 1 => format!("{label} {}: ", index.saturating_add(1)),
        _ => String::new(),
    }
}

/// The optional inputs a citizen could have given but did not. Findings of
/// the staff are left out: nobody but them may think of those.
fn not_given<'a>(ruleset: &'a Ruleset, inputs: &CaseInputs) -> Vec<Assumption<'a>> {
    let assumption = |path: String, field: &'a Field, prefix: String, siblings| Assumption {
        path,
        subject: Subject::Field(field),
        statement: field.empty_means.clone().unwrap_or_default(),
        basis: Basis::NotGiven,
        note: None,
        prefix,
        siblings,
    };
    let is_open =
        |field: &Field| field.default.is_some() && field.channels.contains(&Channel::Citizen);
    let restored = restore(ruleset, inputs);
    let mut evaluation = Evaluation::new(ruleset, &restored);
    let mut found = Vec::new();
    for input in &ruleset.inputs {
        let list = match input {
            Input::Field(field) => {
                let is_given = inputs.fields.contains_key(&field.name);
                if is_open(field) && !is_given && evaluation.is_relevant(&field.name) {
                    found.push(assumption(field.name.clone(), field, String::new(), 1));
                }
                continue;
            }
            Input::List(list) => list,
        };
        let siblings = inputs.list_length(&list.name).unwrap_or_default();
        let items = inputs.lists.get(&list.name).into_iter().flatten();
        for (index, item) in items.enumerate() {
            let prefix = prefix(list, index, siblings);
            let open = list.fields.iter().filter(|field| is_open(field));
            for field in open.filter(|field| !item.contains_key(&field.name)) {
                let path = item_path(&list.name, index, &field.name);
                found.push(assumption(path, field, prefix.clone(), siblings));
            }
        }
    }
    found
}
