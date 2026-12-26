//! The rulesets of the town in the repository.

#![cfg(test)]

use std::path::Path;

use fachverfahren_expr::Value;
use fachverfahren_rules::{
    Catalog, Channel, Evaluation, Field, Input, Inputs, Outcome, RuleValue, Ruleset,
};

/// The overview at the end of the statute on nursery fees, copied from the
/// published document: date of birth, hours of care, and the fee by income
/// (rows) and number of children (columns).
const NURSERY_FEES: [(&str, &str, [[&str; 4]; 5]); 4] = [
    (
        "2025-05-10",
        "stunden_30",
        [
            ["266.00", "246.80", "214.80", "182.80"],
            ["290.00", "270.80", "238.80", "206.80"],
            ["314.00", "294.80", "262.80", "230.80"],
            ["338.00", "318.80", "286.80", "254.80"],
            ["362.00", "342.80", "310.80", "278.80"],
        ],
    ),
    (
        "2022-05-10",
        "stunden_30",
        [
            ["166.25", "154.25", "134.25", "114.25"],
            ["181.25", "169.25", "149.25", "129.25"],
            ["196.25", "184.25", "164.25", "144.25"],
            ["211.25", "199.25", "179.25", "159.25"],
            ["226.25", "214.25", "194.25", "174.25"],
        ],
    ),
    (
        "2025-05-10",
        "stunden_45",
        [
            ["493.76", "458.12", "398.72", "339.32"],
            ["538.31", "502.67", "443.27", "383.87"],
            ["582.86", "547.22", "487.82", "428.42"],
            ["627.41", "591.77", "532.37", "472.97"],
            ["671.96", "636.32", "576.92", "517.52"],
        ],
    ),
    (
        "2022-05-10",
        "stunden_45",
        [
            ["329.18", "305.42", "265.82", "226.22"],
            ["358.88", "335.12", "295.52", "255.92"],
            ["388.58", "364.82", "325.22", "285.62"],
            ["418.28", "394.52", "354.92", "315.32"],
            ["447.98", "424.22", "384.62", "345.02"],
        ],
    ),
];

const INCOMES: [&str; 5] = [
    "bis_25000",
    "bis_35000",
    "bis_50000",
    "bis_65000",
    "ueber_65000",
];

fn doc() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../doc")
}

#[test]
fn every_ruleset_in_the_repository_is_valid() {
    let catalog = Catalog::load(&doc()).unwrap();
    for (path, error) in &catalog.refused {
        println!("{}: {error}", path.display());
    }
    assert!(catalog.refused.is_empty());
}

fn field<'a>(ruleset: &'a Ruleset, name: &str) -> &'a Field {
    match ruleset.input(name) {
        Some(Input::Field(field)) => field,
        other => panic!("{name}: {other:?}"),
    }
}

#[test]
fn nursery_fees_match_the_overview_of_the_statute() {
    let ruleset = Ruleset::load(&doc().join("kita-calw-regelsatz.yaml")).unwrap();
    let mut wrong = Vec::new();
    for (birth, hours, fees) in NURSERY_FEES {
        for (income, row) in INCOMES.iter().zip(fees) {
            for (children, expected) in ["1", "2", "3", "4"].iter().zip(row) {
                let mut inputs = Inputs::default();
                for (name, text) in [
                    ("geburtsdatum", birth),
                    ("monat", "2026-10-01"),
                    ("betreuungszeit", hours),
                    ("kinder_im_haushalt", *children),
                    ("einkommensstufe", *income),
                ] {
                    let given = field(&ruleset, name).accept(Channel::Caseworker, text);
                    inputs.set(name, given.unwrap());
                }
                let mut evaluation = Evaluation::new(&ruleset, &inputs);
                assert!(matches!(evaluation.outcome(), Ok(Outcome::Computed(_))));
                let fee = match evaluation.rule("betreuungsgebuehr").unwrap() {
                    RuleValue::Single(Value::Quantity(amount, _)) => format!("{amount:.2}"),
                    other @ (RuleValue::Single(_) | RuleValue::Each(_)) => panic!("{other:?}"),
                };
                if fee != *expected {
                    wrong.push((birth, hours, income, children, expected, fee));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}
