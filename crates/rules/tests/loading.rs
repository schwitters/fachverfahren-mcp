//! Faulty rulesets are refused with a message that names the place.

#![cfg(test)]

use std::collections::BTreeMap;

use fachverfahren_expr::{Element, MissingInput, Value};
use fachverfahren_rules::{
    Channel, Evaluation, Given, Input, InputError, Inputs, LoadError, Outcome, RuleValue, Ruleset,
};

const VALID: &str = include_str!("fixtures/kita.yaml");

fn load() -> Ruleset {
    match Ruleset::parse(VALID) {
        Ok(ruleset) => ruleset,
        Err(error) => panic!("{error}"),
    }
}

/// Replaces `from`, which must occur exactly once, and returns the message.
fn message_after(from: &str, to: &str) -> String {
    assert_eq!(VALID.matches(from).count(), 1, "{from:?} must occur once");
    match Ruleset::parse(&VALID.replace(from, to)) {
        Ok(_) => format!("accepted with {to:?}"),
        Err(error) => error.to_string(),
    }
}

/// Each case: text to replace, replacement, parts of the expected message.
fn assert_refused(cases: &[(&str, &str, &[&str])]) {
    let mut wrong = Vec::new();
    for (from, to, expected) in cases {
        let message = message_after(from, to);
        if !expected.iter().all(|part| message.contains(part)) {
            wrong.push(format!(
                "{to:?}\n  expected {expected:?}\n  found {message}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_unchanged_ruleset_is_valid() {
    assert_eq!(load().passed_tests, 6);
}

#[test]
fn malformed_files() {
    assert_refused(&[
        ("issuer: Teststadt", "isuer: Teststadt", &["isuer"]),
        ("issuer: Teststadt", "id: doppelt", &["duplicate", "id"]),
        (
            "terms:\n",
            "terms:\n  kind: { description: x }\n",
            &["duplicate key \"kind\""],
        ),
        (
            "  zuschlag: {",
            "  zuschlag: { type: number, value: 1 }\n  zuschlag: {",
            &["duplicate key \"zuschlag\""],
        ),
        ("\"300.10\"", "300.10", &["in quotes"]),
        (
            "        - ermaessigung\n",
            "        - { some: [ermaessigung] }\n",
            &["`all`, `any`, or `not`"],
        ),
        (
            "human_decision:\n  fields: [kinder.haertefall]\n",
            "",
            &["human_decision"],
        ),
    ]);
}

#[test]
fn general_defects() {
    assert_refused(&[
        (
            "admin-rules/1",
            "admin-rules/2",
            &["language", "admin-rules/2"],
        ),
        ("levy/1", "levy/9", &["uses", "levy/9"]),
        (
            "valid_from: 2026-01-01",
            "valid_from: 2026-02-30",
            &["ruleset.valid_from"],
        ),
        (
            "valid_to: 2026-12-31",
            "valid_to: 2025-12-31",
            &["ruleset.valid_to"],
        ),
        (
            "legal_basis: [KAG]",
            "legal_basis: []",
            &["ruleset.legal_basis"],
        ),
        ("- id: B\n", "- id: A\n", &["tests", "id A is repeated"]),
        (
            "description: Ein betreutes Kind.",
            "description: \" \"",
            &["terms.kind"],
        ),
    ]);
}

#[test]
fn outputs_deadlines_and_questions() {
    assert_refused(&[
        (
            "  fields: [kinder.haertefall]",
            "  fields: []",
            &["human_decision.fields", "`kinder.haertefall` is missing"],
        ),
        (
            "  fields: [kinder.haertefall]",
            "  fields: [kinder.haertefall, einkommen]",
            &["`einkommen` is no input"],
        ),
        (
            "result: [gesamt]",
            "result: [summe]",
            &["outputs.result", "summe"],
        ),
        ("{gesamt}", "{satz}", &["outputs.answer_template", "satz"]),
        (
            "outputs:\n",
            "explanation:\n  - { legal_ref: § 1, text: \"{fehlt}\" }\noutputs:\n",
            &["explanation[0].text", "fehlt"],
        ),
        (
            "outputs:\n",
            "explanation:\n  - { legal_ref: § 1, text: a, applies_when: 1 + 1 }\noutputs:\n",
            &["explanation[0].applies_when"],
        ),
        (
            "{gesamt}",
            "{gesamt",
            &["outputs.answer_template", "not closed"],
        ),
        (
            "affects: [gesamt]",
            "affects: [summe]",
            &["open_questions.Q1.affects", "summe"],
        ),
        (
            "annual: 03-31",
            "annual: 02-30",
            &["deadlines.nachweis.annual"],
        ),
        (
            "duration: 14 day",
            "duration: 14 EUR",
            &["deadlines.zahlung.duration"],
        ),
        (
            "    from_event: bekanntgabe\n",
            "",
            &["deadlines.zahlung", "`from_event`"],
        ),
        (
            "    from: beginn",
            "    from: einkommen",
            &["deadlines.abmeldung.from"],
        ),
    ]);
}

#[test]
fn links_to_the_model() {
    assert_refused(&[
        (
            "    synonyms: [Gehalt]\n",
            "    synonyms: [Gehalt]\n    from_model: { attribute: Person.einkommen }\n",
            &["inputs.einkommen.from_model", "identifies: Person"],
        ),
        (
            "    synonyms: [Gehalt]\n",
            "    synonyms: [Gehalt]\n    from_model: { attribute: einkommen }\n",
            &["inputs.einkommen.from_model", "Object.attribute"],
        ),
        (
            "    synonyms: [Gehalt]\n",
            "    synonyms: [Gehalt]\n    identifies: Person\n",
            &["inputs.einkommen.identifies", "text", "no input is taken"],
        ),
    ]);
}

#[test]
fn inputs() {
    assert_refused(&[
        (
            "        channel: [caseworker]",
            "        channel: [citizen]",
            &["types.kind.fields.haertefall", "origin: human"],
        ),
        (
            "    question: Wie hoch ist Ihr Jahreseinkommen?\n",
            "",
            &["inputs.einkommen", "`question`"],
        ),
        (
            "example: 41000.50",
            "example: viel",
            &["inputs.einkommen.example"],
        ),
        (
            "example: krippe",
            "example: hort",
            &["types.kind.fields.gruppe.example"],
        ),
        ("    default: 0\n", "", &["inputs.geschwister", "`default`"]),
        (
            "    default: 0\n",
            "    default: 13\n",
            &["inputs.geschwister.default", "13"],
        ),
        (
            "    default: 0\n",
            "    default: 0.5\n",
            &["inputs.geschwister.default", "whole number"],
        ),
        (
            "  ermaessigung:\n    type: bool",
            "  zuschlag:\n    type: bool",
            &["parameters.zuschlag", "already used"],
        ),
        (
            "  einkommen:\n    type: amount",
            "  mein-einkommen:\n    type: amount",
            &["not a valid name"],
        ),
        (
            "  einkommen:\n    type: amount",
            "  in:\n    type: amount",
            &["\"in\" is not a valid name"],
        ),
        (
            "    of: kind\n",
            "    of: gruppe\n",
            &["inputs.kinder", "not an object type"],
        ),
    ]);
}

#[test]
fn types() {
    assert_refused(&[
        (
            "unit: EUR/month }\n  gruppe",
            "unit: EUR/monat }\n  gruppe",
            &["types.monatssatz", "EUR/monat"],
        ),
        (
            "  monatssatz: { type: quantity, unit: EUR/month }",
            "  monatssatz: { type: quantity }",
            &["needs `unit`"],
        ),
        (
            "values: [krippe, kindergarten]",
            "values: [krippe, krippe]",
            &["types.gruppe", "repeated"],
        ),
        (
            "values: [krippe, kindergarten]",
            "values: []",
            &["types.gruppe", "`values`"],
        ),
        (
            "type: enum, values",
            "type: text, values",
            &["types.gruppe", "no `values`"],
        ),
        (
            "  gruppe: { type: enum, values: [krippe, kindergarten] }",
            "  gruppe: { type: gruppe }",
            &["too deeply"],
        ),
        (
            "    min: 0\n    max: 12",
            "    min: 13\n    max: 12",
            &["inputs.geschwister", "`min`"],
        ),
        (
            "zuschlag: { type: monatssatz, value: 12.50",
            "zuschlag: { type: monatssatz, value: 12 EUR",
            &["parameters.zuschlag"],
        ),
    ]);
}

#[test]
fn type_rules_of_expressions() {
    let total = "value: sum(kinder, satz)";
    assert_refused(&[
        // `+`, `-`, and comparisons need equal units.
        (
            total,
            "value: sum(kinder, satz) + 1 EUR",
            &["rules.gesamt.value"],
        ),
        (
            total,
            "value: if(einkommen > 5, zuschlag, zuschlag)",
            &["rules.gesamt.value"],
        ),
        // `*` and `/` combine units.
        (
            total,
            "value: sum(kinder, satz) * 1 month",
            &["rules.gesamt.value"],
        ),
        // Dates are related only by functions.
        (
            total,
            "value: if(2026-01-02 - 2026-01-01 = 1, zuschlag, zuschlag)",
            &["rules.gesamt.value"],
        ),
        // No implicit conversion between month and day.
        (
            total,
            "value: if(days_between(2026-01-01, 2026-02-01) = 1 month, zuschlag, zuschlag)",
            &["rules.gesamt.value"],
        ),
        // The expression must have the declared type.
        (total, "value: kinderzahl", &["rules.gesamt.value"]),
        (total, "value: true", &["rules.gesamt.value"]),
        (total, "when: \"true\"", &["rules.gesamt.when", "`bool`"]),
        (
            total,
            "when: \"true\"\n    value: \"1\"",
            &["rules.gesamt", "either"],
        ),
    ]);
}

#[test]
fn limits_of_a_rule_are_not_silently_ignored() {
    assert_refused(&[(
        "    type: number\n    value: geschwister",
        "    type: { type: number, max: 3 }\n    value: geschwister",
        &["rules.kinderzahl", "only for inputs"],
    )]);
}

#[test]
fn names_in_expressions() {
    let total = "value: sum(kinder, satz)";
    assert_refused(&[
        // Names must exist and be in reach.
        (total, "value: summe", &["rules.gesamt.value", "summe"]),
        (total, "value: satz", &["rules.gesamt.value", "satz"]),
        (
            total,
            "value: sum(einkommen, satz)",
            &["rules.gesamt.value", "not a list"],
        ),
        (
            total,
            "value: if(count(kinder, gruppe = \"hort\") > 0, zuschlag, zuschlag)",
            &["rules.gesamt.value", "hort"],
        ),
        (
            total,
            "value: gesamt",
            &["rules", "depend on themselves", "gesamt"],
        ),
        (
            "    value: geschwister + count(kinder, true)",
            "    value: count(kinder, satz > zuschlag)",
            &["depend on themselves", "kinderzahl, satz"],
        ),
        (
            "    for_each: kinder\n    when:",
            "    for_each: gruppen\n    when:",
            &["rules.ermaessigt.for_each", "gruppen"],
        ),
    ]);
}

#[test]
fn tables() {
    assert_refused(&[
        (
            "      - [200, 180]\n",
            "",
            &["tables.gebuehr.cells", "expected 3 entries, found 2"],
        ),
        (
            "[200, 180]",
            "[200]",
            &["tables.gebuehr.cells[1]", "expected 2 entries, found 1"],
        ),
        ("[200, 180]", "[200, null]", &["cells"]),
        ("[200, 180]", "[200, viel]", &["tables.gebuehr.cells[1][1]"]),
        (
            "bounds: [30000, 50000]",
            "bounds: [50000, 30000]",
            &["tables.gebuehr.axes.einkommen", "ascending"],
        ),
        (
            "bounds: [30000, 50000]",
            "bounds: [30000, 30000]",
            &["ascending"],
        ),
        (
            "bounds: [30000, 50000]",
            "keys: [30000, 50000]",
            &["tables.gebuehr.axes.einkommen"],
        ),
        (
            "keys: [1, 2]",
            "keys: [2, 2]",
            &["tables.gebuehr.axes.kinderzahl", "repeated"],
        ),
        (
            "keys: [krippe], otherwise: 0",
            "keys: [hort], otherwise: 0",
            &["tables.gruppenzuschlag.axes.gruppe", "hort"],
        ),
        (
            "lookup(gebuehr, einkommen, kinderzahl)",
            "lookup(gebuehr, kinderzahl, einkommen)",
            &["rules.satz.value"],
        ),
        (
            "lookup(gebuehr, einkommen, kinderzahl)",
            "lookup(gebuehr, einkommen)",
            &["rules.satz.value"],
        ),
        (
            "lookup(gebuehr, einkommen, kinderzahl)",
            "lookup(tarif, einkommen)",
            &["rules.satz.value", "tarif"],
        ),
    ]);
}

#[test]
fn failing_test_cases() {
    assert_refused(&[
        (
            "gesamt: 100, satz",
            "gesamt: 101, satz",
            &[
                "tests.A",
                "gesamt: expected 101 EUR/month, found 100 EUR/month",
            ],
        ),
        ("satz: [230, 180]", "satz: [180, 230]", &["tests.B", "satz"]),
        (
            "field: einkommen }",
            "field: kinder }",
            &["tests.C", "inputs_missing for einkommen"],
        ),
        (
            "status: interpretation_open",
            "status: computed",
            &["tests.E", "found interpretation_open"],
        ),
        (
            "{ geschwister: 11 }",
            "{ geschwister: 13 }",
            &["tests.E", "geschwister", "13"],
        ),
        (
            "{ geschwister: 11 }",
            "{ brueder: 11 }",
            &["tests.E", "brueder"],
        ),
        (
            "inputs: { einkommen: 1 }",
            "as_of: 2027-01-01\n    inputs: { einkommen: 1 }",
            &["tests.F", "does not apply on 2027-01-01"],
        ),
        (
            "inputs: { ermaessigung: true",
            "channel: citizen\n    inputs: { zuschlag: 1",
            &["tests.D", "zuschlag"],
        ),
    ]);
}

#[test]
fn all_defects_are_reported_at_once() {
    let text = VALID
        .replace("levy/1", "levy/9")
        .replace("keys: [1, 2]", "keys: [2, 2]");
    let Err(LoadError::Invalid(problems)) = Ruleset::parse(&text) else {
        panic!("accepted");
    };
    assert_eq!(problems.len(), 2);
}

fn total(income: &str, siblings: &str) -> String {
    let ruleset = load();
    let accept = |name: &str, text: &str| {
        let Some(Input::Field(field)) = ruleset.input(name) else {
            panic!("no input {name}");
        };
        field.accept(Channel::Citizen, text).unwrap()
    };
    let mut inputs = Inputs::default();
    inputs.set("einkommen", accept("einkommen", income));
    inputs.set("geschwister", accept("geschwister", siblings));
    let group = Given::Value(Value::Text("kindergarten".to_owned()));
    inputs.set_list(
        "kinder",
        vec![BTreeMap::from([("gruppe".to_owned(), group)])],
    );
    match Evaluation::new(&ruleset, &inputs).rule("gesamt").unwrap() {
        RuleValue::Single(Value::Quantity(amount, _)) => amount.normalize().to_string(),
        RuleValue::Single(_) | RuleValue::Each(_) => panic!("not a single amount"),
    }
}

#[test]
fn every_step_boundary_of_a_table() {
    for (income, siblings, expected) in [
        ("0", "0", "100"),
        ("30000", "0", "100"),
        ("30000.01", "0", "200"),
        ("50000", "0", "200"),
        ("50000.01", "0", "300.1"),
        ("30000", "1", "90"),
        // `otherwise: last`
        ("50000", "2", "180"),
        ("50000.01", "9", "270"),
    ] {
        assert_eq!(total(income, siblings), expected, "{income}, {siblings}");
    }
}

#[test]
fn a_human_decision_names_the_rule() {
    let ruleset = load();
    let mut inputs = Inputs::default();
    inputs.set("ermaessigung", Given::Value(Value::Bool(true)));
    inputs.set_list("kinder", vec![BTreeMap::new()]);
    let outcome = Evaluation::new(&ruleset, &inputs).outcome().unwrap();
    let field = MissingInput {
        element: Some(Element {
            list: "kinder".to_owned(),
            index: 0,
        }),
        name: "haertefall".to_owned(),
    };
    let expected = Outcome::HumanDecides {
        field,
        wording: None,
        legal_ref: Some("§ 5".to_owned()),
    };
    assert_eq!(outcome, expected);
}

#[test]
fn citizens_cannot_set_inputs_of_the_staff() {
    let ruleset = load();
    let Some(Input::List(list)) = ruleset.input("kinder") else {
        panic!("no list");
    };
    let field = list
        .fields
        .iter()
        .find(|field| field.name == "haertefall")
        .unwrap();
    assert_eq!(
        field.accept(Channel::Citizen, "true"),
        Err(InputError::NotAllowed)
    );
    assert!(field.accept(Channel::Caseworker, "true").is_ok());
}

/// Rules are nested as deeply as allowed, on the stack of a server thread.
#[test]
fn the_longest_chain_of_rules_fits_the_stack() {
    let chain = |length: usize| {
        let open = "if(true, ".repeat(15);
        let close = ", 0)".repeat(15);
        let mut rules = "rules:\n  k0: { legal_ref: x, type: number, value: \"1\" }\n".to_owned();
        for index in 1..length {
            let previous = index - 1;
            rules.push_str(&format!(
                "  k{index}: {{ legal_ref: x, type: number, value: \"{open}k{previous}{close}\" }}\n"
            ));
        }
        VALID.replace("rules:\n", &rules).replace(
            "value: geschwister +",
            &format!("value: k{} - 1 + geschwister +", length - 1),
        )
    };
    let load = |text: String| {
        std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn(move || {
                Ruleset::parse(&text)
                    .map(|ruleset| ruleset.passed_tests)
                    .map_err(|error| error.to_string())
            })
            .unwrap()
            .join()
            .unwrap()
    };
    // The fixture adds `kinderzahl`, `satz`, and `gesamt` on top.
    assert_eq!(load(chain(29)), Ok(6));
    assert!(load(chain(30)).unwrap_err().contains("more than 32"));
}

#[test]
fn answers_in_parts() {
    const WHOLE: &str = "  answer_template: Die Gebühr beträgt {gesamt}.\n";
    let parts = |parts: &str| message_after(WHOLE, &format!("  answer_template:{parts}\n"));
    let accepted = parts("\n    - { text: a, applies_when: gesamt > 0 EUR/month }\n    - text: b");
    assert!(accepted.contains("accepted"), "{accepted}");
    let cases = [
        (" []", "must not be empty"),
        (
            "\n    - { text: a, applies_when: 1 + 1 }",
            "answer_template[0].applies_when",
        ),
        (
            "\n    - text: a\n    - text: \"{fehlt}\"",
            "answer_template[1]",
        ),
        ("\n    - { text: a, applies_when: fehlt }", "fehlt"),
    ];
    for (text, expected) in cases {
        let message = parts(text);
        assert!(message.contains(expected), "{text}: {message}");
    }
}

#[test]
fn times_are_checked() {
    let time = |value: &str| {
        let parameter =
            format!("parameters:\n  oeffnung: {{ type: time, value: {value}, legal_ref: § 1 }}\n");
        message_after("parameters:\n", &parameter)
    };
    let accepted = time("\"07:30\"");
    assert!(accepted.contains("accepted"), "{accepted}");
    for wrong in ["\"24:00\"", "\"7:30\"", "\"07:60\"", "morgens"] {
        let message = time(wrong);
        assert!(
            message.contains("expected a time HH:MM"),
            "{wrong}: {message}"
        );
    }
}
