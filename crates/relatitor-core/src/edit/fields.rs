//! Typed inspector fields (#68). The raw fallback parses literals, never
//! executes them. All changes still go to the same parameterized Stage.

use std::collections::BTreeMap;

use super::{Change, ElementId, Stage, Target};
use crate::engine::literal;
use crate::query::{ParamKind, param_row, parse_param};
use crate::result::{Date, Point, Value};
use crate::vectors::MIN_LIST_VECTOR_LEN;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    Integer,
    Float,
    Boolean,
    Date,
    Datetime,
    Point,
    List,
    Literal,
}

impl Kind {
    pub const ALL: [Self; 9] = [
        Self::Text,
        Self::Integer,
        Self::Float,
        Self::Boolean,
        Self::Date,
        Self::Datetime,
        Self::Point,
        Self::List,
        Self::Literal,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Text => "Text",
            Self::Integer => "Integer",
            Self::Float => "Float",
            Self::Boolean => "Boolean",
            Self::Date => "Date",
            Self::Datetime => "Datetime",
            Self::Point => "Point",
            Self::List => "List",
            Self::Literal => "Cypher literal",
        }
    }

    pub fn parse(self, text: &str, longitude: &str) -> Result<Value, String> {
        let typed = |kind| parse_param(kind, text).map_err(|e| e.to_string());
        let value = match self {
            Self::Text => typed(ParamKind::String),
            Self::Integer => typed(ParamKind::Integer),
            Self::Float => typed(ParamKind::Float),
            Self::Boolean => typed(ParamKind::Boolean),
            Self::Date => typed(ParamKind::Date),
            Self::Datetime => typed(ParamKind::Datetime),
            Self::Point => {
                let lat = text
                    .trim()
                    .parse()
                    .map_err(|_| "Enter a numeric latitude.")?;
                let lon = longitude
                    .trim()
                    .parse()
                    .map_err(|_| "Enter a numeric longitude.")?;
                literal::geographic(lat, lon, None)
            }
            Self::List | Self::Literal => {
                let value = literal::parse(text)?;
                if self == Self::List && !matches!(value, Value::List(_)) {
                    return Err("Enter a list such as [1, 2, 3].".into());
                }
                Ok(value)
            }
        }?;
        if !editable(&value) {
            return Err("Vector properties are read-only.".into());
        }
        Ok(value)
    }

    /// Keep the time and offset when a new day is picked.
    pub fn with_date(self, text: &str, day: Date) -> String {
        if self == Self::Datetime {
            let time = text
                .trim()
                .split_once(['T', ' '])
                .map(|(_, time)| time.trim())
                .filter(|t| !t.is_empty())
                .unwrap_or("00:00:00");
            format!("{day}T{time}")
        } else {
            day.to_string()
        }
    }

    pub fn initial(value: &Value) -> (Self, String, String) {
        let kind = match value {
            // TextInput is a single line. Escape embedded newlines instead
            // of silently replacing them with spaces in an existing value.
            Value::String(text) if text.contains(['\n', '\r']) => Self::Literal,
            Value::String(_) => Self::Text,
            Value::Integer(_) => Self::Integer,
            Value::Float(_) => Self::Float,
            Value::Boolean(_) => Self::Boolean,
            Value::Date(_) => Self::Date,
            Value::DateTime(_) | Value::LocalDateTime(_) => Self::Datetime,
            Value::Point(p) if p.srid == Point::SRID_WGS84 => {
                return (Self::Point, p.y.to_string(), p.x.to_string());
            }
            Value::List(_) => Self::List,
            _ => Self::Literal,
        };
        let text = if matches!(kind, Self::List | Self::Literal) {
            literal_text(value)
        } else {
            param_row("", value).text
        };
        (kind, text, String::new())
    }
}

fn literal_text(value: &Value) -> String {
    match value {
        Value::List(items) => format!(
            "[{}]",
            items
                .iter()
                .map(literal_text)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Value::String(text) => serde_json::to_string(text).unwrap_or_default(),
        Value::Date(v) => format!("date('{v}')"),
        Value::DateTime(v) => format!("datetime('{v}')"),
        Value::LocalDateTime(v) => format!("localdatetime('{v}')"),
        Value::Time(v) => format!("time('{v}')"),
        Value::LocalTime(v) => format!("localtime('{v}')"),
        Value::Duration(v) => format!("duration('{v}')"),
        Value::Uuid(v) => format!("uuid('{v}')"),
        Value::Point(p) => {
            let (a, b, c) = if p.is_geographic() {
                ("longitude", "latitude", "height")
            } else {
                ("x", "y", "z")
            };
            let z = p.z.map(|z| format!(", {c}: {z}")).unwrap_or_default();
            format!("point({{{a}: {}, {b}: {}{z}}})", p.x, p.y)
        }
        _ => param_row("", value).text,
    }
}

/// The same recognition rule as the vector pictures (ADR-0019), without
/// allocating a second copy of an embedding on every render.
pub fn editable(value: &Value) -> bool {
    !matches!(value, Value::Vector(_))
        && !matches!(value,Value::List(items) if items.len()>=MIN_LIST_VECTOR_LEN && items.iter().all(|item|matches!(item,Value::Float(_))))
}

pub fn warning(observed: &Value, proposed: &Value) -> Option<String> {
    (observed.type_name() != proposed.type_name()).then(|| {
        format!(
            "Type changes from {} to {}.",
            observed.type_name(),
            proposed.type_name()
        )
    })
}

/// The latest proposal for each field, recomputed from the stage so undo,
/// discard, bulk operations, and review removals cannot leave stale marks.
#[derive(Default)]
pub struct Changes<'a> {
    pub properties: BTreeMap<&'a str, Option<&'a Value>>,
    pub labels: BTreeMap<&'a str, bool>,
    pub deleted: bool,
}

impl<'a> Changes<'a> {
    /// The value to display or edit, including earlier changes to this target.
    pub fn property(&self, stored: &'a crate::result::Map, key: &str) -> Option<&'a Value> {
        self.properties
            .get(key)
            .copied()
            .unwrap_or_else(|| stored.get(key))
    }

    pub fn for_target(stage: &'a Stage, target: Target) -> Self {
        let mut fields = Self::default();
        for change in stage.changes().filter(|c| c.target() == target) {
            fields.record(change);
        }
        fields
    }

    /// Index a stage once when a view shows many elements at a time.
    pub(crate) fn by_target(stage: &'a Stage) -> BTreeMap<Target, Self> {
        let mut fields = BTreeMap::<Target, Self>::new();
        for change in stage.changes() {
            fields.entry(change.target()).or_default().record(change);
        }
        fields
    }

    fn record(&mut self, change: &'a Change) {
        match change {
            Change::SetProperty { key, value, .. } => {
                self.properties.insert(key, Some(value));
            }
            Change::RemoveProperty { key, .. } => {
                self.properties.insert(key, None);
            }
            Change::AddLabel { label, .. } | Change::RemoveLabel { label, .. } => {
                self.labels
                    .insert(label, matches!(change, Change::AddLabel { .. }));
            }
            Change::DeleteNode { .. } | Change::DeleteRelationship { .. } => self.deleted = true,
            Change::CreateNode { .. } | Change::CreateRelationship { .. } => {}
        }
    }
}

/// A removal of a field added in this stage simply retracts the addition.
pub fn remove_property(stage: &mut Stage, target: Target, key: String, original: Option<&Value>) {
    match original {
        Some(value) if editable(value) => stage.push(Change::RemoveProperty { target, key }),
        None => {
            stage.revert_property(target, &key);
        }
        _ => {}
    }
}

pub fn remove_label(stage: &mut Stage, id: ElementId, label: String, original: bool) {
    if original {
        stage.push(Change::RemoveLabel { id, label });
    } else {
        stage.revert_label(id, &label);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::result::Vector;

    #[test]
    fn literals_are_values_never_statements() {
        for raw in [
            "42",
            "-7",
            "'O\\'Brien'",
            "[1, -2, true, 'hello']",
            "date('2026-12-14')",
            "datetime('2026-12-14T10:30:00+02:00')",
            "duration('P2D')",
            "point({x:1,y:2,z:3})",
            "time('11:15:00')",
        ] {
            let value = Kind::Literal.parse(raw, "").unwrap();
            let (kind, text, longitude) = Kind::initial(&value);
            assert_eq!(kind.parse(&text, &longitude).unwrap(), value, "{raw}");
        }
        for invalid in [
            "1 + 2",
            "$x",
            "true RETURN 1",
            "RETURN 4",
            "42; CREATE ()",
            "[1, null]",
            "[[]]",
            "[date()]",
            "randomUUID()",
            "null",
        ] {
            assert!(Kind::Literal.parse(invalid, "").is_err(), "{invalid}");
        }
    }

    #[test]
    fn multiline_text_uses_an_escaped_literal() {
        let value = Value::String("one\r\ntwo\nthree".into());
        let (kind, text, longitude) = Kind::initial(&value);
        assert_eq!(kind, Kind::Literal);
        assert!(!text.contains(['\r', '\n']));
        assert_eq!(kind.parse(&text, &longitude).unwrap(), value);
    }

    #[test]
    fn coordinates_and_dates_preserve_types() {
        let point = Kind::Point.parse("35", "-105").unwrap();
        assert_eq!(
            point,
            Value::Point(Point {
                srid: Point::SRID_WGS84,
                x: -105.,
                y: 35.,
                z: None
            })
        );
        assert_eq!(
            Kind::initial(&point),
            (Kind::Point, "35".into(), "-105".into())
        );
        assert!(Kind::Point.parse("91", "0").is_err());
        assert!(Kind::Point.parse("0", "NaN").is_err());
        let date = Date {
            year: 2026,
            month: 12,
            day: 14,
        };
        assert_eq!(
            Kind::Datetime.with_date("2021-02-03T12:00:00Z", date),
            "2026-12-14T12:00:00Z"
        );
        assert!(Kind::Date.parse("2026-02-29", "").is_err());
        assert!(warning(&point, &Value::Date(date)).is_some());
    }

    #[test]
    fn property_target_uses_the_last_staged_value_including_removals() {
        let mut stage = Stage::new();
        let target = Target::Node(ElementId::Stored(2));
        let stored = crate::result::Map::from([("active".into(), Value::Boolean(false))]);
        stage.push(Change::SetProperty {
            target,
            key: "active".into(),
            value: Value::Boolean(true),
        });
        stage.push(Change::RemoveProperty {
            target,
            key: "active".into(),
        });
        assert_eq!(
            Changes::for_target(&stage, target).property(&stored, "active"),
            None
        );
        assert!(stage.undo());
        assert_eq!(
            Changes::for_target(&stage, target).property(&stored, "active"),
            Some(&Value::Boolean(true))
        );
        assert!(stage.undo());
        assert_eq!(
            Changes::for_target(&stage, target).property(&stored, "active"),
            Some(&Value::Boolean(false))
        );
    }

    #[test]
    fn vectors_cannot_be_changed_or_removed() {
        let mut stage = Stage::new();
        let target = Target::Node(ElementId::Stored(2));
        for value in [
            Value::Vector(Vector::float32(&[1., 2.])),
            Value::List(vec![Value::Float(1.); 8]),
        ] {
            assert!(!editable(&value));
            remove_property(&mut stage, target, "v".into(), Some(&value));
        }
        assert!(stage.is_empty());
        assert!(editable(&Value::List(vec![Value::Integer(1); 8])));
    }
}
