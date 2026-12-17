//! The Params panel: which `$names` a statement uses, and typed values for
//! them. Values always travel as [`Params`], never in the statement's text.

use std::fmt;

use crate::cypher::{TokenKind, tokenize};
use crate::result::{DateTime, Map, Value};
use crate::session::Params;

mod temporal_text;

/// The `$names` `statement` uses, without the `$`, each once, in the order
/// they first appear. `$0` gives `"0"`, and `` $`my name` `` gives `my name`.
/// A `$` inside a string or a comment is not a parameter.
pub fn parameter_names(statement: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for token in tokenize(statement) {
        if token.kind != TokenKind::Parameter {
            continue;
        }
        let Some(name) = parameter_name(&statement[token.range]) else {
            continue;
        };
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// The name in a parameter token, `$name` or `` $`name` ``. `None` for a
/// lone `$`.
fn parameter_name(token: &str) -> Option<String> {
    let rest = token.strip_prefix('$')?;
    let name = match rest.strip_prefix('`') {
        Some(quoted) => quoted
            .strip_suffix('`')
            .unwrap_or(quoted)
            .replace("``", "`"),
        None => rest.to_owned(),
    };
    (!name.is_empty()).then_some(name)
}

/// The `$names` `statement` uses that `params` has no value for, in the order
/// they first appear.
pub fn missing_parameters(statement: &str, params: &Params) -> Vec<String> {
    parameter_names(statement)
        .into_iter()
        .filter(|name| !params.contains_key(name))
        .collect()
}

/// How the text of a parameter's value is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ParamKind {
    /// The text as it is.
    String,
    /// A whole number, such as `42` or `-7`.
    Integer,
    /// A number, such as `3.5` or `1e6`.
    Float,
    /// `true` or `false`.
    Boolean,
    /// A calendar date, such as `2024-05-01`.
    Date,
    /// A date and a time of day, such as `2024-05-01T09:30:00+02:00`: zoned
    /// with `Z`, an offset or a zone name in brackets, local otherwise.
    Datetime,
    /// A time of day, such as `09:30:00+02:00`: zoned with `Z` or an offset,
    /// local without. A time zone's name is refused, since a time of day has
    /// no date to fix its offset.
    Time,
    /// An ISO 8601 duration, such as `P1DT2H30M`.
    Duration,
    /// No value. The text is ignored.
    Null,
    /// A JSON list or map, such as `[1, 2]` or `{"name": "Ada"}`; its numbers,
    /// strings, booleans and nulls become the same Cypher values.
    Json,
}

impl ParamKind {
    /// Every kind, in the order the panel offers them.
    pub const ALL: [ParamKind; 10] = [
        ParamKind::String,
        ParamKind::Integer,
        ParamKind::Float,
        ParamKind::Boolean,
        ParamKind::Date,
        ParamKind::Datetime,
        ParamKind::Time,
        ParamKind::Duration,
        ParamKind::Null,
        ParamKind::Json,
    ];

    /// The notice to show while editing a valid value. Skip parsing large
    /// strings and JSON on each redraw. Only datetimes can have a notice.
    pub fn diagnostic(self, text: &str) -> Option<ParamDiagnostic> {
        if self != Self::Datetime {
            return None;
        }
        match parse(self, text).ok()? {
            ParsedParam::Exact(_) => None,
            ParsedParam::Adjusted(diagnostic) => Some(diagnostic),
        }
    }

    /// The word the panel shows.
    pub fn title(self) -> &'static str {
        match self {
            Self::String => "String",
            Self::Integer => "Integer",
            Self::Float => "Float",
            Self::Boolean => "Boolean",
            Self::Date => "Date",
            Self::Datetime => "Datetime",
            Self::Time => "Time",
            Self::Duration => "Duration",
            Self::Null => "Null",
            Self::Json => "JSON",
        }
    }

    /// A value of this kind as typed, for the value field's placeholder and
    /// for messages; `None` for the kinds that need no example.
    pub fn example(self) -> Option<&'static str> {
        match self {
            Self::Date => Some("2024-05-01"),
            Self::Datetime => Some("2024-05-01T09:30:00+02:00"),
            Self::Time => Some("09:30:00+02:00"),
            Self::Duration => Some("P1DT2H30M"),
            _ => None,
        }
    }
}

/// Why a parameter row is not a value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParamError {
    NotAnInteger,
    NotANumber,
    NotABoolean,
    NotADate,
    NotADatetime,
    NotATime,
    NotADuration,
    /// A datetime names a time zone that is not in the IANA database.
    UnknownZone(String),
    /// The date is beyond the range where the zone's offset can be found.
    ZoneWithoutOffset,
    /// A datetime's offset is not one its time zone uses at that date and
    /// time.
    ZoneOffsetMismatch(String),
    /// The text is not JSON; the parser's reason.
    BadJson(String),
    /// The row has a value but no name.
    EmptyName,
    /// Two rows have this name.
    DuplicateName(String),
}

impl fmt::Display for ParamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAnInteger => f.write_str("is not a whole number"),
            Self::NotANumber => f.write_str("is not a number"),
            Self::NotABoolean => f.write_str("is not true or false"),
            Self::NotADate => example(f, "a date", ParamKind::Date),
            Self::NotADatetime => example(f, "a datetime", ParamKind::Datetime),
            Self::NotATime => example(f, "a time", ParamKind::Time),
            Self::NotADuration => example(f, "a duration", ParamKind::Duration),
            Self::UnknownZone(zone) => write!(f, "names an unknown time zone, {zone}"),
            Self::ZoneWithoutOffset => f.write_str(
                "is outside the range of the time zone rules. Give an offset, such as \
                 2024-05-01T09:30:00+02:00[Europe/Berlin]",
            ),
            Self::ZoneOffsetMismatch(zone) => {
                write!(f, "has an offset that {zone} does not use at that time")
            }
            Self::BadJson(reason) => write!(f, "is not JSON: {reason}"),
            Self::EmptyName => f.write_str("has no name"),
            Self::DuplicateName(name) => write!(f, "repeats the name ${name}"),
        }
    }
}

/// `is not <what>, such as <the kind's example>`.
fn example(f: &mut fmt::Formatter<'_>, what: &str, kind: ParamKind) -> fmt::Result {
    write!(
        f,
        "is not {what}, such as {}",
        kind.example().unwrap_or_default()
    )
}

impl std::error::Error for ParamError {}

/// An adjustment made while reading valid parameter text. The field keeps
/// the text as typed, and execution uses the value shown in the notice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParamDiagnostic {
    /// The named zone's clock skipped the requested local time.
    ClockGap { moved_to: DateTime },
}

/// An adjustment carries the value itself so it cannot disagree with the
/// value passed to the engine.
#[derive(Debug, PartialEq)]
enum ParsedParam {
    Exact(Value),
    Adjusted(ParamDiagnostic),
}

/// The value `text` gives as `kind`. Spaces around a number, a boolean, a
/// date, a datetime, a time or a duration are ignored; a string is kept as typed.
pub fn parse_param(kind: ParamKind, text: &str) -> Result<Value, ParamError> {
    Ok(match parse(kind, text)? {
        ParsedParam::Exact(value) => value,
        ParsedParam::Adjusted(ParamDiagnostic::ClockGap { moved_to }) => Value::DateTime(moved_to),
    })
}

fn parse(kind: ParamKind, text: &str) -> Result<ParsedParam, ParamError> {
    let trimmed = text.trim();
    match kind {
        ParamKind::String => Ok(Value::String(text.to_owned())),
        ParamKind::Integer => trimmed
            .parse()
            .map(Value::Integer)
            .map_err(|_| ParamError::NotAnInteger),
        ParamKind::Float => trimmed
            .parse::<f64>()
            .ok()
            .filter(|f| f.is_finite())
            .map(Value::Float)
            .ok_or(ParamError::NotANumber),
        ParamKind::Boolean => match trimmed.to_ascii_lowercase().as_str() {
            "true" => Ok(Value::Boolean(true)),
            "false" => Ok(Value::Boolean(false)),
            _ => Err(ParamError::NotABoolean),
        },
        ParamKind::Date => temporal_text::parse_date(trimmed)
            .map(Value::Date)
            .ok_or(ParamError::NotADate),
        ParamKind::Datetime => return temporal_text::parse_datetime(trimmed),
        ParamKind::Time => temporal_text::parse_time_of_day(trimmed),
        ParamKind::Duration => temporal_text::parse_duration(trimmed)
            .map(Value::Duration)
            .ok_or(ParamError::NotADuration),
        ParamKind::Null => Ok(Value::Null),
        ParamKind::Json => serde_json::from_str::<serde_json::Value>(trimmed)
            .map(|json| from_json(&json))
            .map_err(|err| ParamError::BadJson(err.to_string())),
    }
    .map(ParsedParam::Exact)
}

pub(crate) fn from_json(json: &serde_json::Value) -> Value {
    use serde_json::Value as J;
    match json {
        J::Null => Value::Null,
        J::Bool(b) => Value::Boolean(*b),
        J::Number(n) => match n.as_i64() {
            Some(i) => Value::Integer(i),
            None => Value::Float(n.as_f64().unwrap_or(f64::NAN)),
        },
        J::String(s) => Value::String(s.clone()),
        J::Array(items) => Value::List(items.iter().map(from_json).collect()),
        J::Object(entries) => Value::Map(
            entries
                .iter()
                .map(|(key, value)| (key.clone(), from_json(value)))
                .collect::<Map>(),
        ),
    }
}

/// One row of the Params panel, as typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamRow {
    /// The name, with or without its `$`.
    pub name: String,
    pub kind: ParamKind,
    pub text: String,
}

impl ParamRow {
    /// The row's name without spaces around it or a leading `$`.
    pub fn clean_name(&self) -> &str {
        let name = self.name.trim();
        name.strip_prefix('$').unwrap_or(name)
    }
}

/// The Params panel row that gives `value` back, for a statement loaded from
/// elsewhere, such as the history or a finding. Numbers, booleans, null,
/// strings, dates, datetimes and times of day (zoned and local), durations,
/// and lists and maps of numbers, booleans, null and strings round-trip.
/// Another value with no kind of its own yet becomes its text, as a string.
pub fn param_row(name: &str, value: &Value) -> ParamRow {
    let (kind, text) = match value {
        Value::Null => (ParamKind::Null, String::new()),
        Value::Boolean(b) => (ParamKind::Boolean, b.to_string()),
        Value::Integer(i) => (ParamKind::Integer, i.to_string()),
        Value::Float(f) => (ParamKind::Float, crate::result::format_float(*f)),
        Value::String(s) => (ParamKind::String, s.clone()),
        Value::Date(d) => (ParamKind::Date, d.to_string()),
        Value::DateTime(dt) => (ParamKind::Datetime, dt.to_string()),
        Value::LocalDateTime(dt) => (ParamKind::Datetime, dt.to_string()),
        Value::Time(t) => (ParamKind::Time, t.to_string()),
        Value::LocalTime(t) => (ParamKind::Time, t.to_string()),
        Value::Duration(d) => (ParamKind::Duration, d.to_string()),
        Value::List(_) | Value::Map(_) => match to_json(value) {
            Some(json) => (ParamKind::Json, json.to_string()),
            None => (ParamKind::String, value_text(value)),
        },
        other => (ParamKind::String, value_text(other)),
    };
    ParamRow {
        name: name.to_owned(),
        kind,
        text,
    }
}

/// `value` as JSON, when it is made only of JSON's kinds of value.
pub(crate) fn to_json(value: &Value) -> Option<serde_json::Value> {
    use serde_json::Value as J;
    Some(match value {
        Value::Null => J::Null,
        Value::Boolean(b) => J::Bool(*b),
        Value::Integer(i) => J::from(*i),
        Value::Float(f) => J::from(serde_json::Number::from_f64(*f)?),
        Value::String(s) => J::String(s.clone()),
        Value::List(items) => J::Array(items.iter().map(to_json).collect::<Option<_>>()?),
        Value::Map(entries) => J::Object(
            entries
                .iter()
                .map(|(key, value)| Some((key.clone(), to_json(value)?)))
                .collect::<Option<_>>()?,
        ),
        _ => return None,
    })
}

/// The text of a value that has no parameter kind of its own.
fn value_text(value: &Value) -> String {
    match value {
        Value::Uuid(u) => u.to_string(),
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

/// The parameters the rows give. A row with an empty value field gives no
/// value, so a `$name` with only an empty row is reported missing by
/// [`check`](super::check); a Null row needs no text, and an empty string is
/// the JSON `""`. A row with neither a name nor a value is skipped. The error
/// names the first row at fault, counted from 0.
pub fn params_from_rows(rows: &[ParamRow]) -> Result<Params, (usize, ParamError)> {
    let mut params = Params::new();
    let mut seen: Vec<&str> = Vec::new();
    for (at, row) in rows.iter().enumerate() {
        let name = row.clean_name();
        let empty = row.text.is_empty() && row.kind != ParamKind::Null;
        if name.is_empty() {
            if row.text.trim().is_empty() {
                continue;
            }
            return Err((at, ParamError::EmptyName));
        }
        if seen.contains(&name) {
            return Err((at, ParamError::DuplicateName(name.to_owned())));
        }
        seen.push(name);
        if empty {
            continue;
        }
        let value = parse_param(row.kind, &row.text).map_err(|err| (at, err))?;
        params.insert(name.to_owned(), value);
    }
    Ok(params)
}
