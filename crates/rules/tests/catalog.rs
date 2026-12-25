//! Loading a directory of rulesets.

#![cfg(test)]

use std::fs;
use std::path::Path;

use fachverfahren_rules::{Catalog, LoadError};

const VALID: &str = include_str!("fixtures/kita.yaml");

#[test]
fn faulty_and_overlapping_versions_are_kept_out() {
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("catalog");
    fs::create_dir_all(&directory).unwrap();
    let next_year = VALID
        .replace("valid_from: 2026-01-01", "valid_from: 2027-01-01")
        .replace("valid_to: 2026-12-31", "valid_to: null");
    let overlapping = VALID.replace("valid_from: 2026-01-01", "valid_from: 2026-07-01");
    for (name, text) in [
        ("a_next_year.yaml", next_year.as_str()),
        ("b_this_year.yaml", VALID),
        ("c_overlapping.yaml", &overlapping),
        ("d_faulty.yaml", "language: admin-rules/1"),
        ("notes.txt", "no ruleset"),
    ] {
        fs::write(directory.join(name), text).unwrap();
    }

    let catalog = Catalog::load(&directory).unwrap();
    let versions: Vec<String> = catalog.rulesets.iter().map(|one| one.version()).collect();
    assert_eq!(versions, ["test.kita@2026-01-01", "test.kita@2027-01-01"]);
    assert!(matches!(
        catalog.refused.as_slice(),
        [
            (_, LoadError::Overlapping { .. }),
            (_, LoadError::Malformed(_))
        ]
    ));
    assert!(Catalog::load(&directory.join("missing")).is_err());
}
