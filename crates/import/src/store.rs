//! The target file: a `GeoPackage`, which is an `SQLite` database that
//! geographic programs such as QGIS open as well.
//!
//! All layers share one table, so that no name from a description becomes part
//! of an SQL statement.

use std::path::Path;

use rusqlite::{Connection, Transaction, params};
use serde_json::Value;

use crate::collection::{Feature, text_of};
use crate::description::{Layer, Source};
use crate::error::ImportError;
use crate::geometry::Bounds;

/// `GPKG` as a number marks the file as a `GeoPackage` of version 1.3.
const SCHEMA_SQL: &str = r"
PRAGMA application_id = 1196444487;
PRAGMA user_version = 10300;
CREATE TABLE gpkg_spatial_ref_sys (
  srs_name TEXT NOT NULL,
  srs_id INTEGER PRIMARY KEY,
  organization TEXT NOT NULL,
  organization_coordsys_id INTEGER NOT NULL,
  definition TEXT NOT NULL,
  description TEXT
);
INSERT INTO gpkg_spatial_ref_sys VALUES
  ('Undefined cartesian', -1, 'NONE', -1, 'undefined', NULL),
  ('Undefined geographic', 0, 'NONE', 0, 'undefined', NULL),
  ('WGS 84', 4326, 'EPSG', 4326, 'undefined', NULL);
CREATE TABLE gpkg_contents (
  table_name TEXT NOT NULL PRIMARY KEY,
  data_type TEXT NOT NULL,
  identifier TEXT UNIQUE,
  description TEXT DEFAULT '',
  last_change DATETIME NOT NULL,
  min_x DOUBLE,
  min_y DOUBLE,
  max_x DOUBLE,
  max_y DOUBLE,
  srs_id INTEGER REFERENCES gpkg_spatial_ref_sys(srs_id)
);
CREATE TABLE gpkg_geometry_columns (
  table_name TEXT NOT NULL UNIQUE REFERENCES gpkg_contents(table_name),
  column_name TEXT NOT NULL,
  geometry_type_name TEXT NOT NULL,
  srs_id INTEGER NOT NULL REFERENCES gpkg_spatial_ref_sys(srs_id),
  z TINYINT NOT NULL,
  m TINYINT NOT NULL,
  PRIMARY KEY (table_name, column_name)
);
CREATE TABLE feature (
  id INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL,
  layer TEXT NOT NULL,
  key TEXT NOT NULL,
  fields TEXT NOT NULL,
  geometry GEOMETRY,
  UNIQUE (layer, key)
);
CREATE VIRTUAL TABLE feature_box USING rtree(id, min_x, max_x, min_y, max_y);
CREATE TABLE feature_search (
  layer TEXT NOT NULL,
  name TEXT NOT NULL,
  value TEXT NOT NULL,
  feature_id INTEGER NOT NULL REFERENCES feature(id),
  PRIMARY KEY (layer, name, value, feature_id)
) WITHOUT ROWID;
CREATE TABLE import_source (
  id TEXT NOT NULL,
  title TEXT NOT NULL,
  origin TEXT,
  licence TEXT NOT NULL,
  attribution TEXT NOT NULL,
  imported_at TEXT NOT NULL
);
CREATE TABLE import_layer (
  name TEXT NOT NULL PRIMARY KEY,
  origin TEXT NOT NULL,
  filter TEXT,
  objects INTEGER NOT NULL
);
";

const INSERT_CRS_SQL: &str = r"
INSERT OR IGNORE INTO gpkg_spatial_ref_sys
  (srs_name, srs_id, organization, organization_coordsys_id, definition)
VALUES
  (?1, ?2, 'EPSG', ?2, 'undefined')
";

const INSERT_SOURCE_SQL: &str = r"
INSERT INTO import_source
  (id, title, origin, licence, attribution, imported_at)
VALUES
  (?, ?, ?, ?, ?, ?)
";

const INSERT_CONTENTS_SQL: &str = r"
INSERT INTO gpkg_contents
  (table_name, data_type, identifier, description, last_change, min_x, min_y, max_x, max_y, srs_id)
VALUES
  ('feature', 'features', ?, ?, ?, ?, ?, ?, ?, ?)
";

const INSERT_GEOMETRY_COLUMN_SQL: &str = r"
INSERT INTO gpkg_geometry_columns
VALUES
  ('feature', 'geometry', 'GEOMETRY', ?, 0, 0)
";

const INSERT_FEATURE_SQL: &str = r"
INSERT INTO feature
  (layer, key, fields, geometry)
VALUES
  (?, ?, ?, ?)
";

const INSERT_BOX_SQL: &str = r"
INSERT INTO feature_box
VALUES
  (?, ?, ?, ?, ?)
";

const INSERT_SEARCH_SQL: &str = r"
INSERT INTO feature_search
  (layer, name, value, feature_id)
VALUES
  (?, ?, ?, ?)
";

const INSERT_LAYER_SQL: &str = r"
INSERT INTO import_layer
  (name, origin, filter, objects)
VALUES
  (?, ?, ?, ?)
";

/// Writes a new file in one transaction.
pub(crate) struct Store<'a> {
    transaction: Transaction<'a>,
    bounds: Option<Bounds>,
}

impl<'a> Store<'a> {
    pub(crate) fn create(connection: &'a mut Connection) -> Result<Self, ImportError> {
        connection.execute_batch(SCHEMA_SQL)?;
        Ok(Self {
            transaction: connection.transaction()?,
            bounds: None,
        })
    }

    pub(crate) fn add(&mut self, layer: &Layer, feature: &Feature) -> Result<(), ImportError> {
        let fields = Value::Object(feature.fields.clone()).to_string();
        let blob = feature.geometry.as_ref().map(|geometry| &geometry.blob);
        self.transaction
            .prepare(INSERT_FEATURE_SQL)?
            .execute(params![layer.name, feature.key, fields, blob])
            .map_err(|error| match error.sqlite_error_code() {
                Some(rusqlite::ErrorCode::ConstraintViolation) => ImportError::Data {
                    layer: layer.name.clone(),
                    problem: format!("the key {} appears twice", feature.key),
                },
                _ => error.into(),
            })?;
        let id = self.transaction.last_insert_rowid();
        if let Some(geometry) = &feature.geometry {
            let new = geometry.bounds;
            let limits = params![id, new.min_x, new.max_x, new.min_y, new.max_y];
            self.transaction.prepare(INSERT_BOX_SQL)?.execute(limits)?;
            self.bounds = Some(self.bounds.map_or(new, |old| old.around(new)));
        }
        let mut insert = self.transaction.prepare(INSERT_SEARCH_SQL)?;
        for name in &layer.search {
            if let Some(value) = feature.fields.get(name).and_then(text_of) {
                insert.execute(params![layer.name, name, value, id])?;
            }
        }
        Ok(())
    }

    pub(crate) fn finish_layer(&self, layer: &Layer, objects: usize) -> Result<(), ImportError> {
        let origin = layer.type_name.as_ref().or(layer.file.as_ref());
        let objects = i64::try_from(objects).unwrap_or(i64::MAX);
        let values = params![layer.name, origin, layer.filter, objects];
        self.transaction.execute(INSERT_LAYER_SQL, values)?;
        Ok(())
    }

    /// `time` is in UTC as in `2026-12-26T15:00:00Z`.
    pub(crate) fn finish(self, source: &Source, time: &str) -> Result<(), ImportError> {
        let transaction = &self.transaction;
        let name = format!("EPSG:{}", source.crs);
        transaction.execute(INSERT_CRS_SQL, params![name, source.crs])?;
        transaction.execute(
            INSERT_CONTENTS_SQL,
            params![
                source.title,
                source.attribution,
                time,
                self.bounds.map(|bounds| bounds.min_x),
                self.bounds.map(|bounds| bounds.min_y),
                self.bounds.map(|bounds| bounds.max_x),
                self.bounds.map(|bounds| bounds.max_y),
                source.crs,
            ],
        )?;
        transaction.execute(INSERT_GEOMETRY_COLUMN_SQL, [source.crs])?;
        let values = params![
            source.id,
            source.title,
            source.wfs,
            source.licence,
            source.attribution,
            time
        ];
        transaction.execute(INSERT_SOURCE_SQL, values)?;
        self.transaction.commit()?;
        Ok(())
    }
}

/// Opens an empty file for a [`Store`].
pub(crate) fn open(path: &Path) -> Result<Connection, ImportError> {
    Ok(Connection::open(path)?)
}
