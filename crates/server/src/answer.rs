//! Turns outcomes into the answers the model relays.

use fachverfahren_expr::{Element, MissingInput, Value as ExprValue};
use fachverfahren_rules::{
    AnswerPart, Channel, Computed, DueDate, DueTime, Field, Input, ListInput, Outcome, Reason,
    RuleValue, Ruleset,
};
use serde_json::{Map, Value, json};

use crate::field_value::{field_question, list_question, plain};
use crate::german;
use crate::records::law;

/// Comes with every question, because small models tend to answer it themselves.
pub(crate) const ASK_THE_PERSON: &str = "Hat die Person das noch nicht gesagt, stelle ihr jetzt diese Frage und \
warte auf ihre Antwort. Beantworte sie nie selbst, auch nicht mit einer naheliegenden Annahme. \
Schicke jede Antwort an evaluate, auch ein Nein: Der Server weiß, wie es weitergeht.";

/// The same for findings, which are up to the staff.
const ASK_THE_STAFF: &str = "Diese Feststellung trifft die Sachbearbeitung, mit der du gerade \
sprichst. Hat sie noch nicht entschieden, nenne ihr die Angabe aus wording und die Vorschrift aus law, \
stelle ihr die Frage aus next_question mit den möglichen Werten und warte. Schicke dann \
sofort die Bezeichnung, für die sie sich entscheidet, als answer an evaluate, mit case_id, ohne den \
Satz und die Begründung darum herum. Erst dieser Aufruf speichert sie; \
sage vorher nie, sie sei eingetragen. Entscheide nie selbst.";

/// The part of the answer that depends on the outcome.
pub(crate) fn render(
    ruleset: &Ruleset,
    channel: Channel,
    length_of: impl Fn(&str) -> Option<usize>,
    outcome: &Outcome,
) -> Map<String, Value> {
    let mut answer = object(match outcome {
        Outcome::InputsMissing(missing) => json!({
            "status": "inputs_missing",
            "next_question": next_question(ruleset, channel, &length_of, missing),
            "hint": ASK_THE_PERSON,
        }),
        Outcome::HumanDecides {
            field,
            wording,
            legal_ref,
        } if channel == Channel::Caseworker => json!({
            "status": "human_decides",
            "field": field.to_string(),
            "wording": wording,
            "legal_ref": legal_ref,
            "next_question": next_question(ruleset, channel, &length_of, field),
            "hint": ASK_THE_STAFF,
        }),
        Outcome::HumanDecides {
            field,
            wording,
            legal_ref,
        } => {
            let prefix = definition(ruleset, field)
                .map(|(list, _)| item_prefix(list, field.element.as_ref(), &length_of))
                .unwrap_or_default();
            json!({
                "status": "human_decides",
                "field": field.to_string(),
                "legal_ref": legal_ref,
                "answer_text": human_text(&prefix, wording.as_deref(), legal_ref.as_deref()),
            })
        }
        Outcome::InterpretationOpen { question } => open_question(ruleset, question),
        Outcome::Computed(computed) => render_computed(ruleset, &length_of, computed),
    });
    // The one provision on which a refusal rests. A result rests on many;
    // their wording is available from explain_entity.
    let basis = match outcome {
        Outcome::HumanDecides { legal_ref, .. } => legal_ref.as_deref(),
        Outcome::InterpretationOpen { question } => {
            let mut questions = ruleset.open_questions.iter();
            let question = questions.find(|one| one.id == *question);
            question.map(|one| one.legal_ref.as_str())
        }
        Outcome::InputsMissing(_) | Outcome::Computed(_) => None,
    };
    if let Some(law) = law(ruleset, basis) {
        answer.insert("law".to_owned(), law);
    }
    answer
}

/// Asks for the exact day where the result depends on it.
pub(crate) fn exact_day(
    ruleset: &Ruleset,
    channel: Channel,
    length_of: impl Fn(&str) -> Option<usize>,
    day: &MissingInput,
) -> Map<String, Value> {
    let missing = Outcome::InputsMissing(day.clone());
    let mut answer = render(ruleset, channel, length_of, &missing);
    let question = answer
        .get_mut("next_question")
        .and_then(|next| next.get_mut("question"));
    if let Some(question) = question {
        let asked = question.as_str().unwrap_or_default();
        *question = json!(format!("Hier kommt es auf den genauen Tag an. {asked}"));
    }
    answer
}

/// The fields of a JSON object built in this module.
fn object(value: Value) -> Map<String, Value> {
    let Value::Object(fields) = value else {
        return Map::new();
    };
    fields
}

/// The list a missing input belongs to, and its definition.
fn definition<'a>(
    ruleset: &'a Ruleset,
    missing: &MissingInput,
) -> Option<(Option<&'a ListInput>, Option<&'a Field>)> {
    let name = match &missing.element {
        Some(element) => &element.list,
        None => &missing.name,
    };
    Some(match ruleset.input(name)? {
        Input::Field(field) => (None, Some(field)),
        Input::List(list) => {
            let field = list.fields.iter().find(|field| field.name == missing.name);
            (Some(list), field)
        }
    })
}

/// Tells the person which element is meant, if there are several.
fn item_prefix(
    list: Option<&ListInput>,
    element: Option<&Element>,
    length_of: &impl Fn(&str) -> Option<usize>,
) -> String {
    let (Some(list), Some(element)) = (list, element) else {
        return String::new();
    };
    match &list.item_label {
        Some(label) if length_of(&list.name) > Some(1) => {
            format!("{label} {}: ", element.index.saturating_add(1))
        }
        _ => String::new(),
    }
}

fn next_question(
    ruleset: &Ruleset,
    channel: Channel,
    length_of: &impl Fn(&str) -> Option<usize>,
    missing: &MissingInput,
) -> Value {
    match definition(ruleset, missing) {
        Some((list, Some(field))) => {
            let prefix = item_prefix(list, missing.element.as_ref(), length_of);
            field_question(field, channel, &missing.to_string(), &prefix)
        }
        Some((Some(list), None)) => list_question(list),
        Some((None, None)) | None => json!({"field": missing.to_string()}),
    }
}

fn human_text(prefix: &str, wording: Option<&str>, legal_ref: Option<&str>) -> String {
    if let Some(wording) = wording {
        return format!(
            "{prefix}Die Angabe „{wording}“ lässt sich nicht eindeutig zuordnen. \
             Das entscheidet die Sachbearbeitung."
        );
    }
    let basis = legal_ref
        .map(|legal_ref| format!(" Maßgeblich ist {legal_ref}."))
        .unwrap_or_default();
    format!(
        "{prefix}Das Ergebnis hängt von einer Feststellung der Sachbearbeitung ab.{basis} \
         Eine Berechnung ist vorher nicht möglich."
    )
}

fn open_question(ruleset: &Ruleset, id: &str) -> Value {
    let question = ruleset.open_questions.iter().find(|one| one.id == id);
    let Some(question) = question else {
        return json!({"status": "interpretation_open"});
    };
    json!({
        "status": "interpretation_open",
        "open_question": {
            "id": question.id,
            "legal_ref": question.legal_ref,
            "question": question.question,
        },
        "answer_text": format!(
            "Die Vorschrift lässt eine Frage offen: {} Eine Berechnung ist deshalb nicht möglich.",
            question.question
        ),
    })
}

fn render_computed(
    ruleset: &Ruleset,
    length_of: &impl Fn(&str) -> Option<usize>,
    computed: &Computed,
) -> Value {
    let result: Map<String, Value> = computed
        .result
        .iter()
        .map(|(name, value)| (name.clone(), rule_value(value, plain)))
        .collect();
    let derived: Map<String, Value> = computed
        .derived
        .iter()
        .map(|(name, value)| {
            let shown = |value: &Option<ExprValue>| value.as_ref().map_or(Value::Null, plain);
            (name.clone(), rule_value(value, shown))
        })
        .collect();
    let assumptions: Vec<Value> = computed
        .assumptions
        .iter()
        .map(|one| json!({"question": one.question, "assumption": one.assumption}))
        .collect();
    let explanation: Vec<Value> = computed
        .explanation
        .iter()
        .map(|step| {
            let list = step
                .element
                .as_ref()
                .and_then(|one| ruleset.input(&one.list));
            let list = match list {
                Some(Input::List(list)) => Some(list),
                Some(Input::Field(_)) | None => None,
            };
            let prefix = item_prefix(list, step.element.as_ref(), length_of);
            json!({
                "text": format!("{prefix}{}", filled(&step.text)),
                "legal_ref": step.legal_ref,
            })
        })
        .collect();
    json!({
        "status": "computed",
        "result": result,
        "derived": derived,
        "reasoning": computed.reasoning.iter().map(reason).collect::<Vec<_>>(),
        "assumptions": assumptions,
        "answer_text": filled(&computed.answer),
        "explanation": explanation,
        "deadlines": computed.deadlines.iter().map(deadline).collect::<Vec<_>>(),
    })
}

/// A template with its values, on a single line.
fn filled(parts: &[AnswerPart]) -> String {
    let text: String = parts
        .iter()
        .map(|part| match part {
            AnswerPart::Text(text) => text.clone(),
            AnswerPart::Value(value) => german::bare_value(value),
            AnswerPart::Days(first, last) => format!(
                "{} oder später (spätestens {})",
                german::date(*first),
                german::date(*last)
            ),
        })
        .collect();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn rule_value<T>(value: &RuleValue<T>, show: impl Fn(&T) -> Value) -> Value {
    match value {
        RuleValue::Single(value) => show(value),
        RuleValue::Each(values) => values.iter().map(show).collect(),
    }
}

fn element_path(element: &Element) -> String {
    format!("{}[{}]", element.list, element.index)
}

fn reason(reason: &Reason) -> Value {
    match reason {
        Reason::Rule {
            name,
            element,
            legal_ref,
            value,
        } => {
            let mut entry =
                object(json!({"rule": name, "legal_ref": legal_ref, "value": plain(value)}));
            if let Some(element) = element {
                entry.insert("element".to_owned(), json!(element_path(element)));
            }
            Value::Object(entry)
        }
        Reason::Table {
            name,
            legal_ref,
            keys,
            value,
        } => json!({
            "table": name,
            "legal_ref": legal_ref,
            "keys": keys.iter().map(plain).collect::<Vec<_>>(),
            "value": plain(value),
        }),
    }
}

fn deadline(due: &DueDate) -> Value {
    let mut entry = object(json!({"name": due.name, "legal_ref": due.legal_ref}));
    if let Some(element) = &due.element {
        entry.insert("element".to_owned(), json!(element_path(element)));
    }
    match &due.time {
        DueTime::Day(day) => {
            entry.insert("until".to_owned(), json!(day.to_string()));
        }
        DueTime::AfterEvent { event, duration } => {
            entry.insert("after_event".to_owned(), json!(event));
            entry.insert("duration".to_owned(), json!(german::value(duration)));
        }
        DueTime::Annual { month, day } => {
            entry.insert(
                "every_year".to_owned(),
                json!(german::annual_day(*month, *day)),
            );
        }
    }
    if let Some(form) = &due.form {
        entry.insert("form".to_owned(), json!(form));
    }
    if let Some(note) = &due.note {
        entry.insert("note".to_owned(), json!(note));
    }
    Value::Object(entry)
}
