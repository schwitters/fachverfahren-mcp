//! What an answer says besides the result.

#![cfg(test)]

use std::collections::BTreeMap;
use std::path::Path;

use fachverfahren_expr::Value;
use fachverfahren_rules::{
    Channel, Computed, DueTime, Evaluation, Field, Given, Input, Inputs, Outcome, Reason,
    RuleValue, Ruleset,
};

fn accept(fields: &[&Field], name: &str, text: &str) -> Given {
    let field = fields.iter().find(|field| field.name == name).unwrap();
    field.accept(Channel::Citizen, text).unwrap()
}

/// Two dogs; the second is kept since March 15, 2026.
fn computed() -> Computed {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../verfahren/hundesteuer/2026/regelsatz.yaml");
    let ruleset = Ruleset::load(&path).unwrap();
    let mut single = Vec::new();
    let mut of_dog = Vec::new();
    for input in &ruleset.inputs {
        match input {
            Input::Field(field) => single.push(field),
            Input::List(list) => of_dog.extend(&list.fields),
        }
    }
    let mut inputs = Inputs::default();
    for (name, text) in [
        ("steuerjahr", "2026"),
        ("halter_ist_natuerliche_person", "true"),
        ("haltung_in_calw", "true"),
        ("haltung_in_weiterer_gemeinde", "false"),
    ] {
        inputs.set(name, accept(&single, name, text));
    }
    let dog = |birth: &str, since: &str| {
        [
            ("rasse", "Pudel"),
            ("geburtsdatum", birth),
            ("haltung_beginn", since),
        ]
        .into_iter()
        .map(|(name, text)| (name.to_owned(), accept(&of_dog, name, text)))
        .collect::<BTreeMap<_, _>>()
    };
    inputs.set_list(
        "hunde",
        vec![
            dog("2019-11-20", "2020-05-01"),
            dog("2024-01-03", "2026-03-15"),
        ],
    );
    match Evaluation::new(&ruleset, &inputs).outcome().unwrap() {
        Outcome::Computed(computed) => computed,
        other @ (Outcome::InputsMissing(_)
        | Outcome::HumanDecides { .. }
        | Outcome::InterpretationOpen { .. }) => panic!("{other:?}"),
    }
}

#[test]
fn dates_that_follow_only_from_defaults_are_left_out() {
    let derived: BTreeMap<_, _> = computed().derived.into_iter().collect();
    assert_eq!(
        derived["steuerpflicht_ende"],
        RuleValue::Each(vec![None, None])
    );
    let no = Some(Value::Bool(false));
    assert_eq!(
        derived["steuerbefreit"],
        RuleValue::Each(vec![no.clone(), no])
    );
    let RuleValue::Each(begins) = &derived["steuerpflicht_beginn"] else {
        panic!("not a list");
    };
    assert!(begins.iter().all(Option::is_some));
}

#[test]
fn only_touched_assumptions_and_deadlines_appear() {
    let computed = computed();
    let questions: Vec<_> = computed
        .assumptions
        .iter()
        .map(|one| one.question.as_str())
        .collect();
    assert_eq!(questions, ["F1", "F6"]);

    let notices: Vec<_> = computed
        .deadlines
        .iter()
        .filter(|due| due.element.is_some())
        .map(|due| {
            (
                due.name.as_str(),
                due.element.as_ref().unwrap().index,
                &due.time,
            )
        })
        .collect();
    let until = DueTime::Day("2026-04-15".parse().unwrap());
    assert_eq!(notices, [("anzeige_beginn", 1, &until)]);
    // Nobody applied for the kennel tax, so its yearly deadline is left out.
    assert!(
        computed
            .deadlines
            .iter()
            .all(|due| due.name != "zuchtbuecher")
    );
}

#[test]
fn reasoning_names_tables_and_rules_once() {
    let reasoning = computed().reasoning;
    let tables = reasoning
        .iter()
        .filter(|reason| matches!(reason, Reason::Table { .. }))
        .count();
    assert_eq!(tables, 2, "first dog and further dog");
    let Some(Reason::Rule {
        name, legal_ref, ..
    }) = reasoning.last()
    else {
        panic!("no rule");
    };
    assert_eq!(
        (name.as_str(), legal_ref.as_str()),
        ("jahressteuer", "§ 4, § 5")
    );
}
