//! Whole imports with an invented service.
#![cfg(test)]

use std::cell::RefCell;
use std::path::PathBuf;

use chrono::{DateTime, Utc};
use fachverfahren_import::{Description, Import, ImportError, Query, Service};
use rusqlite::Connection;
use serde_json::{Value, json};

const DESCRIPTION: &str = "
language: geo-import/1
source: { id: trees, title: Trees, licence: free, attribution: Town, crs: 25832, wfs: https://example.org/wfs }
layers:
  - { name: tree, type: t:tree, filter: town = 1, key: [id], fields: { kind: art, height: hoehe }, search: [kind] }
  - { name: care, type: t:care, linked: { field: tree_id, layer: tree }, key: [tree_id, day], fields: { day: day } }
";

/// Sends at most `page` objects at once, whatever is asked for.
struct Trees {
    trees: Vec<Value>,
    claimed: Option<usize>,
    page: usize,
    queries: RefCell<Vec<Query>>,
}

impl Trees {
    fn new(count: usize) -> Self {
        let tree = |id: usize| {
            json!({
                "geometry": {"type": "Point", "coordinates": [id, 10]},
                "properties": {"id": format!("t'{id}"), "art": if id == 0 { "Eiche" } else { "Linde" }, "hoehe": 7.5},
            })
        };
        Self {
            trees: (0..count).map(tree).collect(),
            claimed: Some(count),
            page: 2,
            queries: RefCell::default(),
        }
    }
}

impl Service for Trees {
    fn fetch(&self, query: &Query) -> Result<Vec<u8>, ImportError> {
        self.queries.borrow_mut().push(query.clone());
        let answer = if query.type_name == "t:tree" {
            let page: Vec<&Value> = self
                .trees
                .iter()
                .skip(query.start)
                .take(self.page)
                .collect();
            json!({
                "features": page,
                "numberMatched": self.claimed,
                "crs": {"properties": {"name": "urn:ogc:def:crs:EPSG::25832"}},
            })
        } else {
            let care =
                json!({"geometry": null, "properties": {"tree_id": "t'0", "day": "2026-05-01"}});
            json!({"features": [care], "numberMatched": 1, "crs": null})
        };
        Ok(answer.to_string().into_bytes())
    }
}

/// A folder of its own for each test, removed afterwards.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let name = format!("fachverfahren-import-{name}-{}", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

fn run(description: &str, service: &Trees, folder: &Folder) -> Result<Connection, ImportError> {
    let target = folder.0.join("trees.gpkg");
    let import = Import {
        description: &Description::parse(description)?,
        folder: &folder.0,
        service,
        now: "2026-12-26T12:00:00Z".parse::<DateTime<Utc>>().unwrap(),
    };
    import.run(&target)?;
    Ok(Connection::open(target).unwrap())
}

fn one<T: rusqlite::types::FromSql>(file: &Connection, sql: &str) -> T {
    file.query_row(sql, [], |row| row.get(0)).unwrap()
}

#[test]
fn all_pages_and_links_arrive_in_a_geopackage() {
    let (folder, service) = (Folder::new("pages"), Trees::new(5));
    let file = run(DESCRIPTION, &service, &folder).unwrap();
    assert_eq!(one::<i64>(&file, "PRAGMA application_id"), 0x4750_4B47);
    let count = "SELECT objects FROM import_layer WHERE name = 'tree'";
    assert_eq!(one::<i64>(&file, count), 5);
    let oak = "SELECT key || fields FROM feature JOIN feature_search ON feature_id = id \
               WHERE name = 'kind' AND value = 'Eiche'";
    assert_eq!(
        one::<String>(&file, oak),
        r#"t'0{"height":7.5,"kind":"Eiche"}"#
    );
    let near = "SELECT count(*) FROM feature_box WHERE max_x >= 1.5 AND min_x <= 3.5";
    assert_eq!(one::<i64>(&file, near), 2);
    let extent = "SELECT min_x || ' ' || max_x || ' ' || last_change FROM gpkg_contents";
    assert_eq!(
        one::<String>(&file, extent),
        "0.0 4.0 2026-12-26T12:00:00.000Z"
    );
    let care = "SELECT key FROM feature WHERE layer = 'care' AND geometry IS NULL";
    assert_eq!(one::<String>(&file, care), "t'0/2026-05-01");

    let queries = service.queries.borrow();
    let starts: Vec<usize> = queries.iter().map(|query| query.start).collect();
    assert_eq!(starts, [0, 2, 4, 0]);
    let link = queries[3].filter.as_deref().unwrap();
    assert!(link.starts_with("tree_id IN ('t''0','t''1',"), "{link}");
}

#[test]
fn a_failed_import_keeps_the_previous_file() {
    let folder = Folder::new("failed");
    run(DESCRIPTION, &Trees::new(3), &folder).unwrap();
    let with = |change: &dyn Fn(&mut Trees)| {
        let mut service = Trees::new(4);
        change(&mut service);
        service
    };
    let set = |service: &mut Trees, path: &str, value: Value| {
        *service.trees[1].pointer_mut(path).unwrap() = value;
    };
    for (service, expected) in [
        (with(&|one| one.claimed = Some(6)), "names 6 objects"),
        (with(&|one| one.trees.clear()), "names 4 objects"),
        (with(&|one| *one = Trees::new(0)), "no objects"),
        (
            with(&|one| set(one, "/properties/id", json!("t'0"))),
            "appears twice",
        ),
        (
            with(&|one| set(one, "/properties", json!({"id": 1, "art": "x"}))),
            "no field `hoehe`",
        ),
        (
            with(&|one| set(one, "/geometry/type", json!("Circle"))),
            "Circle",
        ),
    ] {
        let error = run(DESCRIPTION, &service, &folder).unwrap_err();
        assert!(error.to_string().contains(expected), "{expected}: {error}");
        let file = Connection::open(folder.0.join("trees.gpkg")).unwrap();
        let count = "SELECT objects FROM import_layer WHERE name = 'tree'";
        assert_eq!(one::<i64>(&file, count), 3);
    }
}

#[test]
fn a_service_may_not_say_how_many_objects_there_are() {
    let folder = Folder::new("unknown");
    let service = Trees {
        claimed: None,
        ..Trees::new(4)
    };
    let file = run(DESCRIPTION, &service, &folder).unwrap();
    let count = "SELECT count(*) FROM feature WHERE layer = 'tree'";
    assert_eq!(one::<i64>(&file, count), 4);
}

#[test]
fn files_are_imported_without_a_service() {
    let folder = Folder::new("files");
    let description = "
language: geo-import/1
source: { id: a, title: A, licence: free, attribution: Town, crs: 25832 }
layers: [{ name: zone, file: zones.json, key: [nr], fields: { price: wert } }]
";
    let zones = |crs: &str| {
        let area = json!({"type": "Polygon", "coordinates": [[[0, 0], [1, 0], [1, 1], [0, 0]]]});
        let zone = json!({"geometry": area, "properties": {"nr": 41, "wert": 185}});
        let crs = json!({"properties": {"name": crs}});
        json!({"type": "FeatureCollection", "crs": crs, "features": [zone]}).to_string()
    };
    let file = folder.0.join("zones.json");
    std::fs::write(&file, zones("EPSG:25832")).unwrap();
    let result = run(description, &Trees::new(0), &folder).unwrap();
    let zone = "SELECT key || fields FROM feature";
    assert_eq!(one::<String>(&result, zone), r#"41{"price":185}"#);

    std::fs::write(&file, zones("urn:ogc:def:crs:OGC:1.3:CRS84")).unwrap();
    let error = run(description, &Trees::new(0), &folder).unwrap_err();
    assert!(error.to_string().contains("not in EPSG:25832"), "{error}");
}
