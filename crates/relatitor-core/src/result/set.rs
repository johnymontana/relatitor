//! The result of one statement: columns with their types, rows, how many rows
//! were kept, timings, and the plan and notifications when it was explained
//! or profiled.

use std::fmt;
use std::str::FromStr;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::graph::Graph;
use super::notification::Notification;
use super::plan::Plan;
use super::value::Value;

/// A column's type as the engine reports it.
///
/// Relate names a column's type from the first row's value, so a column
/// whose first value is null, and every column of an empty result, is
/// [`ColumnType::Any`]. A name the app does not know is kept as
/// [`ColumnType::Other`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ColumnType {
    Any,
    Boolean,
    Integer,
    Float,
    String,
    Binary,
    List,
    Map,
    Node,
    Relationship,
    Path,
    Point,
    Date,
    /// A time of day, with or without an offset.
    Time,
    /// A date and time, with or without an offset.
    DateTime,
    Duration,
    Vector,
    Uuid,
    Other(String),
}

impl ColumnType {
    /// The engine's name for the type, for example `INTEGER`.
    pub fn as_str(&self) -> &str {
        match self {
            ColumnType::Any => "ANY",
            ColumnType::Boolean => "BOOLEAN",
            ColumnType::Integer => "INTEGER",
            ColumnType::Float => "FLOAT",
            ColumnType::String => "STRING",
            ColumnType::Binary => "BINARY",
            ColumnType::List => "LIST",
            ColumnType::Map => "MAP",
            ColumnType::Node => "NODE",
            ColumnType::Relationship => "RELATIONSHIP",
            ColumnType::Path => "PATH",
            ColumnType::Point => "POINT",
            ColumnType::Date => "DATE",
            ColumnType::Time => "TIME",
            ColumnType::DateTime => "DATETIME",
            ColumnType::Duration => "DURATION",
            ColumnType::Vector => "VECTOR",
            ColumnType::Uuid => "UUID",
            ColumnType::Other(name) => name,
        }
    }

    /// The type from the engine's name. Never fails: an unknown name is kept.
    pub fn from_name(name: &str) -> Self {
        match name {
            "ANY" => ColumnType::Any,
            "BOOLEAN" => ColumnType::Boolean,
            "INTEGER" => ColumnType::Integer,
            "FLOAT" => ColumnType::Float,
            "STRING" => ColumnType::String,
            "BINARY" => ColumnType::Binary,
            "LIST" => ColumnType::List,
            "MAP" => ColumnType::Map,
            "NODE" => ColumnType::Node,
            "RELATIONSHIP" => ColumnType::Relationship,
            "PATH" => ColumnType::Path,
            "POINT" => ColumnType::Point,
            "DATE" => ColumnType::Date,
            "TIME" => ColumnType::Time,
            "DATETIME" => ColumnType::DateTime,
            "DURATION" => ColumnType::Duration,
            "VECTOR" => ColumnType::Vector,
            "UUID" => ColumnType::Uuid,
            other => ColumnType::Other(other.to_owned()),
        }
    }
}

impl fmt::Display for ColumnType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ColumnType {
    type Err = std::convert::Infallible;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(Self::from_name(s))
    }
}

impl Serialize for ColumnType {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ColumnType {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        if name.is_empty() {
            return Err(D::Error::custom("a column type has no name"));
        }
        Ok(Self::from_name(&name))
    }
}

/// One result column.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Column {
    pub name: String,
    #[serde(rename = "type")]
    pub column_type: ColumnType,
}

/// Whether a statement reads, writes or changes the schema, as the engine
/// classifies it from the plan before running it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum QueryKind {
    Read,
    Write,
    ReadWrite,
    Schema,
}

impl QueryKind {
    /// Whether running the statement can change the store.
    pub fn writes(self) -> bool {
        !matches!(self, QueryKind::Read)
    }
}

/// How long the statement took, in milliseconds, as the engine measured it.
/// The three stages do not overlap, so their sum is at most `total_ms`.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Timings {
    pub total_ms: f64,
    pub parse_ms: f64,
    pub plan_ms: f64,
    pub execute_ms: f64,
}

/// The result of one statement.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResultSet {
    /// The columns, in order, with the engine's type for each.
    pub columns: Vec<Column>,
    /// The rows that were kept, each with one value per column.
    pub rows: Vec<Vec<Value>>,
    /// Whether rows were dropped to stay within the row limit.
    pub truncated: bool,
    /// How many rows were kept: `rows.len()`.
    pub kept_rows: u64,
    /// How many rows the statement returned before the limit.
    pub total_rows: u64,
    pub query_kind: QueryKind,
    pub timings: Timings,
    /// The plan, for `EXPLAIN` and `PROFILE`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<Plan>,
    /// The notifications the engine derived with the plan. Empty on a plain run.
    #[serde(default)]
    pub notifications: Vec<Notification>,
}

impl ResultSet {
    /// The index of the column with this name.
    pub fn column_index(&self, name: &str) -> Option<usize> {
        self.columns.iter().position(|c| c.name == name)
    }

    /// The distinct nodes and relationships in every row, for the graph view.
    pub fn graph(&self) -> Graph {
        Graph::from_values(self.rows.iter().flatten())
    }

    /// The JSON the Raw tab shows and the graph bridge reads.
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::to_value(self).expect("a result set always serializes")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn column_types_keep_unknown_names() {
        for name in [
            "ANY",
            "BOOLEAN",
            "INTEGER",
            "FLOAT",
            "STRING",
            "BINARY",
            "LIST",
            "MAP",
            "NODE",
            "RELATIONSHIP",
            "PATH",
            "POINT",
            "DATE",
            "TIME",
            "DATETIME",
            "DURATION",
            "VECTOR",
            "UUID",
        ] {
            let parsed = ColumnType::from_name(name);
            assert!(!matches!(parsed, ColumnType::Other(_)), "{name} is known");
            assert_eq!(parsed.as_str(), name);
        }
        let other = ColumnType::from_name("GEOMETRY");
        assert_eq!(other, ColumnType::Other("GEOMETRY".into()));
        assert_eq!(other.to_string(), "GEOMETRY");
    }

    #[test]
    fn writes_are_flagged() {
        assert!(!QueryKind::Read.writes());
        assert!(QueryKind::ReadWrite.writes());
        assert!(QueryKind::Schema.writes());
    }
}
