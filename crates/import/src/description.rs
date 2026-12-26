//! The YAML file that says what to import.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

use crate::error::ImportError;

/// The only version of the format.
const LANGUAGE: &str = "geo-import/1";

/// A source with the layers to copy from it.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Description {
    language: String,
    /// Where the data comes from.
    pub source: Source,
    /// The kinds of objects, in the order in which they are fetched.
    pub layers: Vec<Layer>,
}

/// Where the data comes from and under which terms.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    /// Short name of the source.
    pub id: String,
    /// Name for people.
    pub title: String,
    /// The licence of the data.
    pub licence: String,
    /// The note the licence asks for.
    pub attribution: String,
    /// EPSG code of the coordinates.
    pub crs: i32,
    /// Address of a Web Feature Service; not needed for files.
    pub wfs: Option<String>,
}

/// One kind of object.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layer {
    /// The name in the target file.
    pub name: String,
    /// The type name of the service.
    #[serde(rename = "type")]
    pub type_name: Option<String>,
    /// A `GeoJSON` file, relative to the description.
    pub file: Option<String>,
    /// Restricts what the service returns, in CQL.
    pub filter: Option<String>,
    /// Only objects that refer to those of an earlier layer.
    pub linked: Option<Link>,
    /// The fields of the source that together identify an object.
    pub key: Vec<String>,
    /// The fields to keep: the name in the target file and the one in the source.
    pub fields: BTreeMap<String, String>,
    /// The kept fields by which objects can be found quickly.
    #[serde(default)]
    pub search: Vec<String>,
}

/// A field whose value is the key of an object in another layer.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Link {
    /// The field in the source.
    pub field: String,
    /// The earlier layer.
    pub layer: String,
}

impl Description {
    /// Reads and checks a description.
    ///
    /// # Errors
    ///
    /// Returns an error if the text is malformed or contradicts itself.
    pub fn parse(text: &str) -> Result<Self, ImportError> {
        let description: Self = yaml_serde::from_str(text)?;
        description.check()?;
        Ok(description)
    }

    fn check(&self) -> Result<(), ImportError> {
        if self.language != LANGUAGE {
            return Err(wrong("language", format!("must be {LANGUAGE}")));
        }
        if let Some(url) = &self.source.wfs
            && (!url.starts_with("https://") || url.contains('?'))
        {
            let problem = "must start with https:// and have no parameters";
            return Err(wrong("source.wfs", problem));
        }
        if self.source.crs <= 0 {
            return Err(wrong("source.crs", "must be an EPSG code"));
        }
        if self.layers.is_empty() {
            return Err(wrong("layers", "must not be empty"));
        }
        let mut earlier = BTreeMap::new();
        for layer in &self.layers {
            layer
                .check(self.source.wfs.is_some(), &earlier)
                .map_err(|problem| wrong(format!("layers.{}", layer.name), problem))?;
            earlier.insert(layer.name.as_str(), layer.key.len());
        }
        Ok(())
    }
}

impl Layer {
    /// `earlier` has the number of key fields of each layer before this one.
    fn check(&self, has_service: bool, earlier: &BTreeMap<&str, usize>) -> Result<(), String> {
        let is_name = |text: &str| {
            let is_allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_';
            !text.is_empty() && text.chars().all(is_allowed)
        };
        if !is_name(&self.name) || !self.fields.keys().all(|name| is_name(name)) {
            return Err("names consist of a-z, 0-9, and _".to_owned());
        }
        if earlier.contains_key(self.name.as_str()) {
            return Err("the name is used twice".to_owned());
        }
        if self.type_name.is_some() == self.file.is_some() {
            return Err("needs either `type` or `file`".to_owned());
        }
        if self.type_name.is_some() && !has_service {
            return Err("`type` needs `source.wfs`".to_owned());
        }
        if self.file.is_some() && (self.filter.is_some() || self.linked.is_some()) {
            return Err("`filter` and `linked` are only for services".to_owned());
        }
        if self.key.is_empty() || self.fields.is_empty() {
            return Err("needs `key` and `fields`".to_owned());
        }
        if let Some(link) = &self.linked
            && earlier.get(link.layer.as_str()) != Some(&1)
        {
            let problem = "`linked.layer` must be an earlier layer with one key field";
            return Err(problem.to_owned());
        }
        let known: BTreeSet<&String> = self.fields.keys().collect();
        match self.search.iter().find(|name| !known.contains(name)) {
            Some(name) => Err(format!("`search` names the unknown field `{name}`")),
            None => Ok(()),
        }
    }
}

fn wrong(place: impl Into<String>, problem: impl Into<String>) -> ImportError {
    ImportError::Description {
        place: place.into(),
        problem: problem.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID: &str = "
language: geo-import/1
source: { id: a, title: A, licence: L, attribution: N, crs: 25832, wfs: https://example.org/wfs }
layers:
  - { name: place, type: x:place, key: [id], fields: { name: label }, search: [name] }
  - { name: link, type: x:link, linked: { field: to, layer: place }, key: [from, to], fields: { from: from } }
";

    #[test]
    fn contradictions_are_reported_with_their_place() {
        assert!(Description::parse(VALID).is_ok());
        for (old, new, expected) in [
            ("geo-import/1", "geo-import/2", "language"),
            ("https://", "http://", "source.wfs"),
            ("example.org/wfs", "example.org/wfs?a=b", "source.wfs"),
            (", wfs: https://example.org/wfs", "", "source.wfs"),
            ("25832", "0", "source.crs"),
            ("name: place,", "name: Place;,", "a-z"),
            ("name: link,", "name: place,", "twice"),
            ("type: x:place", "type: x:place, file: a.json", "either"),
            ("search: [name]", "search: [label]", "unknown field"),
            ("layer: place", "layer: other", "earlier layer"),
            ("key: [id]", "key: []", "needs `key`"),
        ] {
            assert!(VALID.contains(old), "{old}");
            let error = Description::parse(&VALID.replacen(old, new, 1)).unwrap_err();
            assert!(error.to_string().contains(expected), "{new}: {error}");
        }
    }
}
