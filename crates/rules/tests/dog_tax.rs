//! The ruleset in the repository loads, and all of its test cases pass.

#![cfg(test)]

use std::path::Path;

use fachverfahren_rules::Ruleset;

#[test]
fn the_ruleset_in_the_repository_is_valid() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../verfahren/hundesteuer/2026/regelsatz.yaml");
    match Ruleset::load(&path) {
        Ok(ruleset) => {
            assert_eq!(ruleset.version(), "calw.hundesteuer@2026-01-01");
            assert_eq!(ruleset.passed_tests, 23);
        }
        Err(error) => panic!("{error}"),
    }
}
