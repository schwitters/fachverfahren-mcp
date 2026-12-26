//! Loading a directory of rulesets.

#![cfg(test)]

use std::fs;
use std::path::Path;

use fachverfahren_rules::{Catalog, LoadError, Ruleset};

const VALID: &str = include_str!("fixtures/kita.yaml");

#[test]
fn faulty_and_overlapping_versions_are_kept_out() {
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("catalog");
    // Files of an earlier run would count as further versions.
    if directory.exists() {
        fs::remove_dir_all(&directory).unwrap();
    }
    fs::create_dir_all(directory.join("kita/2027")).unwrap();
    let next_year = VALID
        .replace("valid_from: 2026-01-01", "valid_from: 2027-01-01")
        .replace("valid_to: 2026-12-31", "valid_to: null");
    let overlapping = VALID.replace("valid_from: 2026-01-01", "valid_from: 2026-07-01");
    for (name, text) in [
        ("kita/2027/ruleset.yaml", next_year.as_str()),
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

#[test]
fn every_reference_must_lead_to_the_text_of_the_law() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../verfahren/hundesteuer/2026");
    let ruleset = fs::read_to_string(source.join("regelsatz.yaml")).unwrap();
    let law = fs::read_to_string(source.join("satzung.md")).unwrap();
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("law");
    fs::create_dir_all(&directory).unwrap();
    let path = directory.join("ruleset.yaml");
    let message = |ruleset: &str, law: &str| {
        fs::write(&path, ruleset).unwrap();
        fs::write(directory.join("satzung.md"), law).unwrap();
        Ruleset::load(&path).err().map(|error| error.to_string())
    };
    let unchanged = message(&ruleset, &law);
    let removed = message(&ruleset, &law.replace("(3) Kampfhunde", "(5) Kampfhunde"));
    let missing = message(
        &ruleset.replace("text_file: satzung", "text_file: fehlt"),
        &law,
    );
    let outside = message(&ruleset.replace("text_file: ", "text_file: ../"), &law);
    fs::remove_dir_all(&directory).unwrap();

    assert_eq!(unchanged, None);
    let removed = removed.unwrap();
    assert!(
        removed.contains("terms.kampfhund.legal_ref: § 5 Abs. 3 does not exist"),
        "{removed}"
    );
    assert!(missing.unwrap().contains("cannot read"));
    assert!(outside.unwrap().contains("ruleset.text_file"));
}
