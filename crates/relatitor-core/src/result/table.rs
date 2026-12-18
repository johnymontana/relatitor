//! The Table view's logic, with no UI (issue #25): sorting rows on the client,
//! the text of a cell for copying, the rows as TSV, CSV and JSON, the note on
//! what copy and export cover, and the width a column starts at.
//!
//! Cell text is what `relate query --csv` writes, so a copied cell and an
//! exported file read the same as the CLI's output: strings bare, `null` as
//! an empty cell, nested strings quoted, nodes as `(:Label {key: value})`,
//! relationships as `[:TYPE {key: value}]`, paths without arrows, points as
//! `point({srid: 4326, x: …, y: …})` and vectors as
//! `vector([…], 3, FLOAT32 NOT NULL)`. CSV adds what the CLI's CSV writer
//! adds: RFC 4180 quoting, a tab written as `\t`, and a `'` before a cell
//! that starts with `=`, `+`, `-`, `@` or a carriage return, so that a
//! spreadsheet does not read it as a formula. A copied cell is the bare text,
//! without that guard.
//!
//! The rows are the rows kept: the row limit is a display limit (ADR-0048),
//! so a truncated result copies and exports the kept rows, and
//! [`copy_note`] says so.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use super::display::{
    collection_summary, format_float, group_thousands, node_caption, path_caption, point_text,
    readable_date, readable_local_datetime, readable_local_time, readable_time,
    relationship_caption,
};
use super::set::{Column, ColumnType, ResultSet};
use super::temporal::{Date, DateTime, LocalDateTime, LocalTime, Time};
use super::value::{Map, Node, Path, Point, Relationship, Value, Vector, VectorCoordinates};
use super::zoned::{Tz, readable_datetime_in};
use crate::graph::{LABEL_SLOTS, LabelSlots};

/// Display metadata for ranked rows. Copy and export use the original values.
pub struct RankedTable {
    pub source: String,
    pub score_column: Option<usize>,
}

/// Which way a sorted column runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SortDirection {
    Ascending,
    Descending,
}

impl SortDirection {
    /// The other way.
    pub fn reversed(self) -> Self {
        match self {
            Self::Ascending => Self::Descending,
            Self::Descending => Self::Ascending,
        }
    }

    /// `ascending` or `descending`, for a tooltip or a label.
    pub fn word(self) -> &'static str {
        match self {
            Self::Ascending => "ascending",
            Self::Descending => "descending",
        }
    }
}

/// The group a value sorts in. Groups sort in this order; null is last.
fn group(value: &Value) -> u8 {
    match value {
        Value::Integer(_) | Value::Float(_) => 0,
        Value::String(_) => 1,
        Value::Boolean(_) => 2,
        Value::Date(_) => 3,
        Value::LocalTime(_) => 4,
        Value::Time(_) => 5,
        Value::LocalDateTime(_) => 6,
        Value::DateTime(_) => 7,
        Value::Duration(_) => 8,
        Value::Null => u8::MAX,
        _ => 9,
    }
}

/// A total order over values, for sorting a column: numbers (integers and
/// floats compared exactly, together), then text, booleans, each kind of date
/// and time by its value, durations, and the rest by their cell text; null
/// last. NaN sorts after every other number.
pub fn compare_values(a: &Value, b: &Value) -> Ordering {
    let by_group = group(a).cmp(&group(b));
    if by_group != Ordering::Equal {
        return by_group;
    }
    match (a, b) {
        (Value::Integer(x), Value::Integer(y)) => x.cmp(y),
        (Value::Float(x), Value::Float(y)) => compare_floats(*x, *y),
        (Value::Integer(x), Value::Float(y)) => compare_int_float(*x, *y),
        (Value::Float(x), Value::Integer(y)) => compare_int_float(*y, *x).reverse(),
        (Value::String(x), Value::String(y)) => x.cmp(y),
        (Value::Boolean(x), Value::Boolean(y)) => x.cmp(y),
        (Value::Date(x), Value::Date(y)) => x.cmp(y),
        (Value::LocalTime(x), Value::LocalTime(y)) => x.cmp(y),
        (Value::Time(x), Value::Time(y)) => time_key(x).cmp(&time_key(y)),
        (Value::LocalDateTime(x), Value::LocalDateTime(y)) => x.cmp(y),
        (Value::DateTime(x), Value::DateTime(y)) => datetime_key(x).cmp(&datetime_key(y)),
        (Value::Duration(x), Value::Duration(y)) => {
            (x.months, x.days, x.total_nanos()).cmp(&(y.months, y.days, y.total_nanos()))
        }
        (Value::Null, Value::Null) => Ordering::Equal,
        _ => cell_text(a).cmp(&cell_text(b)),
    }
}

/// Floats in order, with NaN after every number and equal to itself.
fn compare_floats(x: f64, y: f64) -> Ordering {
    match (x.is_nan(), y.is_nan()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        (false, false) => x.partial_cmp(&y).unwrap_or(Ordering::Equal),
    }
}

/// An integer against a float, exactly: `2^53 + 1` is more than `2^53` as a
/// float, though the integer rounds to it.
fn compare_int_float(i: i64, f: f64) -> Ordering {
    if f.is_nan() {
        return Ordering::Less;
    }
    // 2^63 as a float: every i64 is below it, and every float at or above it
    // is above every i64.
    const LIMIT: f64 = 9_223_372_036_854_775_808.0;
    if f >= LIMIT {
        return Ordering::Less;
    }
    if f < -LIMIT {
        return Ordering::Greater;
    }
    let whole = f.trunc();
    // In range, so the cast is exact.
    let whole_int = whole as i64;
    match i.cmp(&whole_int) {
        Ordering::Equal => 0f64.partial_cmp(&(f - whole)).unwrap_or(Ordering::Equal),
        other => other,
    }
}

/// Seconds since midnight UTC, then nanoseconds: the instant a zoned time
/// names.
fn time_key(t: &Time) -> (i64, u32) {
    (
        seconds_of_day(&t.time) - i64::from(t.offset_seconds),
        t.time.nanosecond,
    )
}

fn seconds_of_day(t: &LocalTime) -> i64 {
    i64::from(t.hour) * 3600 + i64::from(t.minute) * 60 + i64::from(t.second)
}

/// Seconds since 1970-01-01T00:00Z, then nanoseconds: the instant a zoned
/// date and time names, whatever its zone.
fn datetime_key(dt: &DateTime) -> (i128, u32) {
    let days = i128::from(days_from_civil(&dt.date));
    let seconds =
        days * 86_400 + i128::from(seconds_of_day(&dt.time)) - i128::from(dt.offset_seconds);
    (seconds, dt.time.nanosecond)
}

/// Days since 1970-01-01 in the proleptic Gregorian calendar (Howard
/// Hinnant's `days_from_civil`), for any year an `i64` holds a day count of.
fn days_from_civil(date: &Date) -> i64 {
    let (month, day) = (i64::from(date.month), i64::from(date.day));
    let year = date.year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let day_of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The order of `rows` sorted by `column`, as indexes into `rows`. Stable: rows
/// with equal values keep their order. Null sorts last in both directions. A
/// row without that column sorts as null.
pub fn sorted_order(rows: &[Vec<Value>], column: usize, direction: SortDirection) -> Vec<usize> {
    let mut order: Vec<usize> = (0..rows.len()).collect();
    let null = Value::Null;
    order.sort_by(|&a, &b| {
        let x = rows[a].get(column).unwrap_or(&null);
        let y = rows[b].get(column).unwrap_or(&null);
        match (matches!(x, Value::Null), matches!(y, Value::Null)) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            (false, false) => match direction {
                SortDirection::Ascending => compare_values(x, y),
                SortDirection::Descending => compare_values(y, x),
            },
        }
    });
    order
}

/// The text of a cell, for copying: a string as it is, null as nothing, and
/// every other value as `relate query --csv` writes it (see the module
/// documentation).
pub fn cell_text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        other => {
            let mut out = String::new();
            write_value(&mut out, other);
            out
        }
    }
}

/// A value as the engine's display form spells it inside a list or a map:
/// strings in double quotes (not escaped, as the CLI writes them), null as
/// `null`.
fn write_value(out: &mut String, value: &Value) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Boolean(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Integer(i) => out.push_str(&i.to_string()),
        Value::Float(f) => out.push_str(&float_text(*f)),
        Value::String(s) => {
            out.push('"');
            out.push_str(s);
            out.push('"');
        }
        Value::Bytes(bytes) => {
            // The engine's display form of a byte array: its bytes as numbers.
            out.push('[');
            for (i, byte) in bytes.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push_str(&byte.to_string());
            }
            out.push(']');
        }
        Value::List(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                write_value(out, item);
            }
            out.push(']');
        }
        Value::Map(map) => write_map(out, map),
        Value::Node(node) => write_node(out, node),
        Value::Relationship(rel) => write_relationship(out, rel),
        Value::Path(path) => write_path(out, path),
        Value::Point(p) => write_point(out, p),
        Value::Date(d) => out.push_str(&d.to_string()),
        Value::Time(t) => {
            write_time_of_day(out, &t.time);
            write_offset(out, t.offset_seconds);
        }
        Value::LocalTime(t) => write_time_of_day(out, t),
        Value::LocalDateTime(dt) => write_local_datetime(out, dt),
        Value::DateTime(dt) => write_datetime(out, dt),
        Value::Duration(d) => out.push_str(&d.to_string()),
        Value::Vector(v) => write_vector(out, v),
        Value::Uuid(u) => out.push_str(&u.to_string()),
    }
}

/// A float as the engine writes it: `1.0` for a whole number (in full, with
/// no exponent), `NaN`, `Inf`, `-Inf`.
fn float_text(f: f64) -> String {
    if f.is_nan() {
        "NaN".into()
    } else if f.is_infinite() {
        if f < 0. { "-Inf" } else { "Inf" }.into()
    } else if f.fract() == 0. {
        format!("{f}.0")
    } else {
        format!("{f}")
    }
}

/// `{key: value, …}` with the keys bare, in order.
fn write_map(out: &mut String, map: &Map) {
    out.push('{');
    for (i, (key, value)) in map.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        out.push_str(key);
        out.push_str(": ");
        write_value(out, value);
    }
    out.push('}');
}

/// ` {key: value, …}`, or nothing when there are no properties.
fn write_properties(out: &mut String, properties: &Map) {
    if !properties.is_empty() {
        out.push(' ');
        write_map(out, properties);
    }
}

fn write_node(out: &mut String, node: &Node) {
    out.push_str("(:");
    out.push_str(&node.labels.join(":"));
    write_properties(out, &node.properties);
    out.push(')');
}

fn write_relationship(out: &mut String, rel: &Relationship) {
    out.push_str("[:");
    out.push_str(&rel.rel_type);
    write_properties(out, &rel.properties);
    out.push(']');
}

/// The nodes joined by their relationships, without direction:
/// `(:A)-[:R]-(:B)`.
fn write_path(out: &mut String, path: &Path) {
    for (i, node) in path.nodes.iter().enumerate() {
        if i > 0 {
            match path.relationships.get(i - 1) {
                Some(rel) => {
                    out.push('-');
                    write_relationship(out, rel);
                    out.push('-');
                }
                None => out.push_str("--"),
            }
        }
        write_node(out, node);
    }
}

/// `point({srid: 4326, x: -9.1393, y: 38.7223})`; the coordinates in their
/// shortest form, with no forced `.0`.
fn write_point(out: &mut String, p: &Point) {
    out.push_str(&format!("point({{srid: {}, x: {}, y: {}", p.srid, p.x, p.y));
    if let Some(z) = p.z {
        out.push_str(&format!(", z: {z}"));
    }
    out.push_str("})");
}

/// `vector([0.5, 1.0], 2, FLOAT32 NOT NULL)`.
fn write_vector(out: &mut String, v: &Vector) {
    out.push_str("vector([");
    let coordinates: Vec<String> = match &v.coordinates {
        VectorCoordinates::Float(c) => c.iter().map(|x| float_text(*x)).collect(),
        VectorCoordinates::Integer(c) => c.iter().map(i64::to_string).collect(),
    };
    out.push_str(&coordinates.join(", "));
    out.push_str(&format!(
        "], {}, {} NOT NULL)",
        v.dimensions(),
        v.coordinate_type.name()
    ));
}

/// `.` and the nanoseconds without trailing zeros, or nothing when zero.
fn write_fraction(out: &mut String, nanos: u32) {
    if nanos != 0 {
        let digits = format!("{nanos:09}");
        out.push('.');
        out.push_str(digits.trim_end_matches('0'));
    }
}

/// A time of day as the engine writes it: seconds only when they are not
/// zero, `09:30`, `09:30:05`, `09:30:00.5`.
fn write_time_of_day(out: &mut String, t: &LocalTime) {
    out.push_str(&format!("{:02}:{:02}", t.hour, t.minute));
    if t.second != 0 || t.nanosecond != 0 {
        out.push_str(&format!(":{:02}", t.second));
        write_fraction(out, t.nanosecond);
    }
}

/// `HH:MM:SS` always, then the fraction.
fn write_full_time(out: &mut String, t: &LocalTime) {
    out.push_str(&format!("{:02}:{:02}:{:02}", t.hour, t.minute, t.second));
    write_fraction(out, t.nanosecond);
}

/// `Z` for UTC, otherwise `+HH:MM`, with `:SS` when the offset has seconds.
fn write_offset(out: &mut String, offset_seconds: i32) {
    if offset_seconds == 0 {
        out.push('Z');
        return;
    }
    let sign = if offset_seconds < 0 { '-' } else { '+' };
    let total = offset_seconds.unsigned_abs();
    let (hours, minutes, seconds) = (total / 3600, (total % 3600) / 60, total % 60);
    out.push_str(&format!("{sign}{hours:02}:{minutes:02}"));
    if seconds != 0 {
        out.push_str(&format!(":{seconds:02}"));
    }
}

fn write_local_datetime(out: &mut String, dt: &LocalDateTime) {
    out.push_str(&dt.date.to_string());
    out.push('T');
    write_full_time(out, &dt.time);
}

fn write_datetime(out: &mut String, dt: &DateTime) {
    out.push_str(&dt.date.to_string());
    out.push('T');
    write_full_time(out, &dt.time);
    write_offset(out, dt.offset_seconds);
    if let Some(zone) = &dt.zone {
        let offset_only =
            zone.eq_ignore_ascii_case("z") || zone.starts_with('+') || zone.starts_with('-');
        if !offset_only {
            out.push('[');
            out.push_str(zone);
            out.push(']');
        }
    }
}

/// A cell for TSV: a tab, a newline and a carriage return inside it written
/// as `\t`, `\n` and `\r`, so that each row stays one line.
pub(crate) fn tsv_cell(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out
}

/// The rows `order` names, in that order, as tab-separated values: each row's
/// cells in `columns` (all of them when `None`), joined by tabs, each row
/// ending in `\n`. A tab or a newline inside a cell is written `\t` or `\n`.
/// An index past the end of `rows` is skipped.
pub fn to_tsv(rows: &[Vec<Value>], order: &[usize], columns: Option<&[usize]>) -> String {
    let mut out = String::new();
    for row in order.iter().filter_map(|&i| rows.get(i)) {
        let cells: Vec<String> = match columns {
            Some(columns) => columns
                .iter()
                .map(|&c| row.get(c).map_or_else(String::new, cell_text))
                .collect(),
            None => row.iter().map(cell_text).collect(),
        };
        let cells: Vec<String> = cells.iter().map(|c| tsv_cell(c)).collect();
        out.push_str(&cells.join("\t"));
        out.push('\n');
    }
    out
}

/// The column names as one TSV line, ending in `\n`.
pub fn tsv_header(result: &ResultSet, columns: Option<&[usize]>) -> String {
    let names: Vec<String> = match columns {
        Some(columns) => columns
            .iter()
            .filter_map(|&c| result.columns.get(c))
            .map(|c| tsv_cell(&c.name))
            .collect(),
        None => result.columns.iter().map(|c| tsv_cell(&c.name)).collect(),
    };
    format!("{}\n", names.join("\t"))
}

/// One CSV field as the CLI writes it: a tab as `\t`, a `'` before a field
/// that a spreadsheet would read as a formula, and quotes when the field holds
/// a comma, a quote or a line break.
pub(crate) fn csv_field(text: &str) -> String {
    let mut field = text.replace('\t', "\\t");
    if field.starts_with(['=', '+', '-', '@', '\r']) {
        field.insert(0, '\'');
    }
    if field.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field
    }
}

/// The result as CSV: a header row of column names, then the rows `order`
/// names, in that order. RFC 4180 quoting, `\n` at the end of every line on
/// every platform, and the same text in each cell as `relate query --csv`
/// writes.
pub fn to_csv(result: &ResultSet, order: &[usize]) -> String {
    let mut out = String::new();
    let header: Vec<String> = result.columns.iter().map(|c| csv_field(&c.name)).collect();
    out.push_str(&header.join(","));
    out.push('\n');
    for row in order.iter().filter_map(|&i| result.rows.get(i)) {
        let fields: Vec<String> = row.iter().map(|v| csv_field(&cell_text(v))).collect();
        out.push_str(&fields.join(","));
        out.push('\n');
    }
    out
}

/// The result as JSON: an array with one object per row, in the order `order`
/// names, keyed by column name, each value in the typed form the Raw tab shows
/// (`{"type": "INTEGER", "value": 1}`).
pub fn to_json(result: &ResultSet, order: &[usize]) -> serde_json::Value {
    let rows = order
        .iter()
        .filter_map(|&i| result.rows.get(i))
        .map(|row| {
            let object: serde_json::Map<String, serde_json::Value> = result
                .columns
                .iter()
                .zip(row)
                .map(|(column, value)| {
                    (
                        column.name.clone(),
                        serde_json::to_value(value).expect("a value always serializes"),
                    )
                })
                .collect();
            serde_json::Value::Object(object)
        })
        .collect();
    serde_json::Value::Array(rows)
}

/// What copy and export cover when the row limit cut the result: "Copy and
/// export include the 1,000 rows kept, not all 52,310." `None` when every row
/// was kept.
pub fn copy_note(result: &ResultSet) -> Option<String> {
    result.truncated.then(|| {
        let kept = result.rows.len();
        let total = usize::try_from(result.total_rows).unwrap_or(usize::MAX);
        format!(
            "Copy and export include the {} {} kept, not all {}.",
            group_thousands(kept),
            if kept == 1 { "row" } else { "rows" },
            group_thousands(total)
        )
    })
}

/// The narrowest a column starts at or can be resized to, in logical pixels.
pub const MIN_COLUMN_WIDTH: f32 = 64.;
/// The widest a column starts at. Resizing can make it wider.
pub const MAX_COLUMN_WIDTH: f32 = 360.;
/// How many rows [`default_width`] reads.
pub const WIDTH_SAMPLE_ROWS: usize = 200;
/// The width of one character, in logical pixels, for the estimate.
const CHAR_WIDTH: f32 = 7.5;
/// The space around a cell's text and a chip's padding, in logical pixels.
const CELL_EXTRA: f32 = 28.;
/// The longest text [`default_width`] counts, in characters.
const MAX_COUNTED_CHARS: usize = 60;

// A header, as the app draws it (`relatitor::ui::virtual_table`, issue #313):
// the name in the CAPTION style (Fira Code 10.5 px, capitals, tracked 0.1 em),
// the type under it in the SMALL size in the mono face (Fira Code 12 px), the
// cell padding either side, and room for the sort mark. The app's tests tie
// these numbers to its typography.

/// The width of one character of a header's name, in logical pixels: Fira
/// Code's 0.6 em advance at 10.5 px, plus 0.1 em of tracking.
pub const HEADER_TITLE_CHAR_WIDTH: f32 = 7.35;
/// The width of one character of a header's type, in logical pixels: Fira
/// Code's 0.6 em advance at 12 px.
pub const HEADER_TYPE_CHAR_WIDTH: f32 = 7.2;
/// The padding of a header cell, left and right together, in logical pixels.
pub const HEADER_PADDING: f32 = 16.;
/// The room the sort mark takes, with the gap before it, in logical pixels.
/// It is always kept, so sorting a column never moves its header text.
pub const SORT_MARK_ROOM: f32 = 16.;
/// Spare room in a header, for differences between font renderers.
const HEADER_SLACK: f32 = 8.;

/// The width a header needs to show `name` and `column_type` whole, with room
/// for the sort mark, in logical pixels. Not clamped.
pub fn header_width(name: &str, column_type: &ColumnType) -> f32 {
    let title = name.chars().count() as f32 * HEADER_TITLE_CHAR_WIDTH;
    let kind = column_type.as_str().chars().count() as f32 * HEADER_TYPE_CHAR_WIDTH;
    title.max(kind) + HEADER_PADDING + SORT_MARK_ROOM + HEADER_SLACK
}

/// About how many characters a value takes in a table cell, as the cell draws
/// it (the readable date, the chip's label and caption, a list's summary).
fn display_chars(value: &Value, zone: Option<Tz>) -> usize {
    let chars = |s: &str| s.chars().take(MAX_COUNTED_CHARS + 1).count();
    match value {
        Value::Null => 4,
        Value::Boolean(_) => 5,
        Value::Integer(i) => i.to_string().len(),
        Value::Float(f) => format_float(*f).len(),
        Value::String(s) => chars(s),
        Value::Bytes(_) | Value::Uuid(_) => 36,
        Value::List(_) | Value::Map(_) => match value.vector_coordinates() {
            Some(c) if c.len() >= 8 => 14,
            _ => collection_summary(value).map_or(10, |s| chars(&s)) + 2,
        },
        Value::Vector(_) => 14,
        Value::Node(n) => chars(&node_caption(n)),
        Value::Relationship(r) => chars(&relationship_caption(r)),
        Value::Path(p) => chars(&path_caption(p)),
        Value::Point(p) => chars(&point_text(p)) + 3,
        Value::Date(d) => chars(&readable_date(d)),
        Value::Time(t) => chars(&readable_time(t)),
        Value::LocalTime(t) => chars(&readable_local_time(t)),
        Value::LocalDateTime(dt) => chars(&readable_local_datetime(dt)),
        Value::DateTime(dt) => chars(&readable_datetime_in(dt, zone)),
        Value::Duration(_) => 16,
    }
}

/// The width `column`, the column at `index` in each row, starts at: from its
/// header ([`header_width`]) and its cells in the first [`WIDTH_SAMPLE_ROWS`]
/// of `rows`, between [`MIN_COLUMN_WIDTH`] and [`MAX_COLUMN_WIDTH`].
/// Zoned date-times use the same device `zone` as the cells, or their stored
/// values when the zone is unknown.
pub fn default_width(column: &Column, index: usize, rows: &[Vec<Value>], zone: Option<Tz>) -> f32 {
    let widest = rows
        .iter()
        .take(WIDTH_SAMPLE_ROWS)
        .filter_map(|row| row.get(index))
        .map(|value| display_chars(value, zone))
        .fold(0, usize::max)
        .min(MAX_COUNTED_CHARS);
    let cells = widest as f32 * CHAR_WIDTH + CELL_EXTRA;
    cells
        .max(header_width(&column.name, &column.column_type))
        .clamp(MIN_COLUMN_WIDTH, MAX_COLUMN_WIDTH)
}

/// The width each column of `result` starts at: see [`default_width`].
pub fn default_widths(result: &ResultSet, zone: Option<Tz>) -> Vec<f32> {
    result
        .columns
        .iter()
        .enumerate()
        .map(|(index, column)| default_width(column, index, &result.rows, zone))
        .collect()
}

/// The colour slot of every first node label in `result`, assigned as the
/// graph view assigns them (`GraphModel::from_result`): most nodes first, ties
/// by name. So a node's chip in the table and its circle in the graph agree.
pub fn label_slots(result: &ResultSet) -> BTreeMap<String, u32> {
    let graph = result.graph();
    let firsts: Vec<&str> = graph
        .nodes
        .iter()
        .filter_map(|n| n.labels.first().map(String::as_str))
        .collect();
    let mut slots = LabelSlots::assign(firsts.iter().copied());
    firsts
        .into_iter()
        .map(|label| (label.to_owned(), slots.slot(label)))
        .collect()
}

/// The slot of a node with `labels`: its first label's, or [`LABEL_SLOTS`]
/// (the neutral) when it has none or the label is not in `slots`.
pub fn slot_of(slots: &BTreeMap<String, u32>, labels: &[String]) -> u32 {
    labels
        .first()
        .and_then(|label| slots.get(label).copied())
        .unwrap_or(LABEL_SLOTS)
}

#[cfg(test)]
mod tests;
