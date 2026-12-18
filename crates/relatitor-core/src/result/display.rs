//! How a value reads on screen: the pure formatting behind typed cells and
//! inspector rows (issue #26, ADR-0020, story L1).
//!
//! The app draws; this module decides the words. Everything here is plain text
//! work with no UI type, so it is tested on every platform.
//!
//! - Dates and times read as `11 Dec 2026, 14:03 +01:00 Europe/Lisbon`. Here a
//!   value is shown on its own clock and offset; a zoned date-time can be put
//!   on another zone's clock first with [`super::readable_datetime_in`]
//!   (issue #278). The exact value, for a hover, is the type's `Display` (ISO
//!   8601).
//! - Durations read in words: `1 year 2 months 3 days 4 hours 5 minutes 6.5
//!   seconds`.
//! - Numbers keep every digit a copy would need: integers without grouping,
//!   floats in the shortest form that reads back the same.
//! - Long text is folded with [`fold_text`], which never walks more of the
//!   string than it shows plus a bounded count of what is hidden.
//! - Text that is a web address is a [`Link`]; nothing here fetches it
//!   (ADR-0029).

use super::temporal::{
    Date, DateTime, Duration, LocalDateTime, LocalTime, Time, is_offset_spelling,
};
use super::value::{Node, Path, Point, Relationship, Value};

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// A date as `11 Dec 2026`. Years outside 0 to 9999 carry their sign, as ISO
/// 8601 expanded years do: `1 Jan +12345`, `15 Mar -0044`.
pub fn readable_date(d: &Date) -> String {
    let month = d
        .month
        .checked_sub(1)
        .and_then(|m| MONTHS.get(usize::from(m)))
        .map_or_else(|| format!("month {}", d.month), |m| (*m).to_owned());
    let year = if (0..=9999).contains(&d.year) {
        format!("{:04}", d.year)
    } else {
        format!("{:+05}", d.year)
    };
    format!("{} {month} {year}", d.day)
}

/// A time of day as `14:03`, with seconds only when they are not zero
/// (`14:03:05`, `14:03:05.25`).
pub fn readable_local_time(t: &LocalTime) -> String {
    let mut text = format!("{:02}:{:02}", t.hour, t.minute);
    if t.second != 0 || t.nanosecond != 0 {
        text.push_str(&format!(":{:02}", t.second));
        if t.nanosecond != 0 {
            let digits = format!("{:09}", t.nanosecond);
            text.push('.');
            text.push_str(digits.trim_end_matches('0'));
        }
    }
    text
}

/// A time with its offset: `14:03 +01:00`, `09:00 UTC`.
pub fn readable_time(t: &Time) -> String {
    format!(
        "{} {}",
        readable_local_time(&t.time),
        readable_offset(t.offset_seconds)
    )
}

/// A date and time without an offset: `11 Dec 2026, 14:03`.
pub fn readable_local_datetime(dt: &LocalDateTime) -> String {
    format!(
        "{}, {}",
        readable_date(&dt.date),
        readable_local_time(&dt.time)
    )
}

/// A date and time on its own clock, with its offset and zone name:
/// `11 Dec 2026, 14:03 +01:00 Europe/Lisbon`. A zone that is only an offset
/// is not repeated.
pub fn readable_datetime(dt: &DateTime) -> String {
    let zone = dt.zone.as_deref().filter(|z| !is_offset_spelling(z));
    // With a zone name, a zero offset reads as an offset, not as `UTC`.
    let mut text = readable_on_clock(dt, zone.is_some());
    if let Some(zone) = zone {
        text.push(' ');
        text.push_str(zone);
    }
    text
}

/// A date and time with its offset and no zone name: `11 Dec 2026, 14:03
/// +01:00`. A zero offset reads as `UTC`, or as `+00:00` when `numeric_zero`.
pub(super) fn readable_on_clock(dt: &DateTime, numeric_zero: bool) -> String {
    let offset = if numeric_zero && dt.offset_seconds == 0 {
        "+00:00".to_owned()
    } else {
        readable_offset(dt.offset_seconds)
    };
    format!(
        "{}, {} {offset}",
        readable_date(&dt.date),
        readable_local_time(&dt.time),
    )
}

/// `UTC` for a zero offset, otherwise `+01:00`, with seconds when it has them.
fn readable_offset(offset_seconds: i32) -> String {
    if offset_seconds == 0 {
        return "UTC".into();
    }
    let sign = if offset_seconds < 0 { '-' } else { '+' };
    let total = offset_seconds.unsigned_abs();
    let (hours, minutes, seconds) = (total / 3600, (total % 3600) / 60, total % 60);
    if seconds == 0 {
        format!("{sign}{hours:02}:{minutes:02}")
    } else {
        format!("{sign}{hours:02}:{minutes:02}:{seconds:02}")
    }
}

/// A duration in words: `1 year 2 months 3 days 4 hours 5 minutes 6.5
/// seconds`. Parts that are zero are left out; a zero duration is `0 seconds`.
/// A duration whose parts are all negative reads with one leading minus
/// (`-1 day 2 hours`); one with mixed signs gives each part its own.
pub fn duration_in_words(d: &Duration) -> String {
    let nanos = d.total_nanos();
    let per_second: i128 = 1_000_000_000;
    let negative_time = nanos < 0;
    let abs = nanos.unsigned_abs();
    let whole = abs / per_second as u128;
    let fraction = (abs % per_second as u128) as u32;
    let signed = |v: u128| -> i128 {
        let v = v as i128;
        if negative_time { -v } else { v }
    };
    let hours = signed(whole / 3600);
    let minutes = signed((whole % 3600) / 60);
    let seconds = signed(whole % 60);
    let months = i128::from(d.months);
    // (amount, has a fraction, unit)
    let parts: [(i128, Option<u32>, &str); 6] = [
        (months / 12, None, "year"),
        (months % 12, None, "month"),
        (i128::from(d.days), None, "day"),
        (hours, None, "hour"),
        (minutes, None, "minute"),
        (seconds, Some(fraction), "second"),
    ];
    let shown: Vec<_> = parts
        .iter()
        .filter(|(n, f, _)| *n != 0 || f.is_some_and(|f| f != 0))
        .collect();
    if shown.is_empty() {
        return "0 seconds".into();
    }
    let all_negative = shown
        .iter()
        .all(|(n, f, _)| *n < 0 || (*n == 0 && f.is_some() && negative_time));
    let mut words = Vec::with_capacity(shown.len());
    for (amount, fraction, unit) in shown {
        let negative = *amount < 0 || (*amount == 0 && fraction.is_some() && negative_time);
        let mut number = amount.unsigned_abs().to_string();
        let mut plural = number != "1";
        if let Some(f) = fraction.filter(|f| *f != 0) {
            let digits = format!("{f:09}");
            number.push('.');
            number.push_str(digits.trim_end_matches('0'));
            plural = true;
        }
        let sign = if negative && !all_negative { "-" } else { "" };
        let s = if plural { "s" } else { "" };
        words.push(format!("{sign}{number} {unit}{s}"));
    }
    let text = words.join(" ");
    if all_negative {
        format!("-{text}")
    } else {
        text
    }
}

/// A float in the shortest form that reads back as the same value, with `.0`
/// on whole numbers so it does not read as an integer. Very large and very
/// small magnitudes are written in scientific form (`1e300`, `2.5e-7`), since
/// the plain form of `1e300` is 301 digits. Not-a-number and the infinities
/// are spelled as Cypher spells them.
pub fn format_float(f: f64) -> String {
    if f.is_nan() {
        return "NaN".into();
    }
    if f.is_infinite() {
        return if f > 0. { "Infinity" } else { "-Infinity" }.into();
    }
    let magnitude = f.abs();
    if magnitude >= 1e16 || (magnitude > 0. && magnitude < 1e-6) {
        return format!("{f:e}");
    }
    let text = f.to_string();
    if text.contains('.') {
        text
    } else {
        format!("{text}.0")
    }
}

/// An integer as plain digits with no grouping, so copying it gives the value.
pub fn format_integer(i: i64) -> String {
    i.to_string()
}

/// How many characters of hidden text [`fold_text`] counts exactly. Past this
/// the count is a lower bound ([`Folded::exact`] is false), so folding a huge
/// string costs no more than folding one of this size.
pub const HIDDEN_COUNT_LIMIT: usize = 64 * 1024;

/// Text cut to fit, and what was left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Folded<'a> {
    /// The part to draw: at most the asked number of characters and lines,
    /// cut on a character boundary, without the line break it stopped at.
    pub shown: &'a str,
    /// Characters left out, line breaks included. A lower bound when
    /// [`exact`](Self::exact) is false.
    pub hidden_chars: usize,
    /// Whole lines left out (line breaks after the cut). A lower bound when
    /// [`exact`](Self::exact) is false.
    pub hidden_lines: usize,
    /// Whether the counts are exact.
    pub exact: bool,
}

impl Folded<'_> {
    /// Whether anything was left out.
    pub fn is_folded(&self) -> bool {
        self.hidden_chars > 0
    }

    /// The hidden amount as a short note: `+1,234` characters, with `+` at the
    /// end when the count is only a lower bound.
    pub fn hidden_note(&self) -> String {
        let mut text = format!("+{}", group_thousands(self.hidden_chars));
        if !self.exact {
            text.push('+');
        }
        text
    }
}

/// `text` cut to at most `max_lines` lines and `max_chars` characters. The
/// work done is bounded by `max_chars` plus [`HIDDEN_COUNT_LIMIT`], whatever
/// the length of `text`.
pub fn fold_text(text: &str, max_lines: usize, max_chars: usize) -> Folded<'_> {
    let mut lines = 1;
    let mut cut = text.len();
    let mut skip_break = false;
    let limit = if max_lines == 0 { 0 } else { max_chars };
    for (count, (index, c)) in text.char_indices().enumerate() {
        if count >= limit {
            cut = index;
            break;
        }
        if c == '\n' {
            if lines >= max_lines {
                cut = index;
                skip_break = true;
                break;
            }
            lines += 1;
        }
    }
    let shown = &text[..cut];
    let shown = if skip_break {
        shown.strip_suffix('\r').unwrap_or(shown)
    } else {
        shown
    };
    let rest = &text[shown.len()..];
    if rest.is_empty() {
        return Folded {
            shown,
            hidden_chars: 0,
            hidden_lines: 0,
            exact: true,
        };
    }
    let (counted, exact) = if rest.len() <= HIDDEN_COUNT_LIMIT {
        (rest, true)
    } else {
        let mut end = HIDDEN_COUNT_LIMIT;
        while !rest.is_char_boundary(end) {
            end -= 1;
        }
        (&rest[..end], false)
    };
    Folded {
        shown,
        hidden_chars: counted.chars().count(),
        hidden_lines: counted.bytes().filter(|b| *b == b'\n').count(),
        exact,
    }
}

/// `1 row`, `3 rows`.
pub fn rows_words(n: usize) -> String {
    format!(
        "{} {}",
        group_thousands(n),
        if n == 1 { "row" } else { "rows" }
    )
}

/// `1234567` as `1,234,567`, for counts shown to a person (never for values).
pub fn group_thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// What a link points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkKind {
    /// A web page.
    Web,
    /// An image file. Drawn as a link while remote images are off (ADR-0029).
    Image,
}

/// A string that is a web address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Link<'a> {
    pub url: &'a str,
    pub kind: LinkKind,
}

/// The longest text read as a link.
pub const MAX_LINK_LEN: usize = 2048;

const IMAGE_EXTENSIONS: [&str; 7] = ["png", "jpg", "jpeg", "gif", "webp", "svg", "avif"];

/// `text` as a link when the whole of it is an `http://` or `https://`
/// address with a host, no spaces or control characters, and at most
/// [`MAX_LINK_LEN`] bytes. Any other text, including other schemes such as
/// `javascript:` or `file:`, is not a link.
pub fn as_link(text: &str) -> Option<Link<'_>> {
    if text.len() > MAX_LINK_LEN || text.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let lower_prefix = |prefix: &str| {
        text.get(..prefix.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(prefix))
    };
    let rest = if lower_prefix("https://") {
        &text[8..]
    } else if lower_prefix("http://") {
        &text[7..]
    } else {
        return None;
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    let host_and_port = authority.rsplit('@').next().unwrap_or(authority);
    let host = if host_and_port.starts_with('[') {
        // An IPv6 literal: `[::1]:8080`.
        host_and_port
            .find(']')
            .map_or("", |end| &host_and_port[1..end])
    } else {
        host_and_port.split(':').next().unwrap_or("")
    };
    if host.is_empty() {
        return None;
    }
    let path_end = rest.find(['?', '#']).unwrap_or(rest.len());
    let path = &rest[authority_end..path_end];
    let is_image = path.rsplit_once('.').is_some_and(|(_, ext)| {
        IMAGE_EXTENSIONS
            .iter()
            .any(|image| ext.eq_ignore_ascii_case(image))
    });
    Some(Link {
        url: text,
        kind: if is_image {
            LinkKind::Image
        } else {
            LinkKind::Web
        },
    })
}

/// A coordinate: the shortest form that reads back, without a forced `.0`.
fn coordinate(f: f64) -> String {
    if f.is_finite() && f.abs() < 1e16 && (f == 0. || f.abs() >= 1e-6) {
        f.to_string()
    } else {
        format_float(f)
    }
}

/// A point's coordinates and its reference system:
/// `lon -9.1393, lat 38.7223 · wgs-84 (4326)`,
/// `x 1, y 2, z 3 · cartesian-3d (9157)`, or `x 1, y 2 · SRID 1234` for a
/// system Cypher does not name.
pub fn point_text(p: &Point) -> String {
    let mut text = if p.is_geographic() {
        format!("lon {}, lat {}", coordinate(p.x), coordinate(p.y))
    } else {
        format!("x {}, y {}", coordinate(p.x), coordinate(p.y))
    };
    if let Some(z) = p.z {
        let name = if p.is_geographic() { "height" } else { "z" };
        text.push_str(&format!(", {name} {}", coordinate(z)));
    }
    match p.crs() {
        Some(crs) => text.push_str(&format!(" · {crs} ({})", p.srid)),
        None => text.push_str(&format!(" · SRID {}", p.srid)),
    }
    text
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", group_thousands(n), if n == 1 { one } else { many })
}

/// `List · 12 items` or `Map · 3 keys`; `None` for a value that is not a
/// collection.
pub fn collection_summary(v: &Value) -> Option<String> {
    match v {
        Value::List(items) => Some(format!("List · {}", count(items.len(), "item", "items"))),
        Value::Map(map) => Some(format!("Map · {}", count(map.len(), "key", "keys"))),
        _ => None,
    }
}

/// Where a value sits in a column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Start,
    End,
}

/// Numbers and durations line up at the end, so their digits align; the rest
/// at the start.
pub fn align(v: &Value) -> Align {
    match v {
        Value::Integer(_) | Value::Float(_) | Value::Duration(_) => Align::End,
        _ => Align::Start,
    }
}

/// How many bytes [`bytes_summary`] shows.
pub const BYTES_SHOWN: usize = 8;

/// `Bytes · 4 · 0001abff`: the length and the first [`BYTES_SHOWN`] bytes in
/// hexadecimal, with `…` when there are more.
pub fn bytes_summary(b: &[u8]) -> String {
    if b.is_empty() {
        return "Bytes · 0".into();
    }
    let hex: String = b
        .iter()
        .take(BYTES_SHOWN)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let more = if b.len() > BYTES_SHOWN { "…" } else { "" };
    format!("Bytes · {} · {hex}{more}", group_thousands(b.len()))
}

/// The properties tried, in order, for a node's or relationship's caption.
pub const CAPTION_KEYS: [&str; 4] = ["name", "title", "caption", "label"];

/// The longest caption [`node_caption`] gives, in characters.
const MAX_CAPTION: usize = 60;

fn caption_of(properties: &super::value::Map) -> Option<String> {
    let text = CAPTION_KEYS
        .iter()
        .find_map(|key| match properties.get(*key) {
            Some(Value::String(s)) if !s.is_empty() => Some(s.as_str()),
            _ => None,
        })?;
    let folded = fold_text(text, 1, MAX_CAPTION);
    Some(if folded.is_folded() {
        format!("{}…", folded.shown)
    } else {
        folded.shown.to_owned()
    })
}

/// A node in one line: its labels, then its caption or its id:
/// `(:Person) Ada Lovelace`, `(:City:Capital) Lisbon`, `() #12`.
pub fn node_caption(n: &Node) -> String {
    let labels: String = n.labels.iter().map(|l| format!(":{l}")).collect();
    let caption = caption_of(&n.properties).unwrap_or_else(|| format!("#{}", n.id));
    format!("({labels}) {caption}")
}

/// A relationship in one line: `[:KNOWS]`, with its caption when it has one.
pub fn relationship_caption(r: &Relationship) -> String {
    match caption_of(&r.properties) {
        Some(caption) => format!("[:{}] {caption}", r.rel_type),
        None => format!("[:{}]", r.rel_type),
    }
}

/// A path in one line: `Path · 3 nodes · 2 relationships`.
pub fn path_caption(p: &Path) -> String {
    format!(
        "Path · {} · {}",
        count(p.nodes.len(), "node", "nodes"),
        count(p.relationships.len(), "relationship", "relationships")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::result::value::{Map, Uuid};

    fn date(year: i64, month: u8, day: u8) -> Date {
        Date { year, month, day }
    }

    fn time(hour: u8, minute: u8, second: u8, nanosecond: u32) -> LocalTime {
        LocalTime {
            hour,
            minute,
            second,
            nanosecond,
        }
    }

    #[test]
    fn dates_read_as_day_month_year() {
        assert_eq!(readable_date(&date(2026, 12, 11)), "11 Dec 2026");
        assert_eq!(readable_date(&date(33, 1, 1)), "1 Jan 0033");
        assert_eq!(readable_date(&date(12345, 1, 1)), "1 Jan +12345");
        assert_eq!(readable_date(&date(-44, 3, 15)), "15 Mar -0044");
        assert_eq!(readable_date(&date(2026, 13, 1)), "1 month 13 2026");
    }

    #[test]
    fn times_show_seconds_only_when_set() {
        assert_eq!(readable_local_time(&time(14, 3, 0, 0)), "14:03");
        assert_eq!(readable_local_time(&time(14, 3, 5, 0)), "14:03:05");
        assert_eq!(
            readable_local_time(&time(14, 3, 5, 250_000_000)),
            "14:03:05.25"
        );
        assert_eq!(readable_local_time(&time(0, 0, 0, 1)), "00:00:00.000000001");
        let zoned = Time {
            time: time(14, 3, 5, 0),
            offset_seconds: 3600,
        };
        assert_eq!(readable_time(&zoned), "14:03:05 +01:00");
        let utc = Time {
            time: time(9, 0, 0, 0),
            offset_seconds: 0,
        };
        assert_eq!(readable_time(&utc), "09:00 UTC");
        let odd = Time {
            time: time(9, 0, 0, 0),
            offset_seconds: -(5 * 3600 + 30 * 60 + 15),
        };
        assert_eq!(readable_time(&odd), "09:00 -05:30:15");
    }

    #[test]
    fn datetimes_stay_on_their_own_clock() {
        let local = LocalDateTime {
            date: date(2026, 12, 11),
            time: time(14, 3, 0, 0),
        };
        assert_eq!(readable_local_datetime(&local), "11 Dec 2026, 14:03");
        let zoned = DateTime {
            date: date(2026, 12, 11),
            time: time(14, 3, 0, 0),
            offset_seconds: 3600,
            zone: Some("Europe/Lisbon".into()),
        };
        assert_eq!(
            readable_datetime(&zoned),
            "11 Dec 2026, 14:03 +01:00 Europe/Lisbon"
        );
        // The hover shows the exact value.
        assert_eq!(
            zoned.to_string(),
            "2026-12-11T14:03:00+01:00[Europe/Lisbon]"
        );
        let offset_only = DateTime {
            zone: Some("+01:00".into()),
            ..zoned.clone()
        };
        assert_eq!(readable_datetime(&offset_only), "11 Dec 2026, 14:03 +01:00");
        let winter = DateTime {
            offset_seconds: 0,
            ..zoned.clone()
        };
        assert_eq!(
            readable_datetime(&winter),
            "11 Dec 2026, 14:03 +00:00 Europe/Lisbon"
        );
        let utc = DateTime {
            offset_seconds: 0,
            zone: None,
            time: time(23, 59, 59, 0),
            ..zoned
        };
        assert_eq!(readable_datetime(&utc), "11 Dec 2026, 23:59:59 UTC");
    }

    #[test]
    fn durations_read_in_words() {
        let ns = 1_000_000_000i128;
        let d = Duration::from_nanos(14, 3, (4 * 3600 + 5 * 60 + 6) * ns + 500_000_000);
        assert_eq!(
            duration_in_words(&d),
            "1 year 2 months 3 days 4 hours 5 minutes 6.5 seconds"
        );
        assert_eq!(
            duration_in_words(&Duration::from_nanos(0, 0, 0)),
            "0 seconds"
        );
        assert_eq!(
            duration_in_words(&Duration::from_nanos(1, 1, ns)),
            "1 month 1 day 1 second"
        );
        assert_eq!(
            duration_in_words(&Duration::from_nanos(24, 0, 0)),
            "2 years"
        );
        assert_eq!(
            duration_in_words(&Duration::from_nanos(0, 0, ns + 1)),
            "1.000000001 seconds"
        );
        assert_eq!(
            duration_in_words(&Duration::from_nanos(0, 0, -1_500_000_000)),
            "-1.5 seconds"
        );
        assert_eq!(
            duration_in_words(&Duration::from_nanos(0, 0, -500_000_000)),
            "-0.5 seconds"
        );
        assert_eq!(
            duration_in_words(&Duration::from_nanos(0, -1, -2 * 3600 * ns)),
            "-1 day 2 hours"
        );
        assert_eq!(
            duration_in_words(&Duration::from_nanos(1, -3, 0)),
            "1 month -3 days"
        );
        assert_eq!(
            duration_in_words(&Duration::from_nanos(-13, 0, 0)),
            "-1 year 1 month"
        );
    }

    #[test]
    fn floats_read_back_and_stay_short() {
        assert_eq!(format_float(1.0), "1.0");
        assert_eq!(format_float(-0.0), "-0.0");
        assert_eq!(format_float(0.1), "0.1");
        assert_eq!(format_float(1.234567890123456), "1.234567890123456");
        assert_eq!(format_float(1e300), "1e300");
        assert_eq!(format_float(-1.5e300), "-1.5e300");
        assert_eq!(format_float(2.5e-7), "2.5e-7");
        assert_eq!(format_float(123456789012345.0), "123456789012345.0");
        assert_eq!(format_float(f64::NAN), "NaN");
        assert_eq!(format_float(f64::INFINITY), "Infinity");
        assert_eq!(format_float(f64::NEG_INFINITY), "-Infinity");
        for x in [1e300, 2.5e-7, 0.1 + 0.2, f64::MAX, f64::MIN_POSITIVE] {
            assert_eq!(format_float(x).parse::<f64>().unwrap(), x);
        }
        assert!(format_float(f64::MAX).len() < 30);
        assert_eq!(format_integer(-9_007_199_254_740_993), "-9007199254740993");
        assert_eq!(format_integer(i64::MAX), "9223372036854775807");
    }

    #[test]
    fn short_text_is_not_folded() {
        let folded = fold_text("Ada Lovelace", 1, 120);
        assert_eq!(folded.shown, "Ada Lovelace");
        assert!(!folded.is_folded());
        assert_eq!(fold_text("", 1, 120).shown, "");
    }

    #[test]
    fn long_text_is_cut_to_the_limits() {
        let long = "x".repeat(10_000);
        let started = std::time::Instant::now();
        let folded = fold_text(&long, 1, 120);
        assert!(started.elapsed() < std::time::Duration::from_millis(50));
        assert_eq!(folded.shown.len(), 120);
        assert_eq!(folded.hidden_chars, 9_880);
        assert_eq!(folded.hidden_lines, 0);
        assert!(folded.exact);
        assert_eq!(folded.hidden_note(), "+9,880");

        let lines = "one\ntwo\nthree\nfour\nfive\nsix";
        let folded = fold_text(lines, 4, 1000);
        assert_eq!(folded.shown, "one\ntwo\nthree\nfour");
        assert_eq!(folded.hidden_lines, 2);
        assert_eq!(folded.hidden_chars, "\nfive\nsix".len());
        let folded = fold_text("one\r\ntwo", 1, 1000);
        assert_eq!(folded.shown, "one");
        assert_eq!(folded.hidden_lines, 1);
        assert_eq!(fold_text(lines, 0, 1000).shown, "");
    }

    #[test]
    fn folding_cuts_on_character_boundaries() {
        let text = "é🦀".repeat(100);
        let folded = fold_text(&text, 1, 3);
        assert_eq!(folded.shown, "é🦀é");
        assert_eq!(folded.hidden_chars, 197);
        let folded = fold_text("日本語のテキスト", 1, 2);
        assert_eq!(folded.shown, "日本");
        assert_eq!(folded.hidden_chars, 6);
    }

    #[test]
    fn a_huge_string_is_counted_only_so_far() {
        let huge = "ü".repeat(1_000_000);
        let started = std::time::Instant::now();
        let folded = fold_text(&huge, 1, 120);
        assert!(started.elapsed() < std::time::Duration::from_millis(50));
        assert_eq!(folded.shown.chars().count(), 120);
        assert!(!folded.exact);
        assert!(folded.hidden_chars <= HIDDEN_COUNT_LIMIT);
        assert!(folded.hidden_note().ends_with('+'));
    }

    #[test]
    fn web_and_image_addresses_are_links() {
        let link = as_link("https://relatedb.ai").expect("a link");
        assert_eq!(link.kind, LinkKind::Web);
        assert_eq!(link.url, "https://relatedb.ai");
        assert_eq!(
            as_link("HTTP://example.org/a/b?q=1#x").map(|l| l.kind),
            Some(LinkKind::Web)
        );
        for image in [
            "https://example.org/cat.PNG",
            "https://example.org/a/photo.jpeg?size=large",
            "http://example.org/logo.svg#top",
            "https://[::1]:8080/x.webp",
        ] {
            assert_eq!(
                as_link(image).map(|l| l.kind),
                Some(LinkKind::Image),
                "{image}"
            );
        }
        assert_eq!(
            as_link("https://example.org/png").map(|l| l.kind),
            Some(LinkKind::Web)
        );
        assert_eq!(
            as_link("https://user@example.org/").map(|l| l.kind),
            Some(LinkKind::Web)
        );
    }

    #[test]
    fn other_text_is_never_a_link() {
        for text in [
            "javascript:alert(1)",
            "file:///etc/hosts",
            "ftp://example.org/",
            "https://",
            "http:///path",
            "https://user@/x",
            "https://example.org/a b",
            "https://example.org/\n",
            " https://example.org/",
            "see https://example.org/",
            "relatedb.ai",
            "",
        ] {
            assert_eq!(as_link(text), None, "{text:?}");
        }
        let long = format!("https://example.org/{}", "a".repeat(MAX_LINK_LEN));
        assert_eq!(as_link(&long), None);
    }

    #[test]
    fn points_name_coordinates_and_their_system() {
        let lisbon = Point {
            srid: Point::SRID_WGS84,
            x: -9.1393,
            y: 38.7223,
            z: None,
        };
        assert_eq!(
            point_text(&lisbon),
            "lon -9.1393, lat 38.7223 · wgs-84 (4326)"
        );
        let tall = Point {
            srid: Point::SRID_WGS84_3D,
            z: Some(100.),
            ..lisbon
        };
        assert_eq!(
            point_text(&tall),
            "lon -9.1393, lat 38.7223, height 100 · wgs-84-3d (4979)"
        );
        let flat = Point {
            srid: Point::SRID_CARTESIAN,
            x: 1.,
            y: 2.5,
            z: None,
        };
        assert_eq!(point_text(&flat), "x 1, y 2.5 · cartesian (7203)");
        let deep = Point {
            srid: Point::SRID_CARTESIAN_3D,
            z: Some(-3.),
            ..flat
        };
        assert_eq!(point_text(&deep), "x 1, y 2.5, z -3 · cartesian-3d (9157)");
        let other = Point { srid: 1234, ..flat };
        assert_eq!(point_text(&other), "x 1, y 2.5 · SRID 1234");
    }

    #[test]
    fn collections_count_their_items() {
        let list = Value::List(vec![Value::Integer(1); 12]);
        assert_eq!(
            collection_summary(&list).as_deref(),
            Some("List · 12 items")
        );
        let one = Value::List(vec![Value::Null]);
        assert_eq!(collection_summary(&one).as_deref(), Some("List · 1 item"));
        let map = Value::Map(Map::from([("a".to_owned(), Value::Null)]));
        assert_eq!(collection_summary(&map).as_deref(), Some("Map · 1 key"));
        let big = Value::List(vec![Value::Null; 1234]);
        assert_eq!(
            collection_summary(&big).as_deref(),
            Some("List · 1,234 items")
        );
        assert_eq!(collection_summary(&Value::Integer(1)), None);
    }

    #[test]
    fn numbers_and_durations_align_at_the_end() {
        assert_eq!(align(&Value::Integer(1)), Align::End);
        assert_eq!(align(&Value::Float(1.)), Align::End);
        assert_eq!(
            align(&Value::Duration(Duration::from_nanos(0, 1, 0))),
            Align::End
        );
        for start in [
            Value::Null,
            Value::Boolean(true),
            Value::String("1".into()),
            Value::Uuid(Uuid(1)),
        ] {
            assert_eq!(align(&start), Align::Start);
        }
    }

    #[test]
    fn bytes_show_their_length_and_first_bytes() {
        assert_eq!(bytes_summary(&[0, 1, 0xab, 0xff]), "Bytes · 4 · 0001abff");
        assert_eq!(bytes_summary(&[]), "Bytes · 0");
        assert_eq!(
            bytes_summary(&[0xff; 2000]),
            "Bytes · 2,000 · ffffffffffffffff…"
        );
    }

    #[test]
    fn graph_values_read_in_one_line() {
        let mut properties = Map::new();
        properties.insert("name".into(), Value::String("Ada Lovelace".into()));
        let ada = Node {
            id: 1,
            labels: vec!["Person".into(), "Author".into()],
            properties,
        };
        assert_eq!(node_caption(&ada), "(:Person:Author) Ada Lovelace");
        let bare = Node {
            id: 12,
            labels: vec![],
            properties: Map::new(),
        };
        assert_eq!(node_caption(&bare), "() #12");
        let mut long = Map::new();
        long.insert("title".into(), Value::String("t".repeat(500)));
        let titled = Node {
            id: 2,
            labels: vec!["Doc".into()],
            properties: long,
        };
        assert!(node_caption(&titled).chars().count() < 80);
        let knows = Relationship {
            id: 10,
            start: 1,
            end: 12,
            rel_type: "KNOWS".into(),
            properties: Map::new(),
        };
        assert_eq!(relationship_caption(&knows), "[:KNOWS]");
        let path = Path {
            nodes: vec![ada, bare],
            relationships: vec![knows],
        };
        assert_eq!(path_caption(&path), "Path · 2 nodes · 1 relationship");
    }

    #[test]
    fn thousands_are_grouped_for_counts() {
        assert_eq!(group_thousands(0), "0");
        assert_eq!(group_thousands(999), "999");
        assert_eq!(group_thousands(1000), "1,000");
        assert_eq!(group_thousands(1234567), "1,234,567");
    }
}
