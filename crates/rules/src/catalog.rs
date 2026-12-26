//! All rulesets of a directory.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::error::LoadError;
use crate::ruleset::Ruleset;

const EXTENSION: &str = "yaml";

/// The rulesets of a directory. Faulty ones are kept out, with the reason.
#[derive(Debug, Default)]
pub struct Catalog {
    /// Usable rulesets, by identifier and first day of validity.
    pub rulesets: Vec<Ruleset>,
    /// Files that were refused.
    pub refused: Vec<(PathBuf, LoadError)>,
}

impl Catalog {
    /// Loads every `*.yaml` file of a directory and the directories in it.
    ///
    /// # Errors
    ///
    /// Returns an [`io::Error`] if a directory cannot be read. Faulty files
    /// are not an error; they are listed in [`Catalog::refused`].
    pub fn load(directory: &Path) -> Result<Self, io::Error> {
        let mut paths = Vec::new();
        let mut directories = vec![directory.to_owned()];
        while let Some(directory) = directories.pop() {
            for entry in fs::read_dir(directory)? {
                let entry = entry?;
                let path = entry.path();
                // Links to directories are not followed; they could form a circle.
                if entry.file_type()?.is_dir() {
                    directories.push(path);
                } else if path.extension().is_some_and(|found| found == EXTENSION) {
                    paths.push(path);
                }
            }
        }
        // The order of a directory is arbitrary, that of messages must not be.
        paths.sort();
        let mut catalog = Self::default();
        for path in paths {
            let loaded = Ruleset::load(&path).and_then(|ruleset| catalog.check_overlap(ruleset));
            match loaded {
                Ok(ruleset) => catalog.rulesets.push(ruleset),
                Err(error) => catalog.refused.push((path, error)),
            }
        }
        catalog
            .rulesets
            .sort_by(|one, other| key(one).cmp(&key(other)));
        Ok(catalog)
    }

    /// On every day, at most one version of a ruleset applies.
    fn check_overlap(&self, ruleset: Ruleset) -> Result<Ruleset, LoadError> {
        let overlapping = self.rulesets.iter().find(|other| {
            other.header.id == ruleset.header.id
                && (other.is_valid_on(ruleset.header.valid_from)
                    || ruleset.is_valid_on(other.header.valid_from))
        });
        match overlapping {
            Some(other) => Err(LoadError::Overlapping {
                version: ruleset.version(),
                other: other.version(),
            }),
            None => Ok(ruleset),
        }
    }
}

fn key(ruleset: &Ruleset) -> (&str, chrono::NaiveDate) {
    (&ruleset.header.id, ruleset.header.valid_from)
}
