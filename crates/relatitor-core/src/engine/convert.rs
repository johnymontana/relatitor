//! Engine results to the app's result model (issue #6).
//!
//! This is the one place that reads the `relate` crate's result types. The
//! rest of the app reads [`crate::result`], which the web engine will also
//! produce. A plain run, an `EXPLAIN` and a `PROFILE` all come back from the
//! engine as a `relate::QueryResult` and all go through [`result_set`]:
//! `EXPLAIN` gives no rows and a plan, `PROFILE` gives rows and a plan with
//! measured rows.

use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, Timelike};
use relate::{NotificationCategory, NotificationSeverity, QueryType};
use relate_model::{Coord, VectorCoordKind};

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
        month: u8::try_from(month).expect("a month fits in u8"),
        day: u8::try_from(day).expect("a day fits in u8"),
    }
}

fn local_time(t: NaiveTime) -> LocalTime {
    let small = |n: u32| u8::try_from(n).expect("an hour, minute or second fits in u8");
    LocalTime {
        hour: small(t.hour()),
        minute: small(t.minute()),
        second: small(t.second()),
        nanosecond: t.nanosecond(),
    }
}

fn vector_type(kind: VectorCoordKind) -> VectorCoordinateType {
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

fn query_kind(t: QueryType) -> QueryKind {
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
