//! Relate 1.6.0 typed JSON. Ordinary JSON loses the distinction between
//! strings, dates, points and ids, and between maps and graph entities.

use super::unsupported;
use crate::{
    engine::convert::{engine_vector_type, vector_type},
    query::{ParamKind, parse_param},
    result::{Map, Node, Path, Point, Relationship, Value, Vector, VectorCoordinates},
    session::SessionError,
};
use relate_model::VectorCoordKind;
use serde_json::{Value as Json, json};

pub(super) fn parameters(map: &Map) -> Result<Json, SessionError> {
    map.iter()
        .map(|(k, v)| Ok((k.clone(), encode(v)?)))
        .collect::<Result<serde_json::Map<_, _>, _>>()
        .map(Json::Object)
}

fn encode(value: &Value) -> Result<Json, SessionError> {
    let (kind, payload) = match value {
        Value::Null => ("Null", Json::Null),
        Value::Boolean(x) => ("Boolean", json!(x)),
        Value::String(x) => ("String", json!(x)),
        Value::Integer(x) => ("Integer", json!(x.to_string())),
        Value::Float(x) => ("Float", json!(x.to_string())),
        Value::Date(d) => ("Date", json!(d.to_string())),
        Value::LocalTime(t) => ("LocalTime", json!(t.to_string())),
        Value::Time(t) => ("Time", json!(t.to_string())),
        Value::LocalDateTime(dt) => ("LocalDateTime", json!(dt.to_string())),
        Value::DateTime(dt) => {
            let text = dt.to_string();
            (
                if text.ends_with(']') {
                    "ZonedDateTime"
                } else {
                    "OffsetDateTime"
                },
                json!(text),
            )
        }
        Value::Duration(d) => ("Duration", json!(d.to_string())),
        Value::Uuid(id) => ("UUID", json!(id.to_string())),
        Value::Map(m) => ("Map", parameters(m)?),
        Value::List(items) => (
            "List",
            Json::Array(items.iter().map(encode).collect::<Result<_, _>>()?),
        ),
        Value::Point(p) => {
            let prefix = format!("SRID={};POINT", p.srid);
            let text = match p.z {
                Some(z) => format!("{prefix} Z ({} {} {z})", p.x, p.y),
                None => format!("{prefix} ({} {})", p.x, p.y),
            };
            ("Point", json!(text))
        }
        Value::Vector(v) => {
            let coord = engine_vector_type(v.coordinate_type)
                .query_api_name()
                .ok_or_else(|| {
                    unsupported("The HTTP Query API cannot send this vector coordinate type.")
                })?;
            let items: Vec<String> = match &v.coordinates {
                VectorCoordinates::Integer(n) => n.iter().map(i64::to_string).collect(),
                VectorCoordinates::Float(n) => n.iter().map(f64::to_string).collect(),
            };
            (
                "Vector",
                json!({"coordinatesType":coord, "coordinates":items}),
            )
        }
        Value::Bytes(_) | Value::Node(_) | Value::Relationship(_) | Value::Path(_) => {
            return Err(unsupported(
                "Binary and graph values cannot be sent as HTTP parameters.",
            ));
        }
    };
    Ok(json!({"$type":kind,"_value":payload}))
}

fn map(v: &Json) -> Option<Map> {
    v.as_object()?
        .iter()
        .map(|(key, item)| Some((key.clone(), decode(item)?)))
        .collect()
}

fn entity_id(v: &Json, prefix: &str) -> Option<i64> {
    v.as_str()?.strip_prefix(prefix)?.parse().ok()
}

fn path(v: &Json) -> Option<Path> {
    let mut nodes = Vec::new();
    let mut relationships = Vec::new();
    for (i, item) in v.as_array()?.iter().enumerate() {
        match decode(item)? {
            Value::Node(n) if i % 2 == 0 => nodes.push(n),
            Value::Relationship(r) if i % 2 == 1 => relationships.push(r),
            _ => return None,
        }
    }
    (nodes.len() == relationships.len() + 1).then_some(Path {
        nodes,
        relationships,
    })
}

fn point(text: &str) -> Option<Point> {
    let (srid, rest) = text.strip_prefix("SRID=")?.split_once(";POINT ")?;
    let coordinates = rest
        .strip_prefix("Z ")
        .unwrap_or(rest)
        .strip_prefix('(')?
        .strip_suffix(')')?;
    let mut parts = coordinates.split_ascii_whitespace();
    let point = Point {
        srid: srid.parse().ok()?,
        x: parts.next()?.parse().ok()?,
        y: parts.next()?.parse().ok()?,
        z: parts.next().map(str::parse).transpose().ok()?,
    };
    parts.next().is_none().then_some(point)
}

fn vector(v: &Json) -> Option<Vector> {
    let coordinate_type = vector_type(VectorCoordKind::from_query_api_name(
        v["coordinatesType"].as_str()?,
    )?);
    let items = v["coordinates"].as_array()?;
    let coordinates = if coordinate_type.is_integer() {
        VectorCoordinates::Integer(
            items
                .iter()
                .map(|c| c.as_str()?.parse().ok())
                .collect::<Option<_>>()?,
        )
    } else {
        VectorCoordinates::Float(
            items
                .iter()
                .map(|c| c.as_str()?.parse().ok())
                .collect::<Option<_>>()?,
        )
    };
    Some(Vector {
        coordinate_type,
        coordinates,
    })
}

pub(super) fn decode(item: &Json) -> Option<Value> {
    let v = item.get("_value")?;
    let temporal = |kind| parse_param(kind, v.as_str()?).ok();
    Some(match item["$type"].as_str()? {
        "Null" if v.is_null() => Value::Null,
        "Boolean" => Value::Boolean(v.as_bool()?),
        "String" => Value::String(v.as_str()?.to_owned()),
        "Integer" => Value::Integer(v.as_str()?.parse().ok()?),
        "Float" => Value::Float(v.as_str()?.parse().ok()?),
        "Date" => temporal(ParamKind::Date)?,
        "Time" | "LocalTime" => temporal(ParamKind::Time)?,
        "LocalDateTime" | "OffsetDateTime" | "ZonedDateTime" => temporal(ParamKind::Datetime)?,
        "Duration" => temporal(ParamKind::Duration)?,
        "UUID" => Value::Uuid(v.as_str()?.parse().ok()?),
        "Point" => Value::Point(point(v.as_str()?)?),
        "Vector" => Value::Vector(vector(v)?),
        "Map" => Value::Map(map(v)?),
        "List" => Value::List(v.as_array()?.iter().map(decode).collect::<Option<_>>()?),
        "Node" => Value::Node(Node {
            id: entity_id(&v["_element_id"], "4:rl-id:n")?,
            labels: serde_json::from_value(v["_labels"].clone()).ok()?,
            properties: map(&v["_properties"])?,
        }),
        "Relationship" => Value::Relationship(Relationship {
            id: entity_id(&v["_element_id"], "5:rl-id:r")?,
            start: entity_id(&v["_start_node_element_id"], "4:rl-id:n")?,
            end: entity_id(&v["_end_node_element_id"], "4:rl-id:n")?,
            rel_type: v["_type"].as_str()?.to_owned(),
            properties: map(&v["_properties"])?,
        }),
        "Path" => Value::Path(path(v)?),
        _ => return None,
    })
}
