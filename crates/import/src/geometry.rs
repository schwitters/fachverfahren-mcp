//! Turns `GeoJSON` geometries into the binary form of a `GeoPackage`.

use serde_json::Value;

/// Little-endian numbers and an envelope with x and y.
const FLAGS: u8 = 0b0000_0011;
const LITTLE_ENDIAN: u8 = 1;

/// The smallest rectangle around a geometry.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Bounds {
    pub(crate) min_x: f64,
    pub(crate) max_x: f64,
    pub(crate) min_y: f64,
    pub(crate) max_y: f64,
}

impl Bounds {
    const EMPTY: Self = Self {
        min_x: f64::INFINITY,
        max_x: f64::NEG_INFINITY,
        min_y: f64::INFINITY,
        max_y: f64::NEG_INFINITY,
    };

    pub(crate) fn around(self, other: Self) -> Self {
        Self {
            min_x: self.min_x.min(other.min_x),
            max_x: self.max_x.max(other.max_x),
            min_y: self.min_y.min(other.min_y),
            max_y: self.max_y.max(other.max_y),
        }
    }
}

/// A geometry as it is stored.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Geometry {
    pub(crate) blob: Vec<u8>,
    pub(crate) bounds: Bounds,
}

impl Geometry {
    /// Encodes a geometry; heights are dropped.
    pub(crate) fn encode(geometry: &Value, crs: i32) -> Result<Self, String> {
        let kind = geometry.get("type").and_then(Value::as_str);
        let coordinates = geometry.get("coordinates");
        let (Some(kind), Some(coordinates)) = (kind, coordinates) else {
            return Err("the geometry has no type or no coordinates".to_owned());
        };
        let mut writer = Writer {
            bytes: Vec::new(),
            bounds: Bounds::EMPTY,
        };
        writer.shape(kind, coordinates)?;
        let bounds = writer.bounds;
        if bounds.min_x > bounds.max_x {
            return Err("the geometry is empty".to_owned());
        }
        let mut blob = vec![b'G', b'P', 0, FLAGS];
        blob.extend(crs.to_le_bytes());
        for limit in [bounds.min_x, bounds.max_x, bounds.min_y, bounds.max_y] {
            blob.extend(limit.to_le_bytes());
        }
        blob.extend(writer.bytes);
        Ok(Self { blob, bounds })
    }
}

/// Writes "well-known binary".
struct Writer {
    bytes: Vec<u8>,
    bounds: Bounds,
}

impl Writer {
    fn shape(&mut self, kind: &str, coordinates: &Value) -> Result<(), String> {
        let code: u32 = match kind {
            "Point" => 1,
            "LineString" => 2,
            "Polygon" => 3,
            "MultiPoint" => 4,
            "MultiLineString" => 5,
            "MultiPolygon" => 6,
            _ => return Err(format!("geometries of type {kind} are not supported")),
        };
        self.bytes.push(LITTLE_ENDIAN);
        self.bytes.extend(code.to_le_bytes());
        match kind {
            "Point" => self.position(coordinates),
            "LineString" => self.each(coordinates, Self::position),
            "Polygon" => self.each(coordinates, |writer, ring| {
                writer.each(ring, Self::position)
            }),
            // The parts are complete shapes themselves, and never nested again.
            _ => {
                let part = kind.trim_start_matches("Multi");
                self.each(coordinates, |writer, one| writer.shape(part, one))
            }
        }
    }

    fn each(
        &mut self,
        list: &Value,
        write: impl Fn(&mut Self, &Value) -> Result<(), String>,
    ) -> Result<(), String> {
        let list = list.as_array().ok_or("a list of coordinates is missing")?;
        let length = u32::try_from(list.len()).map_err(|_| "too many coordinates")?;
        self.bytes.extend(length.to_le_bytes());
        list.iter().try_for_each(|one| write(self, one))
    }

    fn position(&mut self, position: &Value) -> Result<(), String> {
        let number = |index: usize| position.get(index).and_then(Value::as_f64);
        let (Some(x), Some(y)) = (number(0), number(1)) else {
            return Err("a position needs two numbers".to_owned());
        };
        self.bytes.extend(x.to_le_bytes());
        self.bytes.extend(y.to_le_bytes());
        self.bounds = self.bounds.around(Bounds {
            min_x: x,
            max_x: x,
            min_y: y,
            max_y: y,
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_point_has_header_envelope_and_position() {
        let point = json!({"type": "Point", "coordinates": [1.5, -2.0, 300.0]});
        let blob = Geometry::encode(&point, 25832).unwrap().blob;
        let mut expected = b"GP\x00\x03\xe8\x64\x00\x00".to_vec();
        for limit in [1.5_f64, 1.5, -2.0, -2.0] {
            expected.extend(limit.to_le_bytes());
        }
        expected.extend([1, 1, 0, 0, 0]);
        expected.extend(1.5_f64.to_le_bytes());
        expected.extend((-2.0_f64).to_le_bytes());
        assert_eq!(blob, expected);
    }

    #[test]
    fn parts_and_holes_count_for_the_bounds() {
        let area = json!({"type": "MultiPolygon", "coordinates": [
            [[[0, 0], [4, 0], [4, 3], [0, 0]], [[1, 0.5], [2, 0.5], [2, 1], [1, 0.5]]],
            [[[9, 9], [10, 9], [10, 12], [9, 9]]],
        ]});
        let geometry = Geometry::encode(&area, 25832).unwrap();
        let bounds = geometry.bounds;
        let limits = [bounds.min_x, bounds.max_x, bounds.min_y, bounds.max_y];
        assert_eq!(
            limits.map(|limit| limit.to_string()),
            ["0", "10", "0", "12"]
        );
        // Header 40, shape and count 9; two polygons of 9 bytes, three rings
        // of 4, and twelve positions of 16.
        assert_eq!(geometry.blob.len(), 271);
    }

    #[test]
    fn what_is_no_geometry_is_refused() {
        for wrong in [
            json!({"type": "Point"}),
            json!({"type": "Point", "coordinates": [1]}),
            json!({"type": "Point", "coordinates": ["1", "2"]}),
            json!({"type": "Polygon", "coordinates": []}),
            json!({"type": "Polygon", "coordinates": [[1, 2]]}),
            json!({"type": "GeometryCollection", "coordinates": []}),
        ] {
            assert!(Geometry::encode(&wrong, 25832).is_err(), "{wrong}");
        }
    }
}
