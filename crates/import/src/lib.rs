//! Copies objects with their location into a local file.
//!
//! A YAML description says which kinds of objects to fetch, from a Web Feature
//! Service or from `GeoJSON` files, and which of their fields to keep. Nothing
//! here knows what the objects are.

#![forbid(unsafe_code)]

mod collection;
mod description;
mod error;
mod geometry;
mod service;
mod store;

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use chrono::{DateTime, SecondsFormat, Utc};

use collection::{Collection, Feature};
pub use description::{Description, Layer, Link, Source};
pub use error::ImportError;
pub use service::{Query, Service, Wfs};
use store::Store;

/// Objects per request.
const PAGE_SIZE: usize = 2000;
/// Keys per request; more would exceed what servers accept as an address.
const LINKS_PER_REQUEST: usize = 200;
/// Bounds a mistake in a filter.
const MAX_OBJECTS: usize = 1_000_000;

/// An import with everything it depends on.
pub struct Import<'a> {
    /// What to import.
    pub description: &'a Description,
    /// The folder to which the files of the description are relative.
    pub folder: &'a Path,
    /// Answers for all layers with a type.
    pub service: &'a dyn Service,
    /// The current time.
    pub now: DateTime<Utc>,
}

impl Import<'_> {
    /// Writes the target file and returns the number of objects per layer.
    ///
    /// An existing file is only replaced once everything has been read.
    ///
    /// # Errors
    ///
    /// Returns an error if the source does not answer, if its data is not as
    /// described or incomplete, or if the file cannot be written.
    pub fn run(&self, target: &Path) -> Result<Vec<(String, usize)>, ImportError> {
        let mut name = target.as_os_str().to_owned();
        name.push(".part");
        let part = PathBuf::from(name);
        let at = |path: &Path| {
            let path = path.to_owned();
            move |source| ImportError::File { path, source }
        };
        match fs::remove_file(&part) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(at(&part)(error)),
            Ok(()) | Err(_) => {}
        }
        let counts = self.write(&part)?;
        fs::rename(&part, target).map_err(at(target))?;
        Ok(counts)
    }

    fn write(&self, path: &Path) -> Result<Vec<(String, usize)>, ImportError> {
        let mut connection = store::open(path)?;
        let mut store = Store::create(&mut connection)?;
        let mut keys: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        let mut counts = Vec::new();
        for layer in &self.description.layers {
            let features = self.features(layer, &keys)?;
            if features.is_empty() {
                return Err(wrong(layer, "there are no objects".to_owned()));
            }
            for feature in &features {
                store.add(layer, feature)?;
            }
            store.finish_layer(layer, features.len())?;
            counts.push((layer.name.clone(), features.len()));
            let found = features.into_iter().map(|feature| feature.key).collect();
            keys.insert(&layer.name, found);
        }
        let time = self.now.to_rfc3339_opts(SecondsFormat::Millis, true);
        store.finish(&self.description.source, &time)?;
        Ok(counts)
    }

    fn features(
        &self,
        layer: &Layer,
        keys: &BTreeMap<&str, Vec<String>>,
    ) -> Result<Vec<Feature>, ImportError> {
        if let Some(file) = &layer.file {
            let path = self.folder.join(file);
            let text = fs::read(&path).map_err(|source| ImportError::File { path, source })?;
            let crs = self.description.source.crs;
            return Ok(Collection::read(&text, layer, crs)?.features);
        }
        let Some(link) = &layer.linked else {
            return self.pages(layer, layer.filter.clone());
        };
        let linked = keys.get(link.layer.as_str()).map(Vec::as_slice);
        let mut features = Vec::new();
        for keys in linked.unwrap_or_default().chunks(LINKS_PER_REQUEST) {
            let keys: Vec<String> = keys.iter().map(|key| quoted(key)).collect();
            let among = format!("{} IN ({})", link.field, keys.join(","));
            let filter = match &layer.filter {
                Some(filter) => format!("({filter}) AND {among}"),
                None => among,
            };
            features.extend(self.pages(layer, Some(filter))?);
        }
        Ok(features)
    }

    /// Fetches all pages and checks that none is missing.
    fn pages(&self, layer: &Layer, filter: Option<String>) -> Result<Vec<Feature>, ImportError> {
        let crs = self.description.source.crs;
        let mut query = Query {
            type_name: layer.type_name.clone().unwrap_or_default(),
            filter,
            sort_by: layer.key.join(","),
            start: 0,
            count: PAGE_SIZE,
            crs,
        };
        let mut features = Vec::new();
        loop {
            let page = Collection::read(&self.service.fetch(&query)?, layer, crs)?;
            let is_last = page.features.is_empty();
            features.extend(page.features);
            if features.len() > MAX_OBJECTS {
                let problem = format!("more than {MAX_OBJECTS} objects; the filter is too wide");
                return Err(wrong(layer, problem));
            }
            match page.matched {
                Some(matched) if features.len() == matched => return Ok(features),
                Some(matched) if is_last || features.len() > matched => {
                    let found = features.len();
                    let problem = format!("the service names {matched} objects, but sent {found}");
                    return Err(wrong(layer, problem));
                }
                None if is_last => return Ok(features),
                Some(_) | None => query.start = features.len(),
            }
        }
    }
}

/// A text in CQL.
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

fn wrong(layer: &Layer, problem: String) -> ImportError {
    ImportError::Data {
        layer: layer.name.clone(),
        problem,
    }
}
