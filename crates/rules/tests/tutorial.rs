//! The example in the tutorial works as printed.

#![cfg(test)]

use std::path::Path;

use fachverfahren_rules::Catalog;

const TUTORIAL: &str = include_str!("../../../doc/tutorial.md");

/// The only code block in this language.
fn block(language: &str) -> &'static str {
    let start = format!("\n```{language}\n");
    let mut parts = TUTORIAL.split(start.as_str()).skip(1);
    let text = parts.next().and_then(|part| part.split("\n```").next());
    assert!(parts.next().is_none(), "more than one {language} block");
    text.unwrap()
}

#[test]
fn the_example_ruleset_is_valid() {
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("tutorial");
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("satzung.md"), block("markdown")).unwrap();
    std::fs::write(directory.join("regelsatz.yaml"), block("yaml")).unwrap();
    let catalog = Catalog::load(&directory).unwrap();
    for (_, error) in &catalog.refused {
        println!("{error}");
    }
    let versions: Vec<_> = catalog.rulesets.iter().map(|r| r.version()).collect();
    assert_eq!(versions, ["musterstadt.buecherei@2026-01-01"]);
}
