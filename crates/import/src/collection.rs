//! Reads the objects of a `GeoJSON` answer or file.

use serde_json::{Map, Value};

use crate::description::Layer;
use crate::error::ImportError;
use crate::geometry::Geometry;

/// How much of an unexpected answer an error shows.
const SHOWN_CHARACTERS: usize = 300;

/// An object with the fields to keep.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Feature {
    pub(crate) key: String,
    pub(crate) fields: Map<String, Value>,
    pub(crate) geometry: Option<Geometry>,
}

/// One answer of a service, or a whole file.
#[derive(Debug)]
pub(crate) struct Collection {
    pub(crate) features: Vec<Feature>,
    /// How many there are in total, if the service says so.
    pub(crate) matched: Option<usize>,
}

impl Collection {
    pub(crate) fn read(text: &[u8], layer: &Layer, crs: i32) -> Result<Self, ImportError> {
        let content: Value = serde_json::from_slice(text).map_err(|source| {
            let start = String::from_utf8_lossy(text);
            ImportError::NoJson {
                layer: layer.name.clone(),
                source,
                start: start.chars().take(SHOWN_CHARACTERS).collect(),
            }
        })?;
        Self::convert(&content, layer, crs).map_err(|problem| ImportError::Data {
            layer: layer.name.clone(),
            problem,
        })
    }

    fn convert(content: &Value, layer: &Layer, crs: i32) -> Result<Self, String> {
        let features = content.get("features").and_then(Value::as_array);
        let features = features.ok_or("the answer has no list `features`")?;
        check_crs(content, crs)?;
        let matched = content.get("numberMatched").and_then(Value::as_u64);
        Ok(Self {
            features: features
                .iter()
                .map(|feature| Feature::convert(feature, layer, crs))
                .collect::<Result<_, _>>()?,
            matched: matched.and_then(|number| usize::try_from(number).ok()),
        })
    }
}

/// Coordinates in another system would look valid, but lie elsewhere.
fn check_crs(content: &Value, crs: i32) -> Result<(), String> {
    let Some(name) = content.pointer("/crs/properties/name") else {
        return Ok(());
    };
    let name = name.as_str().unwrap_or_default();
    let code = name.rsplit([':', '/']).next().unwrap_or_default();
    if code == crs.to_string() {
        Ok(())
    } else {
        Err(format!("the coordinates are in {name}, not in EPSG:{crs}"))
    }
}

impl Feature {
    fn convert(feature: &Value, layer: &Layer, crs: i32) -> Result<Self, String> {
        let properties = feature.get("properties").and_then(Value::as_object);
        let properties = properties.ok_or("an object has no `properties`")?;
        // A renamed field in the source must not pass as an empty one.
        let field = |name: &String| {
            let value = properties.get(name);
            value.ok_or_else(|| format!("the source has no field `{name}`"))
        };
        let mut key = Vec::new();
        for name in &layer.key {
            let part = text_of(field(name)?);
            key.push(part.ok_or_else(|| format!("the key field `{name}` is empty"))?);
        }
        let mut fields = Map::new();
        for (name, source) in &layer.fields {
            fields.insert(name.clone(), field(source)?.clone());
        }
        let geometry = feature.get("geometry").filter(|one| !one.is_null());
        let key = key.join("/");
        let geometry = geometry
            .map(|geometry| Geometry::encode(geometry, crs))
            .transpose()
            .map_err(|problem| format!("object {key}: {problem}"))?;
        Ok(Self {
            key,
            fields,
            geometry,
        })
    }
}

/// A single value as text; nothing for what is empty or composite.
pub(crate) fn text_of(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()).filter(|text| !text.is_empty()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(value) => Some(value.to_string()),
        Value::Null | Value::Array(_) | Value::Object(_) => None,
    }
}
