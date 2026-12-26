//! Loads the semantic model and the registers bound to it.
//!
//! The registers are local copies written by `fachverfahren-import`. The files
//! are only read.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use chrono::{DateTime, NaiveDate};
use fachverfahren_expr::{Unit, Value as ExprValue};
use fachverfahren_rules::{FieldType, Input, Ruleset, comparable_text};
use rusqlite::{Connection, OpenFlags};
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::register::{Finder, Object, Register};

const MODEL_FILE: &str = "model.yaml";
const MODEL_LANGUAGE: &str = "semantic-model/1";
const REGISTER_LANGUAGE: &str = "register/1";
const EXTENSION: &str = "yaml";

const SELECT_SOURCE_SQL: &str = r"
SELECT
  attribution, imported_at
FROM
  import_source
";

const SELECT_FEATURES_SQL: &str = r"
SELECT
  key, fields
FROM
  feature
WHERE
  layer = ?
ORDER BY
  id
";

/// Why a register or the model cannot be used.
#[derive(Debug, thiserror::Error)]
pub enum RegisterError {
    /// A file could not be read.
    #[error("cannot read {path}: {source}")]
    Read {
        /// The file.
        path: PathBuf,
        /// The cause.
        source: io::Error,
    },
    /// A file is no valid YAML or has unknown or missing keys.
    #[error("malformed: {0}")]
    Malformed(#[from] yaml_serde::Error),
    /// The copy of the register is missing or damaged.
    #[error("cannot read the data: {0}")]
    Data(#[from] rusqlite::Error),
    /// The description does not fit the model or the data.
    #[error("{0}")]
    Invalid(String),
}

/// The semantic model with all usable registers.
#[derive(Debug, Default)]
pub struct Registers {
    model: BTreeMap<String, BTreeMap<String, Kind>>,
    registers: Vec<Register>,
    /// Descriptions of registers that cannot be used, with the reason.
    pub refused: Vec<(PathBuf, RegisterError)>,
}

/// What an attribute holds.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Kind {
    Text,
    Quantity(Unit),
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ModelSpec {
    language: String,
    objects: BTreeMap<String, ObjectSpec>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ObjectSpec {
    #[serde(rename = "description")]
    _description: String,
    attributes: BTreeMap<String, AttributeSpec>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AttributeSpec {
    #[serde(rename = "type")]
    kind: String,
    unit: Option<String>,
    #[serde(rename = "description")]
    _description: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RegisterSpec {
    language: String,
    register: HeadSpec,
    object: String,
    layer: String,
    /// Fields of the layer by attribute.
    attributes: BTreeMap<String, String>,
    statement: String,
    find_by: Vec<FinderSpec>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct HeadSpec {
    title: String,
    file: PathBuf,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FinderSpec {
    layer: String,
    name: String,
    number: String,
    through: Option<ThroughSpec>,
    #[serde(default)]
    endings: BTreeMap<String, String>,
    #[serde(default)]
    cues: Vec<String>,
    #[serde(default)]
    skip: Vec<String>,
}

/// A layer that links the layer searched to the objects.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ThroughSpec {
    layer: String,
    from: String,
    to: String,
}

type Features = Vec<(String, Map<String, Value>)>;

impl Registers {
    /// Loads `model.yaml` and the registers described next to it. Without
    /// that directory there are none.
    ///
    /// # Errors
    ///
    /// Returns a [`RegisterError`] if the directory or the model is faulty.
    /// Registers that cannot be used are listed in [`Registers::refused`].
    pub fn load(directory: &Path) -> Result<Self, RegisterError> {
        let read = |source| RegisterError::Read {
            path: directory.to_owned(),
            source,
        };
        let entries = match fs::read_dir(directory) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            entries => entries.map_err(read)?,
        };
        let mut paths = Vec::new();
        for entry in entries {
            let path = entry.map_err(read)?.path();
            let is_yaml = path.extension().is_some_and(|found| found == EXTENSION);
            if is_yaml && path.file_name().is_some_and(|name| name != MODEL_FILE) {
                paths.push(path);
            }
        }
        // The order of a directory is arbitrary, that of messages must not be.
        paths.sort();
        let mut registers = Self {
            model: model(&read_text(&directory.join(MODEL_FILE))?)?,
            ..Self::default()
        };
        for path in paths {
            match registers.open(&path) {
                Ok(register) => registers.registers.push(register),
                Err(error) => registers.refused.push((path, error)),
            }
        }
        Ok(registers)
    }

    /// Title and number of objects of every usable register.
    pub fn overview(&self) -> impl Iterator<Item = (&str, usize)> {
        let registers = self.registers.iter();
        registers.map(|one| (one.title.as_str(), one.objects.len()))
    }

    /// The register that knows a kind of object.
    pub(crate) fn of(&self, object: &str) -> Option<&Register> {
        self.registers.iter().find(|one| one.object == object)
    }

    /// Checks that a ruleset only uses attributes the model has.
    ///
    /// # Errors
    ///
    /// Returns [`RegisterError::Invalid`] for an unknown attribute, or one of
    /// another type.
    pub fn check(&self, ruleset: &Ruleset) -> Result<(), RegisterError> {
        for input in &ruleset.inputs {
            let Input::Field(field) = input else { continue };
            let Some(from) = &field.from_model else {
                continue;
            };
            let object = self.model.get(&from.object);
            let kind = object.and_then(|attributes| attributes.get(&from.attribute));
            let fits = match (kind, &field.kind) {
                (Some(Kind::Text), FieldType::Text { .. }) => true,
                (Some(Kind::Quantity(known)), FieldType::Quantity { unit, .. }) => known == unit,
                (Some(_) | None, _) => false,
            };
            if !fits {
                let (object, attribute) = (&from.object, &from.attribute);
                return Err(RegisterError::Invalid(format!(
                    "inputs.{}: the model has no such attribute {object}.{attribute} of this type",
                    field.name
                )));
            }
        }
        Ok(())
    }

    fn open(&self, path: &Path) -> Result<Register, RegisterError> {
        let spec: RegisterSpec = yaml_serde::from_str(&read_text(path)?)?;
        expect_language(&spec.language, REGISTER_LANGUAGE)?;
        let kinds = self.model.get(&spec.object);
        let kinds = kinds.ok_or_else(|| invalid("object", &spec.object))?;
        if self.of(&spec.object).is_some() {
            let text = format!("another register already knows {}", spec.object);
            return Err(RegisterError::Invalid(text));
        }
        let folder = path.parent().unwrap_or(Path::new("."));
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let file = Connection::open_with_flags(folder.join(&spec.register.file), flags)?;
        let (attribution, as_of) = source(&file)?;

        let features = features(&file, &spec.layer)?;
        let mut objects = Vec::new();
        let mut positions = HashMap::new();
        for (key, fields) in &features {
            // An object that lacks something is of no use to a ruleset.
            if let Some(object) = object(&spec.attributes, kinds, fields)? {
                positions.insert(key.clone(), objects.len());
                objects.push(object);
            }
        }
        if objects.is_empty() {
            return Err(invalid("layer", &spec.layer));
        }
        let mut finders = Vec::new();
        for one in &spec.find_by {
            finders.push(finder(&file, one, &spec.layer, &positions)?);
        }
        let register = Register {
            title: spec.register.title,
            as_of,
            attribution,
            object: spec.object,
            statement: spec.statement,
            objects,
            finders,
        };
        let attributes: BTreeSet<&str> = spec.attributes.keys().map(String::as_str).collect();
        match register.unknown_placeholder(&attributes) {
            Some(name) => Err(invalid("statement", name)),
            None => Ok(register),
        }
    }
}

fn read_text(path: &Path) -> Result<String, RegisterError> {
    fs::read_to_string(path).map_err(|source| RegisterError::Read {
        path: path.to_owned(),
        source,
    })
}

fn invalid(key: &str, value: &str) -> RegisterError {
    RegisterError::Invalid(format!("{key}: unknown or without content: {value}"))
}

fn expect_language(found: &str, expected: &str) -> Result<(), RegisterError> {
    if found == expected {
        return Ok(());
    }
    let text = format!("language: expected {expected}, found {found}");
    Err(RegisterError::Invalid(text))
}

fn model(text: &str) -> Result<BTreeMap<String, BTreeMap<String, Kind>>, RegisterError> {
    let spec: ModelSpec = yaml_serde::from_str(text)?;
    expect_language(&spec.language, MODEL_LANGUAGE)?;
    let mut model = BTreeMap::new();
    for (name, object) in spec.objects {
        let mut attributes = BTreeMap::new();
        for (attribute, spec) in object.attributes {
            let unit = spec.unit.as_deref().map(Unit::parse);
            let kind = match (spec.kind.as_str(), unit) {
                ("text", None) => Kind::Text,
                ("quantity", Some(Some(unit))) => Kind::Quantity(unit),
                _ => return Err(invalid(&format!("{name}.{attribute}"), &spec.kind)),
            };
            attributes.insert(attribute, kind);
        }
        model.insert(name, attributes);
    }
    Ok(model)
}

/// How the source wants to be named, and when it was copied.
fn source(file: &Connection) -> Result<(String, NaiveDate), RegisterError> {
    let (attribution, day): (String, String) =
        file.query_row(SELECT_SOURCE_SQL, [], |row| Ok((row.get(0)?, row.get(1)?)))?;
    let time = DateTime::parse_from_rfc3339(&day).map_err(|_| invalid("imported_at", &day))?;
    Ok((attribution, time.date_naive()))
}

fn features(file: &Connection, layer: &str) -> Result<Features, RegisterError> {
    let mut statement = file.prepare(SELECT_FEATURES_SQL)?;
    let rows = statement.query_map([layer], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut features = Vec::new();
    for row in rows {
        let (key, fields) = row?;
        let fields = serde_json::from_str(&fields).map_err(|_| invalid("feature", &key))?;
        features.push((key, fields));
    }
    if features.is_empty() {
        return Err(invalid("layer", layer));
    }
    Ok(features)
}

/// The value of a field as text; `None` if it is empty.
fn text_of(
    fields: &Map<String, Value>,
    name: &str,
    place: &str,
) -> Result<Option<String>, RegisterError> {
    match fields.get(name) {
        Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.trim().to_owned()).filter(|one| !one.is_empty())),
        Some(Value::Number(number)) => Ok(Some(number.to_string())),
        Some(Value::Bool(_) | Value::Array(_) | Value::Object(_)) | None => {
            Err(invalid(place, name))
        }
    }
}

fn object(
    attributes: &BTreeMap<String, String>,
    kinds: &BTreeMap<String, Kind>,
    fields: &Map<String, Value>,
) -> Result<Option<Object>, RegisterError> {
    let mut object = Object::new();
    for (attribute, field) in attributes {
        let kind = kinds.get(attribute);
        let kind = kind.ok_or_else(|| invalid("attributes", attribute))?;
        let Some(text) = text_of(fields, field, "attributes")? else {
            return Ok(None);
        };
        let value = match kind {
            Kind::Text => ExprValue::Text(text),
            Kind::Quantity(unit) => {
                let number: Decimal = text.parse().map_err(|_| invalid(attribute, &text))?;
                ExprValue::Quantity(number, unit.clone())
            }
        };
        object.insert(attribute.clone(), value);
    }
    Ok(Some(object))
}

fn finder(
    file: &Connection,
    spec: &FinderSpec,
    layer: &str,
    positions: &HashMap<String, usize>,
) -> Result<Finder, RegisterError> {
    let comparable = |words: &[String]| words.iter().map(|word| comparable_text(word)).collect();
    let mut finder = Finder::new(
        comparable(&spec.cues),
        comparable(&spec.skip),
        spec.endings.clone(),
    );
    // Objects by the key of the layer that is searched.
    let mut linked: HashMap<String, Vec<usize>> = HashMap::new();
    if let Some(through) = &spec.through {
        for (_, fields) in features(file, &through.layer)? {
            let from = text_of(&fields, &through.from, "through")?;
            let to = text_of(&fields, &through.to, "through")?;
            // Links may lead to other objects as well, such as buildings.
            let position = to.and_then(|to| positions.get(&to));
            if let (Some(from), Some(position)) = (from, position) {
                linked.entry(from).or_default().push(*position);
            }
        }
    } else if spec.layer == layer {
        linked.extend(positions.iter().map(|(key, one)| (key.clone(), vec![*one])));
    } else {
        return Err(RegisterError::Invalid(format!(
            "find_by: {} needs `through`",
            spec.layer
        )));
    }
    for (key, fields) in features(file, &spec.layer)? {
        let name = text_of(&fields, &spec.name, "find_by")?;
        let number = text_of(&fields, &spec.number, "find_by")?;
        // Some have no number, such as fields outside of the town.
        let (Some(name), Some(number)) = (name, number) else {
            continue;
        };
        for object in linked.get(&key).into_iter().flatten() {
            finder.add(&name, &number, *object);
        }
    }
    Ok(finder)
}
