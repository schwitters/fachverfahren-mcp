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

/// The youth tariff of the music school, copied from the published table:
/// course, minutes, group size, and the monthly fee by place. Empty where the
/// table has no amount.
const MUSIC_FEES: [(&str, &str, &str, [&str; 6]); 21] = [
    (
        "eltern_kind",
        "",
        "",
        ["27.27", "27.57", "27.57", "27.78", "27.78", "29.87"],
    ),
    (
        "elementar",
        "",
        "",
        ["33.30", "33.70", "33.70", "34.02", "34.02", "36.80"],
    ),
    (
        "tanz_im_vorschulalter",
        "",
        "",
        ["35.94", "36.04", "35.94", "36.67", "36.67", "39.24"],
    ),
    (
        "pre_ballett",
        "",
        "",
        ["35.94", "36.04", "35.94", "36.67", "36.67", "39.24"],
    ),
    (
        "ballett",
        "60",
        "",
        ["37.74", "37.84", "37.74", "38.51", "38.51", "41.29"],
    ),
    (
        "ballett",
        "75",
        "",
        ["47.25", "47.35", "47.25", "48.20", "48.20", ""],
    ),
    (
        "einzel",
        "15",
        "",
        ["43.50", "43.65", "46.45", "44.42", "44.42", ""],
    ),
    (
        "einzel",
        "30",
        "",
        ["87.00", "87.30", "92.85", "88.83", "88.83", "92.70"],
    ),
    (
        "einzel",
        "45",
        "",
        ["130.50", "130.95", "139.50", "133.25", "133.25", "139.05"],
    ),
    (
        "einzel",
        "60",
        "",
        ["174.00", "174.60", "186.00", "177.66", "177.66", ""],
    ),
    (
        "gruppe",
        "30",
        "2",
        ["48.20", "48.25", "48.20", "49.14", "49.14", "51.60"],
    ),
    (
        "gruppe",
        "45",
        "2",
        ["72.30", "72.40", "72.30", "73.71", "73.71", "77.40"],
    ),
    (
        "gruppe",
        "30",
        "3",
        ["32.98", "33.08", "32.98", "33.64", "33.64", "35.38"],
    ),
    (
        "gruppe",
        "45",
        "3",
        ["49.47", "49.57", "49.47", "50.46", "50.46", "53.07"],
    ),
    (
        "gruppe",
        "45",
        "4",
        ["37.79", "37.84", "37.79", "38.56", "38.56", "40.34"],
    ),
    (
        "gruppe",
        "45",
        "5",
        ["30.39", "", "30.39", "30.95", "30.95", ""],
    ),
    (
        "gruppe",
        "45",
        "6",
        ["25.58", "", "25.58", "26.08", "26.08", ""],
    ),
    (
        "gruppe",
        "45",
        "7",
        ["21.67", "", "21.67", "22.11", "22.11", ""],
    ),
    (
        "gruppe",
        "45",
        "8",
        ["19.03", "", "19.03", "19.37", "19.37", ""],
    ),
    (
        "theorie_allein",
        "",
        "",
        ["25.37", "", "25.37", "25.89", "25.89", ""],
    ),
    (
        "theorie_zusaetzlich",
        "",
        "",
        ["12.69", "", "12.69", "12.95", "12.95", ""],
    ),
];

const MUSIC_PLACES: [&str; 6] = [
    "calw",
    "althengstett",
    "bad_liebenzell_oberreichenbach",
    "bad_teinach_zavelstein",
    "neubulach",
    "gechingen_ostelsheim_simmozheim",
];

fn rulesets() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../verfahren")
}

#[test]
fn every_ruleset_in_the_repository_is_valid() {
    let catalog = Catalog::load(&rulesets()).unwrap();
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

/// The amount of a rule, or `None` if there is no result.
fn amount(ruleset: &Ruleset, given: &[(&str, &str)], rule: &str) -> Option<String> {
    let mut inputs = Inputs::default();
    for (name, text) in given {
        let value = field(ruleset, name).accept(Channel::Caseworker, text);
        inputs.set(name, value.unwrap());
    }
    let mut evaluation = Evaluation::new(ruleset, &inputs);
    match evaluation.outcome().unwrap() {
        Outcome::Computed(_) => {}
        Outcome::InterpretationOpen { .. } => return None,
        other @ (Outcome::InputsMissing(_) | Outcome::HumanDecides { .. }) => {
            panic!("{given:?}: {other:?}")
        }
    }
    match evaluation.rule(rule).unwrap() {
        RuleValue::Single(Value::Quantity(amount, _)) => Some(format!("{amount:.2}")),
        other @ (RuleValue::Single(_) | RuleValue::Each(_)) => panic!("{other:?}"),
    }
}

#[test]
fn nursery_fees_match_the_overview_of_the_statute() {
    let ruleset = Ruleset::load(&rulesets().join("kita/2026/regelsatz.yaml")).unwrap();
    let mut wrong = Vec::new();
    for (birth, hours, fees) in NURSERY_FEES {
        for (income, row) in INCOMES.iter().zip(fees) {
            for (children, expected) in ["1", "2", "3", "4"].iter().zip(row) {
                let given = [
                    ("geburtsdatum", birth),
                    ("monat", "2026-10-01"),
                    ("betreuungszeit", hours),
                    ("kinder_im_haushalt", *children),
                    ("einkommensstufe", *income),
                ];
                let fee = amount(&ruleset, &given, "betreuungsgebuehr").unwrap();
                if fee != *expected {
                    wrong.push((birth, hours, income, children, expected, fee));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[test]
fn music_school_fees_match_the_published_table() {
    let ruleset = Ruleset::load(&rulesets().join("musikschule/2025/regelsatz.yaml")).unwrap();
    let mut wrong = Vec::new();
    for (course, minutes, size, fees) in MUSIC_FEES {
        for (place, expected) in MUSIC_PLACES.iter().zip(fees) {
            let mut given = vec![
                ("unterricht", course),
                ("jugendtarif", "true"),
                ("wohnort", *place),
                ("dauer", minutes),
                ("gruppengroesse", size),
            ];
            given.retain(|(_, text)| !text.is_empty());
            let fee = amount(&ruleset, &given, "monatsentgelt").unwrap_or_default();
            // The table is a cent off its own monthly fee of 21.53 euros.
            let is_known = expected == "19.37" && fee == "19.38";
            if fee != expected && !is_known {
                wrong.push((course, minutes, size, *place, expected, fee));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
