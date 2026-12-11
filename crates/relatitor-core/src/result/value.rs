//! One Cypher value, with its Relate type kept.
//!
//! [`Value`] is the app's own type, independent of the engine crate, so the
//! desktop engine and the web engine can both produce it. The conversion
//! from the desktop engine is in `engine::convert`.
//!
//! # JSON
//!
//! A value serializes as `{"type": "<TYPE>", "value": <payload>}`, so the Raw
//! tab and the graph bridge never have to guess a type from its JSON shape.
//! Payloads that JSON cannot hold exactly are spelled as text: a float that
//! is not finite (`"NaN"`, `"Infinity"`, `"-Infinity"`), bytes (lowercase
//! hex) and a UUID (hyphenated). Every value reads back equal to itself.

use std::collections::BTreeMap;
use std::fmt;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::temporal::{Date, DateTime, Duration, LocalDateTime, LocalTime, Time};

/// Properties and map entries, ordered by key.
pub type Map = BTreeMap<String, Value>;

/// A Cypher value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value")]
pub enum Value {
    #[serde(rename = "NULL")]
    Null,
    #[serde(rename = "BOOLEAN")]
    Boolean(bool),
    #[serde(rename = "INTEGER")]
    Integer(i64),
    #[serde(rename = "FLOAT", with = "float_json")]
    Float(f64),
    #[serde(rename = "STRING")]
    String(String),
    /// A byte array. Relate does not store bytes as a property; they arrive
    /// as a parameter and can be returned.
    #[serde(rename = "BYTES", with = "hex_json")]
    Bytes(Vec<u8>),
    #[serde(rename = "LIST")]
    List(Vec<Value>),
    #[serde(rename = "MAP")]
    Map(Map),
    #[serde(rename = "NODE")]
    Node(Node),
    #[serde(rename = "RELATIONSHIP")]
    Relationship(Relationship),
    #[serde(rename = "PATH")]
    Path(Path),
    #[serde(rename = "POINT")]
    Point(Point),
    #[serde(rename = "DATE")]
    Date(Date),
    /// A time of day with an offset (`ZONED TIME`).
    #[serde(rename = "TIME")]
    Time(Time),
    #[serde(rename = "LOCAL_TIME")]
    LocalTime(LocalTime),
    #[serde(rename = "LOCAL_DATETIME")]
    LocalDateTime(LocalDateTime),
    /// A date and time with an offset, and a zone name when it has one
    /// (`ZONED DATETIME`).
    #[serde(rename = "DATETIME")]
    DateTime(DateTime),
    #[serde(rename = "DURATION")]
    Duration(Duration),
    #[serde(rename = "VECTOR")]
    Vector(Vector),
    #[serde(rename = "UUID")]
    Uuid(Uuid),
}

/// A node with its engine id, labels and properties.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: i64,
    pub labels: Vec<String>,
    pub properties: Map,
}

/// A relationship with its engine id, its start and end node ids, its type
/// and its properties.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Relationship {
    pub id: i64,
    pub start: i64,
    pub end: i64,
    pub rel_type: String,
    pub properties: Map,
}

/// A path: `nodes` has one more entry than `relationships`, and
/// relationship `i` joins node `i` and node `i + 1`, in either direction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Path {
    pub nodes: Vec<Node>,
    pub relationships: Vec<Relationship>,
}

/// A point with its coordinate reference system, as an SRID. For WGS-84
/// points `x` is the longitude and `y` the latitude.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub srid: i32,
    #[serde(with = "float_json")]
    pub x: f64,
    #[serde(with = "float_json")]
    pub y: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z: Option<f64>,
}

impl Point {
    /// WGS-84, two dimensions.
    pub const SRID_WGS84: i32 = 4326;
    /// WGS-84 with a height.
    pub const SRID_WGS84_3D: i32 = 4979;
    /// Cartesian, two dimensions.
    pub const SRID_CARTESIAN: i32 = 7203;
    /// Cartesian, three dimensions.
    pub const SRID_CARTESIAN_3D: i32 = 9157;

    /// Whether the point is geographic, so a map can place it.
    pub fn is_geographic(&self) -> bool {
        matches!(self.srid, Self::SRID_WGS84 | Self::SRID_WGS84_3D)
    }

    /// The CRS name Cypher uses for the SRID, or `None` for another SRID.
    pub fn crs(&self) -> Option<&'static str> {
        match self.srid {
            Self::SRID_WGS84 => Some("wgs-84"),
            Self::SRID_WGS84_3D => Some("wgs-84-3d"),
            Self::SRID_CARTESIAN => Some("cartesian"),
            Self::SRID_CARTESIAN_3D => Some("cartesian-3d"),
            _ => None,
        }
    }
}

/// The coordinate type of a `VECTOR<…>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VectorCoordinateType {
    #[serde(rename = "INTEGER8")]
    Integer8,
    #[serde(rename = "INTEGER16")]
    Integer16,
    #[serde(rename = "INTEGER32")]
    Integer32,
    /// Cypher spells it `INTEGER`.
    #[serde(rename = "INTEGER")]
    Integer64,
    #[serde(rename = "FLOAT16")]
    Float16,
    #[serde(rename = "BFLOAT16")]
    BFloat16,
    #[serde(rename = "FLOAT32")]
    Float32,
    /// Cypher spells it `FLOAT`.
    #[serde(rename = "FLOAT")]
    Float64,
}

impl VectorCoordinateType {
    /// The name inside `VECTOR<…>`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Integer8 => "INTEGER8",
            Self::Integer16 => "INTEGER16",
            Self::Integer32 => "INTEGER32",
            Self::Integer64 => "INTEGER",
            Self::Float16 => "FLOAT16",
            Self::BFloat16 => "BFLOAT16",
            Self::Float32 => "FLOAT32",
            Self::Float64 => "FLOAT",
        }
    }

    /// Whether the coordinates are integers.
    pub fn is_integer(self) -> bool {
        matches!(
            self,
            Self::Integer8 | Self::Integer16 | Self::Integer32 | Self::Integer64
        )
    }
}

/// The coordinates of a vector. Float coordinates are held as `f64`, which
/// holds every `FLOAT16`, `BFLOAT16` and `FLOAT32` value exactly.
#[derive(Debug, Clone, PartialEq)]
pub enum VectorCoordinates {
    Float(Vec<f64>),
    Integer(Vec<i64>),
}

/// A `VECTOR<type>(dimensions)` value.
#[derive(Debug, Clone, PartialEq)]
pub struct Vector {
    pub coordinate_type: VectorCoordinateType,
    pub coordinates: VectorCoordinates,
}

impl Vector {
    /// A `VECTOR<FLOAT32>`.
    pub fn float32(coordinates: &[f32]) -> Self {
        Self {
            coordinate_type: VectorCoordinateType::Float32,
            coordinates: VectorCoordinates::Float(
                coordinates.iter().copied().map(f64::from).collect(),
            ),
        }
    }

    /// The number of coordinates.
    pub fn dimensions(&self) -> usize {
        match &self.coordinates {
            VectorCoordinates::Float(c) => c.len(),
            VectorCoordinates::Integer(c) => c.len(),
        }
    }

    /// The coordinates as `f64`. Integers beyond 2^53 lose precision.
    pub fn to_f64(&self) -> Vec<f64> {
        match &self.coordinates {
            VectorCoordinates::Float(c) => c.clone(),
            VectorCoordinates::Integer(c) => c.iter().map(|&i| i as f64).collect(),
        }
    }

    /// The type as Cypher names it, for example `VECTOR<FLOAT32>(8)`.
    pub fn type_name(&self) -> String {
        format!(
            "VECTOR<{}>({})",
            self.coordinate_type.name(),
            self.dimensions()
        )
    }
}

/// A UUID, held as its 128 bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Uuid(pub u128);

impl fmt::Display for Uuid {
    /// Lowercase and hyphenated: `8-4-4-4-12` hexadecimal digits.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let hex = format!("{:032x}", self.0);
        write!(
            f,
            "{}-{}-{}-{}-{}",
            &hex[0..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..32]
        )
    }
}

impl std::str::FromStr for Uuid {
    type Err = String;

    /// Reads the hyphenated form, in either case.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let groups: Vec<&str> = s.split('-').collect();
        let lengths: Vec<usize> = groups.iter().map(|g| g.len()).collect();
        if lengths != [8, 4, 4, 4, 12] {
            return Err(format!("not a hyphenated UUID: {s:?}"));
        }
        let digits = groups.concat();
        if !digits.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(format!("not a hyphenated UUID: {s:?}"));
        }
        u128::from_str_radix(&digits, 16)
            .map(Uuid)
            .map_err(|e| e.to_string())
    }
}

impl Serialize for Uuid {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Uuid {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(D::Error::custom)
    }
}

/// The JSON form of a vector: its coordinate type, its dimensions and its
/// coordinates as numbers.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VectorJson {
    coordinate_type: VectorCoordinateType,
    dimensions: usize,
    coordinates: Vec<serde_json::Number>,
}

impl Serialize for Vector {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let coordinates = match &self.coordinates {
            VectorCoordinates::Float(c) => c
                .iter()
                .map(|&x| {
                    serde_json::Number::from_f64(x).ok_or_else(|| {
                        serde::ser::Error::custom("a vector coordinate is not finite")
                    })
                })
                .collect::<Result<Vec<_>, _>>()?,
            VectorCoordinates::Integer(c) => c.iter().map(|&i| i.into()).collect(),
        };
        VectorJson {
            coordinate_type: self.coordinate_type,
            dimensions: self.dimensions(),
            coordinates,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Vector {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let json = VectorJson::deserialize(deserializer)?;
        if json.dimensions != json.coordinates.len() {
            return Err(D::Error::custom(format!(
                "a vector of {} dimensions has {} coordinates",
                json.dimensions,
                json.coordinates.len()
            )));
        }
        let coordinates = if json.coordinate_type.is_integer() {
            VectorCoordinates::Integer(
                json.coordinates
                    .iter()
                    .map(|n| {
                        n.as_i64()
                            .ok_or_else(|| D::Error::custom(format!("{n} is not an integer")))
                    })
                    .collect::<Result<_, _>>()?,
            )
        } else {
            VectorCoordinates::Float(
                json.coordinates
                    .iter()
                    .map(|n| {
                        n.as_f64()
                            .ok_or_else(|| D::Error::custom(format!("{n} is not a number")))
                    })
                    .collect::<Result<_, _>>()?,
            )
        };
        Ok(Self {
            coordinate_type: json.coordinate_type,
            coordinates,
        })
    }
}

impl Value {
    /// The type name, as the JSON form's `type` spells it.
    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Null => "NULL",
            Value::Boolean(_) => "BOOLEAN",
            Value::Integer(_) => "INTEGER",
            Value::Float(_) => "FLOAT",
            Value::String(_) => "STRING",
            Value::Bytes(_) => "BYTES",
            Value::List(_) => "LIST",
            Value::Map(_) => "MAP",
            Value::Node(_) => "NODE",
            Value::Relationship(_) => "RELATIONSHIP",
            Value::Path(_) => "PATH",
            Value::Point(_) => "POINT",
            Value::Date(_) => "DATE",
            Value::Time(_) => "TIME",
            Value::LocalTime(_) => "LOCAL_TIME",
            Value::LocalDateTime(_) => "LOCAL_DATETIME",
            Value::DateTime(_) => "DATETIME",
            Value::Duration(_) => "DURATION",
            Value::Vector(_) => "VECTOR",
            Value::Uuid(_) => "UUID",
        }
    }

    /// The value's coordinates when it can be read as a vector: a `VECTOR`,
    /// or a non-empty list whose items are all numbers (the list-of-float
    /// form many stores use for embeddings).
    pub fn vector_coordinates(&self) -> Option<Vec<f64>> {
        match self {
            Value::Vector(vector) => Some(vector.to_f64()),
            Value::List(items) if !items.is_empty() => items
                .iter()
                .map(|item| match item {
                    Value::Float(x) => Some(*x),
                    Value::Integer(i) => Some(*i as f64),
                    _ => None,
                })
                .collect(),
            _ => None,
        }
    }
}

/// Floats as JSON numbers, and the values JSON has no number for as text.
mod float_json {
    use serde::de::Error as _;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(value: &f64, serializer: S) -> Result<S::Ok, S::Error> {
        if value.is_finite() {
            serializer.serialize_f64(*value)
        } else if value.is_nan() {
            serializer.serialize_str("NaN")
        } else if *value > 0.0 {
            serializer.serialize_str("Infinity")
        } else {
            serializer.serialize_str("-Infinity")
        }
    }

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Repr {
        Number(f64),
        Text(String),
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
        match Repr::deserialize(deserializer)? {
            Repr::Number(x) => Ok(x),
            Repr::Text(text) => match text.as_str() {
                "NaN" => Ok(f64::NAN),
                "Infinity" => Ok(f64::INFINITY),
                "-Infinity" => Ok(f64::NEG_INFINITY),
                other => Err(D::Error::custom(format!("not a float: {other:?}"))),
            },
        }
    }
}

/// Bytes as lowercase hexadecimal text.
mod hex_json {
    use serde::de::Error as _;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        let text: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        serializer.serialize_str(&text)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(deserializer)?;
        if text.len() % 2 != 0 || !text.is_ascii() {
            return Err(D::Error::custom("hex text has an odd length"));
        }
        (0..text.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&text[i..i + 2], 16).map_err(D::Error::custom))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(value: &Value) -> Value {
        let json = serde_json::to_string(value).expect("serialize");
        serde_json::from_str(&json).unwrap_or_else(|e| panic!("read back {json}: {e}"))
    }

    #[test]
    fn json_is_tagged_with_the_type() {
        let json = serde_json::to_value(Value::Integer(7)).expect("serialize");
        assert_eq!(json, serde_json::json!({"type": "INTEGER", "value": 7}));
        let json = serde_json::to_value(Value::Null).expect("serialize");
        assert_eq!(json, serde_json::json!({"type": "NULL"}));
    }

    #[test]
    fn floats_that_are_not_finite_read_back() {
        for x in [f64::INFINITY, f64::NEG_INFINITY, -0.0, 1.5e300] {
            assert_eq!(round_trip(&Value::Float(x)), Value::Float(x));
        }
        let Value::Float(nan) = round_trip(&Value::Float(f64::NAN)) else {
            panic!("NaN did not read back as a float");
        };
        assert!(nan.is_nan());
    }

    #[test]
    fn bytes_and_uuids_are_text() {
        let bytes = Value::Bytes(vec![0, 1, 0xab, 0xff]);
        assert_eq!(
            serde_json::to_value(&bytes).expect("serialize")["value"],
            "0001abff"
        );
        assert_eq!(round_trip(&bytes), bytes);

        let uuid: Uuid = "123E4567-e89b-12d3-a456-426614174000"
            .parse()
            .expect("parse");
        assert_eq!(uuid.to_string(), "123e4567-e89b-12d3-a456-426614174000");
        assert_eq!(round_trip(&Value::Uuid(uuid)), Value::Uuid(uuid));
        assert!("123e4567e89b12d3a456426614174000".parse::<Uuid>().is_err());
    }

    #[test]
    fn vectors_keep_their_coordinate_type() {
        let float = Value::Vector(Vector::float32(&[0.0, 1.0, -0.2]));
        assert_eq!(round_trip(&float), float);
        let Value::Vector(v) = &float else {
            unreachable!()
        };
        assert_eq!(v.type_name(), "VECTOR<FLOAT32>(3)");
        assert_eq!(v.to_f64()[2], f64::from(-0.2f32));

        let int = Value::Vector(Vector {
            coordinate_type: VectorCoordinateType::Integer8,
            coordinates: VectorCoordinates::Integer(vec![1, -2, 3]),
        });
        assert_eq!(round_trip(&int), int);

        let wrong = serde_json::json!({"type": "VECTOR", "value": {
            "coordinateType": "FLOAT32", "dimensions": 3, "coordinates": [1.0]
        }});
        assert!(serde_json::from_value::<Value>(wrong).is_err());
    }

    #[test]
    fn lists_of_numbers_read_as_vectors() {
        let list = Value::List(vec![Value::Float(0.5), Value::Integer(1)]);
        assert_eq!(list.vector_coordinates(), Some(vec![0.5, 1.0]));
        let mixed = Value::List(vec![Value::Float(0.5), Value::String("x".into())]);
        assert_eq!(mixed.vector_coordinates(), None);
        assert_eq!(Value::List(vec![]).vector_coordinates(), None);
    }

    #[test]
    fn points_name_their_crs() {
        let p = Point {
            srid: Point::SRID_WGS84,
            x: -9.1393,
            y: 38.7223,
            z: None,
        };
        assert!(p.is_geographic());
        assert_eq!(p.crs(), Some("wgs-84"));
        assert_eq!(round_trip(&Value::Point(p)), Value::Point(p));
    }
}
