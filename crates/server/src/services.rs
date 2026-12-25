//! The loaded rulesets, by service and version.

use chrono::NaiveDate;
use fachverfahren_rules::Ruleset;

/// All versions of all services.
#[derive(Debug)]
pub struct ServiceCatalog {
    /// Sorted by first day of validity.
    rulesets: Vec<Ruleset>,
}

impl ServiceCatalog {
    /// Takes over loaded rulesets; versions of a service must not overlap.
    #[must_use]
    pub fn new(mut rulesets: Vec<Ruleset>) -> Self {
        rulesets.sort_by_key(|ruleset| ruleset.header.valid_from);
        Self { rulesets }
    }

    /// Identifiers of all services, each once.
    pub(crate) fn ids(&self) -> Vec<&str> {
        let mut ids: Vec<&str> = self
            .rulesets
            .iter()
            .map(|one| one.header.id.as_str())
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    /// The services that depend on the day of the request.
    pub(crate) fn with_as_of(&self) -> Vec<&str> {
        let newest = self.ids().into_iter().filter_map(|id| self.newest(id));
        newest
            .filter(|one| !one.has_version_date())
            .map(|one| one.header.id.as_str())
            .collect()
    }

    /// All versions of a service, oldest first.
    pub(crate) fn versions(&self, service: &str) -> impl DoubleEndedIterator<Item = &Ruleset> {
        self.rulesets
            .iter()
            .filter(move |one| one.header.id == service)
    }

    /// One version of each service: the one valid today, or else the newest.
    pub(crate) fn current(&self, today: NaiveDate) -> Vec<&Ruleset> {
        self.ids()
            .into_iter()
            .filter_map(|id| self.valid_on(id, today).or_else(|| self.newest(id)))
            .collect()
    }

    pub(crate) fn newest(&self, service: &str) -> Option<&Ruleset> {
        self.versions(service).next_back()
    }

    pub(crate) fn valid_on(&self, service: &str, day: NaiveDate) -> Option<&Ruleset> {
        self.versions(service).find(|one| one.is_valid_on(day))
    }
}
