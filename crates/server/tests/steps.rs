//! Every test case of the ruleset can be reached one answer at a time.

#![cfg(test)]

use std::collections::BTreeMap;
use std::path::Path;

use chrono::{DateTime, NaiveDate};
use fachverfahren_rules::{Field, Input, Ruleset};
use fachverfahren_server::{Caller, CaseStore, Evaluator, Registers, Request, ServiceCatalog};
use serde_json::{Map, Value, json};

const SERVICE: &str = "calw.hundesteuer";

struct Dialog<'a> {
    evaluator: &'a Evaluator,
    caller: Caller,
    case_id: Option<String>,
}

impl Dialog<'_> {
    fn send(&mut self, changes: Map<String, Value>) -> Value {
        self.call(&changes, None)
    }

    /// Confirms the assumptions.
    fn agree(&mut self) -> Value {
        self.call(&Map::new(), Some(&json!("Ja.")))
    }

    fn call(&mut self, changes: &Map<String, Value>, answer: Option<&Value>) -> Value {
        let request = Request {
            service: SERVICE,
            case_id: self.case_id.as_deref(),
            changes,
            message: None,
            answer,
            as_of: None,
            is_service_chosen: false,
            caller: self.caller,
        };
        let today = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        let answer = self
            .evaluator
            .evaluate(&request, DateTime::UNIX_EPOCH, today)
            .unwrap();
        self.case_id = Some(answer["case_id"].as_str().unwrap().to_owned());
        answer
    }
}

/// All inputs of a test case by path.
fn flat(inputs: &Value) -> BTreeMap<String, Value> {
    let mut flat = BTreeMap::new();
    for (name, value) in inputs.as_object().unwrap() {
        let Some(items) = value.as_array() else {
            flat.insert(name.clone(), value.clone());
            continue;
        };
        flat.insert(name.clone(), json!(items.len()));
        for (index, item) in items.iter().enumerate() {
            for (field, value) in item.as_object().unwrap() {
                flat.insert(format!("{name}[{index}].{field}"), value.clone());
            }
        }
    }
    flat
}

/// Inputs with a default are never asked for; people mention them unasked.
fn has_default(ruleset: &Ruleset, path: &str) -> bool {
    let optional = |field: &Field| field.default.is_some();
    match path.split_once('[') {
        None => matches!(ruleset.input(path), Some(Input::Field(field)) if optional(field)),
        Some((list, rest)) => {
            let name = rest.split_once('.').unwrap().1;
            let Some(Input::List(list)) = ruleset.input(list) else {
                panic!("no list {list}");
            };
            list.fields
                .iter()
                .any(|field| field.name == name && optional(field))
        }
    }
}

#[test]
fn every_test_case_is_reached_step_by_step() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../verfahren/hundesteuer/2026/regelsatz.yaml");
    let source: Value = yaml_serde::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let ruleset = Ruleset::load(&path).unwrap();
    let evaluator = Evaluator::new(
        ServiceCatalog::new(vec![ruleset.clone()]),
        CaseStore::in_memory().unwrap(),
        Registers::default(),
    );
    let tests = source["tests"].as_array().unwrap();
    assert_eq!(tests.len(), 23);
    for test in tests {
        let id = &test["id"];
        let caller = match test["channel"].as_str() {
            Some("citizen") => Caller::Citizen,
            _ => Caller::Caseworker,
        };
        let mut open = flat(&test["inputs"]);
        let mut dialog = Dialog {
            evaluator: &evaluator,
            caller,
            case_id: None,
        };
        let mentioned: Map<String, Value> = open
            .iter()
            .filter(|(path, _)| path.as_str() == "hunde" || has_default(&ruleset, path))
            .map(|(path, value)| (path.clone(), value.clone()))
            .collect();
        open.retain(|path, _| !mentioned.contains_key(path));
        let mut answer = dialog.send(mentioned);
        loop {
            let asked = match answer["status"].as_str() {
                Some("inputs_missing") => &answer["next_question"]["field"],
                _ => &answer["field"],
            };
            // Removing answered inputs also proves that nothing is asked twice.
            let Some((path, value)) = asked.as_str().and_then(|path| open.remove_entry(path))
            else {
                break;
            };
            answer = dialog.send(Map::from_iter([(path, value)]));
        }
        // Everything optional was mentioned at the start.
        if answer["next_question"]["field"] == "annahmen" {
            answer = dialog.agree();
        }
        let expected = &test["expected"];
        assert_eq!(answer["status"], expected["status"], "{id}: {answer}");
        if let Some(tax) = expected.get("jahressteuer") {
            assert_eq!(&answer["result"]["jahressteuer"], tax, "{id}");
        }
        if let Some(field) = expected.get("field") {
            let found = answer
                .get("field")
                .unwrap_or(&answer["next_question"]["field"]);
            assert_eq!(found, field, "{id}");
        }
    }
}
