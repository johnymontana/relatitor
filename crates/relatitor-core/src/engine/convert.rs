//! Engine results to the app's result model (issue #6).
//!
//! This is the one place that reads the `relate` crate's result types. The
//! rest of the app reads [`crate::result`], which the web engine will also
//! produce. A plain run, an `EXPLAIN` and a `PROFILE` all come back from the
//! engine as a `relate::QueryResult` and all go through [`result_set`]:
//! `EXPLAIN` gives no rows and a plan, `PROFILE` gives rows and a plan with
//! measured rows.
//!
//! [`params`] goes the other way: the app's parameter values to the engine's,
//! so a statement's values always travel as parameters.

use std::collections::BTreeMap;
use std::sync::Arc;

use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, Timelike};
use relate::{NotificationCategory, NotificationSeverity, QueryType};
use relate_model::value::PointValue;
use relate_model::{Coord, VectorCoordKind, VectorCoords};

use crate::result::{
    Category, Column, ColumnType, Date, DateTime, Duration, LocalDateTime, LocalTime, Map, Node,
    Notification, Operator, Path, Plan, Point, QueryKind, Relationship, ResultSet, Severity, Time,
    Timings, Uuid, Value, Vector, VectorCoordinateType, VectorCoordinates,
};

/// The app's result for an engine result, keeping at most `row_limit` rows.
///
/// The engine has no row limit of its own (`--max-rows` is a CLI flag), so
/// the session applies it here: rows past the limit are not converted, and
/// the result says how many there were.
pub fn result_set(result: &relate::QueryResult, row_limit: Option<usize>) -> ResultSet {
    let total = result.rows.len();
    let kept = row_limit.map_or(total, |limit| limit.min(total));
    let header = &result.header;
    let columns = header
        .columns
        .iter()
        .enumerate()
        .map(|(i, name)| Column {
            name: name.clone(),
            column_type: header
                .column_types
                .get(i)
                .map_or(ColumnType::Any, |t| ColumnType::from_name(t)),
        })
        .collect();
    ResultSet {
        columns,
        rows: result.rows[..kept]
            .iter()
            .map(|row| row.iter().map(value).collect())
            .collect(),
        truncated: kept < total,
        kept_rows: kept as u64,
        total_rows: total as u64,
        query_kind: query_kind(header.query_type),
        timings: Timings {
            total_ms: result.elapsed_ms(),
            parse_ms: result.parse_ms(),
            plan_ms: result.plan_ms(),
            execute_ms: result.execute_ms(),
        },
        plan: plan(result),
        notifications: notifications(result),
    }
}

/// The plan of an `EXPLAIN` or `PROFILE` result; `None` on a plain run.
pub fn plan(result: &relate::QueryResult) -> Option<Plan> {
    let root = result.plan_root()?;
    Some(Plan {
        statement: root.statement_echo().to_owned(),
        root: operator(root),
    })
}

/// The notifications of an `EXPLAIN` or `PROFILE` result; empty on a plain run.
pub fn notifications(result: &relate::QueryResult) -> Vec<Notification> {
    result.notifications().iter().map(notification).collect()
}

/// One engine value as the app's value.
pub fn value(value: &relate::Value) -> Value {
    use relate::Value as E;
    match value {
        E::Null => Value::Null,
        E::Bool(b) => Value::Boolean(*b),
        E::Int(i) => Value::Integer(*i),
        E::Float(x) => Value::Float(*x),
        E::String(s) => Value::String(s.to_string()),
        E::Bytes(bytes) => Value::Bytes(bytes.to_vec()),
        E::List(items) => Value::List(items.iter().map(self::value).collect()),
        E::Map(map) => Value::Map(
            map.iter()
                .map(|(k, v)| (k.clone(), self::value(v)))
                .collect(),
        ),
        E::Node(n) => Value::Node(node(n)),
        E::Relationship(r) => Value::Relationship(relationship(r)),
        E::Path(p) => Value::Path(Path {
            nodes: p.nodes.iter().map(node).collect(),
            relationships: p.rels.iter().map(relationship).collect(),
        }),
        E::Point(p) => Value::Point(Point {
            srid: p.srid,
            x: p.x,
            y: p.y,
            z: p.z,
        }),
        E::Temporal(t) => temporal(t),
        E::Uuid(bits) => Value::Uuid(Uuid(*bits)),
        E::Vector { coord, coords } => {
            let coordinate_type = vector_type(*coord);
            let coordinates = if coordinate_type.is_integer() {
                VectorCoordinates::Integer(coords.map_coords(|c| match c {
                    Coord::I(i) => i,
                    // The engine packs integer kinds as integers; this arm
                    // only keeps the match total.
                    Coord::F(x) => x as i64,
                }))
            } else {
                VectorCoordinates::Float(coords.map_coords(|c| match c {
                    Coord::F(x) => x,
                    Coord::I(i) => i as f64,
                }))
            };
            Value::Vector(Vector {
                coordinate_type,
                coordinates,
            })
        }
    }
}

fn node(n: &relate::Node) -> Node {
    Node {
        id: n.id,
        labels: n.labels.to_vec(),
        properties: properties(&n.properties),
    }
}

fn relationship(r: &relate::Relationship) -> Relationship {
    Relationship {
        id: r.id,
        start: r.start,
        end: r.end,
        rel_type: r.rel_type.clone(),
        properties: properties(&r.properties),
    }
}

fn properties(props: &relate::PropertyMap) -> Map {
    props.iter().map(|(k, v)| (k.clone(), value(v))).collect()
}

fn temporal(t: &relate::Temporal) -> Value {
    use relate::Temporal as T;
    match t {
        T::Date(d) => Value::Date(date(*d)),
        T::CivilDate { year, month, day } => Value::Date(civil_date(*year, *month, *day)),
        T::LocalTime(time) => Value::LocalTime(local_time(*time)),
        T::Time { time, offset } => Value::Time(Time {
            time: local_time(*time),
            offset_seconds: *offset,
        }),
        T::LocalDateTime(dt) => Value::LocalDateTime(LocalDateTime {
            date: date(dt.date()),
            time: local_time(dt.time()),
        }),
        T::CivilDateTime {
            year,
            month,
            day,
            time,
        } => Value::LocalDateTime(LocalDateTime {
            date: civil_date(*year, *month, *day),
            time: local_time(*time),
        }),
        T::DateTime { utc, offset, zone } => {
            let wall = wall_clock(*utc, *offset);
            Value::DateTime(DateTime {
                date: date(wall.date()),
                time: local_time(wall.time()),
                offset_seconds: *offset,
                zone: zone.clone(),
            })
        }
        T::CivilZoned(fields) => Value::DateTime(DateTime {
            date: civil_date(fields.year, fields.month, fields.day),
            time: local_time(fields.time),
            offset_seconds: fields.offset,
            zone: fields.zone.clone(),
        }),
        T::Duration {
            months,
            days,
            nanos,
        } => Value::Duration(Duration::from_nanos(*months, *days, *nanos)),
    }
}

/// The engine keeps a zoned datetime as its UTC instant; the app keeps the
/// local wall clock, as Cypher prints it.
fn wall_clock(utc: NaiveDateTime, offset_seconds: i32) -> NaiveDateTime {
    utc.checked_add_signed(TimeDelta::seconds(i64::from(offset_seconds)))
        .unwrap_or(utc)
}

fn date(d: NaiveDate) -> Date {
    civil_date(i64::from(d.year()), d.month(), d.day())
}

fn civil_date(year: i64, month: u32, day: u32) -> Date {
    Date {
        year,
        month: small(month),
        day: small(day),
    }
}

/// A month, day, hour, minute or second as the result model keeps it.
///
/// chrono keeps these fields in range (a month is 1 to 12, a second 0 to 59,
/// a leap second goes in the nanoseconds), and the engine's civil dates do as
/// well, so every one fits in a `u8`. A value from the engine is still never
/// trusted to panic the app: one that does not fit becomes `u8::MAX`, which
/// shows as an impossible date or time instead of a crash.
fn small(n: u32) -> u8 {
    u8::try_from(n).unwrap_or(u8::MAX)
}

fn local_time(t: NaiveTime) -> LocalTime {
    LocalTime {
        hour: small(t.hour()),
        minute: small(t.minute()),
        second: small(t.second()),
        nanosecond: t.nanosecond(),
    }
}

pub(super) fn vector_type(kind: VectorCoordKind) -> VectorCoordinateType {
    match kind {
        VectorCoordKind::Int8 => VectorCoordinateType::Integer8,
        VectorCoordKind::Int16 => VectorCoordinateType::Integer16,
        VectorCoordKind::Int32 => VectorCoordinateType::Integer32,
        VectorCoordKind::Int64 => VectorCoordinateType::Integer64,
        VectorCoordKind::Float16 => VectorCoordinateType::Float16,
        VectorCoordKind::BFloat16 => VectorCoordinateType::BFloat16,
        VectorCoordKind::Float32 => VectorCoordinateType::Float32,
        VectorCoordKind::Float64 => VectorCoordinateType::Float64,
    }
}

/// The app's kind for the engine's query type.
pub fn query_kind(t: QueryType) -> QueryKind {
    match t {
        QueryType::Read => QueryKind::Read,
        QueryType::Write => QueryKind::Write,
        QueryType::ReadWrite => QueryKind::ReadWrite,
        QueryType::Schema => QueryKind::Schema,
    }
}

fn operator(node: &relate::PlanNode) -> Operator {
    Operator {
        id: node.id,
        name: node.operator.clone(),
        details: node.details.clone(),
        identifiers: node.identifiers.clone(),
        estimated_rows: node.estimated_rows(),
        actual_rows: node.metrics.as_ref().map(|m| m.rows),
        db_hits: node.metrics.as_ref().map(|m| m.db_hits),
        time_ns: node
            .metrics
            .as_ref()
            .map(|m| u64::try_from(m.time_ns).unwrap_or(u64::MAX)),
        children: node.children.iter().map(operator).collect(),
    }
}

fn notification(n: &relate::Notification) -> Notification {
    let remedy = n.remedy().trim();
    Notification {
        code: n.code().to_owned(),
        gql_status: n.gql_status().to_owned(),
        severity: match n.severity() {
            NotificationSeverity::Information => Severity::Information,
            NotificationSeverity::Warning => Severity::Warning,
        },
        category: match n.category() {
            NotificationCategory::Performance => Category::Performance,
            NotificationCategory::Unrecognized => Category::Unrecognized,
            NotificationCategory::Deprecation => Category::Deprecation,
            NotificationCategory::Schema => Category::Schema,
            NotificationCategory::Hint => Category::Hint,
        },
        title: n.title().to_owned(),
        description: n.description().to_owned(),
        remedy: (!remedy.is_empty()).then(|| remedy.to_owned()),
        operator_id: n.operator_id(),
    }
}

/// The app's parameters as the engine's, or why one cannot be a parameter.
pub fn params(params: &BTreeMap<String, Value>) -> Result<BTreeMap<String, relate::Value>, String> {
    params
        .iter()
        .map(|(name, value)| {
            param(value)
                .map(|value| (name.clone(), value))
                .map_err(|why| format!("parameter `{name}`: {why}"))
        })
        .collect()
}

/// One app value as an engine parameter value. Nodes, relationships and paths
/// are refused: they are results, not values a statement can be given.
pub fn param(value: &Value) -> Result<relate::Value, String> {
    use relate::Value as E;
    Ok(match value {
        Value::Null => E::Null,
        Value::Boolean(b) => E::Bool(*b),
        Value::Integer(i) => E::Int(*i),
        Value::Float(x) => E::Float(*x),
        Value::String(s) => E::String(Arc::from(s.as_str())),
        Value::Bytes(bytes) => E::Bytes(Arc::from(bytes.as_slice())),
        Value::List(items) => E::List(Arc::new(
            items.iter().map(param).collect::<Result<Vec<_>, _>>()?,
        )),
        Value::Map(map) => E::map(
            map.iter()
                .map(|(k, v)| Ok((k.clone(), param(v)?)))
                .collect::<Result<BTreeMap<_, _>, String>>()?,
        ),
        Value::Node(_) | Value::Relationship(_) | Value::Path(_) => {
            return Err("a node, relationship or path cannot be a parameter".into());
        }
        Value::Point(p) => E::Point(PointValue {
            srid: p.srid,
            x: p.x,
            y: p.y,
            z: p.z,
        }),
        Value::Date(d) => E::Temporal(engine_date(d)?),
        Value::LocalTime(t) => E::Temporal(relate::Temporal::LocalTime(naive_time(t)?)),
        Value::Time(t) => E::Temporal(relate::Temporal::Time {
            time: naive_time(&t.time)?,
            offset: t.offset_seconds,
        }),
        Value::LocalDateTime(dt) => {
            let time = naive_time(&dt.time)?;
            match engine_date(&dt.date)? {
                relate::Temporal::Date(date) => {
                    E::Temporal(relate::Temporal::LocalDateTime(date.and_time(time)))
                }
                _ => E::Temporal(relate::Temporal::CivilDateTime {
                    year: dt.date.year,
                    month: u32::from(dt.date.month),
                    day: u32::from(dt.date.day),
                    time,
                }),
            }
        }
        Value::DateTime(dt) => {
            let wall = naive_date(&dt.date)
                .ok_or("a zoned datetime this far from today cannot be a parameter")?
                .and_time(naive_time(&dt.time)?);
            let utc = wall
                .checked_sub_signed(TimeDelta::seconds(i64::from(dt.offset_seconds)))
                .ok_or("the datetime is out of range")?;
            E::Temporal(relate::Temporal::DateTime {
                utc,
                offset: dt.offset_seconds,
                zone: dt.zone.clone(),
            })
        }
        Value::Duration(d) => E::Temporal(relate::Temporal::Duration {
            months: d.months,
            days: d.days,
            nanos: d.total_nanos(),
        }),
        Value::Uuid(uuid) => E::Uuid(uuid.0),
        Value::Vector(v) => {
            let kind = engine_vector_type(v.coordinate_type);
            let coords: Vec<Coord> = match &v.coordinates {
                VectorCoordinates::Integer(c) => c.iter().map(|&i| Coord::I(i)).collect(),
                VectorCoordinates::Float(c) => c.iter().map(|&x| Coord::F(x)).collect(),
            };
            let packed = VectorCoords::try_from_coords(kind, coords.into_iter())
                .map_err(|why| format!("not a valid {}: {why:?}", v.type_name()))?;
            E::try_vector(kind, packed)?
        }
    })
}

fn naive_date(d: &Date) -> Option<NaiveDate> {
    NaiveDate::from_ymd_opt(
        i32::try_from(d.year).ok()?,
        u32::from(d.month),
        u32::from(d.day),
    )
}

/// A date the engine can hold: a chrono date when it fits, the engine's
/// civil date for years beyond chrono's range.
fn engine_date(d: &Date) -> Result<relate::Temporal, String> {
    if let Some(date) = naive_date(d) {
        return Ok(relate::Temporal::Date(date));
    }
    if !(1..=12).contains(&d.month) || !(1..=31).contains(&d.day) || i32::try_from(d.year).is_ok() {
        return Err(format!("{d} is not a date"));
    }
    Ok(relate::Temporal::CivilDate {
        year: d.year,
        month: u32::from(d.month),
        day: u32::from(d.day),
    })
}

fn naive_time(t: &LocalTime) -> Result<NaiveTime, String> {
    NaiveTime::from_hms_nano_opt(
        u32::from(t.hour),
        u32::from(t.minute),
        u32::from(t.second),
        t.nanosecond,
    )
    .ok_or_else(|| format!("{t} is not a time of day"))
}

pub(super) fn engine_vector_type(t: VectorCoordinateType) -> VectorCoordKind {
    match t {
        VectorCoordinateType::Integer8 => VectorCoordKind::Int8,
        VectorCoordinateType::Integer16 => VectorCoordKind::Int16,
        VectorCoordinateType::Integer32 => VectorCoordKind::Int32,
        VectorCoordinateType::Integer64 => VectorCoordKind::Int64,
        VectorCoordinateType::Float16 => VectorCoordKind::Float16,
        VectorCoordinateType::BFloat16 => VectorCoordKind::BFloat16,
        VectorCoordinateType::Float32 => VectorCoordKind::Float32,
        VectorCoordinateType::Float64 => VectorCoordKind::Float64,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_and_time_fields_convert_without_panicking() {
        let last = NaiveDate::from_ymd_opt(9999, 12, 31).unwrap();
        assert_eq!(
            date(last),
            Date {
                year: 9999,
                month: 12,
                day: 31
            }
        );
        // A leap second: chrono keeps the second at 59 and the extra second
        // in the nanoseconds.
        let latest = NaiveTime::from_hms_nano_opt(23, 59, 59, 1_999_999_999).unwrap();
        let time = local_time(latest);
        assert_eq!((time.hour, time.minute, time.second), (23, 59, 59));
        assert_eq!(time.nanosecond, 1_999_999_999);
        // Out of range from the engine: saturated, not a panic.
        assert_eq!(civil_date(2026, 255, 256).day, u8::MAX);
        assert_eq!(civil_date(2026, u32::MAX, 31).month, u8::MAX);
        assert_eq!(small(59), 59);
    }
}
