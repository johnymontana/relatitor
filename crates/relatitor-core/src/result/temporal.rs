//! Dates, times and durations, as Cypher has them.
//!
//! Each type keeps the fields a cell or a lens needs (a year, an offset, a
//! zone name) rather than an instant, so a value reads back exactly as the
//! engine stored it. `Display` gives the ISO 8601 text Cypher's `toString`
//! prints.

use std::fmt;

use serde::{Deserialize, Serialize};

const NANOS_PER_SECOND: i64 = 1_000_000_000;

/// A calendar date. The year is wide: Cypher allows ±999,999,999.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Date {
    pub year: i64,
    pub month: u8,
    pub day: u8,
}

/// A time of day without an offset (`LOCAL TIME`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct LocalTime {
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    pub nanosecond: u32,
}

/// A time of day with a UTC offset (`ZONED TIME`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Time {
    pub time: LocalTime,
    pub offset_seconds: i32,
}

/// A date and a time of day without an offset (`LOCAL DATETIME`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct LocalDateTime {
    pub date: Date,
    pub time: LocalTime,
}

/// A date and a time of day on the local wall clock, with its UTC offset and,
/// when it was given one, the time zone's name (`ZONED DATETIME`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DateTime {
    pub date: Date,
    pub time: LocalTime,
    pub offset_seconds: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone: Option<String>,
}

/// A Cypher duration: months, days and seconds are kept apart because their
/// lengths vary. `nanoseconds` is always in `0..1_000_000_000`, so a negative
/// part of a second borrows from `seconds`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Duration {
    pub months: i64,
    pub days: i64,
    pub seconds: i64,
    pub nanoseconds: u32,
}

impl Duration {
    /// A duration from a total count of nanoseconds, split into seconds and a
    /// non-negative part of a second. Saturates at the `i64` range of seconds.
    pub fn from_nanos(months: i64, days: i64, nanos: i128) -> Self {
        let per_second = i128::from(NANOS_PER_SECOND);
        let seconds = nanos.div_euclid(per_second);
        let nanoseconds = nanos.rem_euclid(per_second);
        Self {
            months,
            days,
            seconds: i64::try_from(seconds).unwrap_or(if seconds < 0 {
                i64::MIN
            } else {
                i64::MAX
            }),
            nanoseconds: u32::try_from(nanoseconds).expect("a part of a second fits in u32"),
        }
    }

    /// The seconds and nanoseconds as one count of nanoseconds.
    pub fn total_nanos(&self) -> i128 {
        i128::from(self.seconds) * i128::from(NANOS_PER_SECOND) + i128::from(self.nanoseconds)
    }
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if (0..=9999).contains(&self.year) {
            write!(f, "{:04}", self.year)?;
        } else {
            // ISO 8601 expanded years carry a sign.
            write!(f, "{:+05}", self.year)?;
        }
        write!(f, "-{:02}-{:02}", self.month, self.day)
    }
}

impl fmt::Display for LocalTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:02}:{:02}:{:02}", self.hour, self.minute, self.second)?;
        write_fraction(f, self.nanosecond)
    }
}

impl fmt::Display for Time {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.time)?;
        write_offset(f, self.offset_seconds)
    }
}

impl fmt::Display for LocalDateTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}T{}", self.date, self.time)
    }
}

impl fmt::Display for DateTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}T{}", self.date, self.time)?;
        write_offset(f, self.offset_seconds)?;
        match &self.zone {
            Some(zone) if !is_offset_spelling(zone) => write!(f, "[{zone}]"),
            _ => Ok(()),
        }
    }
}

impl fmt::Display for Duration {
    /// ISO 8601, as Cypher prints it: `P1Y2M3DT4H5M6.5S`, `PT0S` when zero.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("P")?;
        let years = self.months / 12;
        let months = self.months % 12;
        if years != 0 {
            write!(f, "{years}Y")?;
        }
        if months != 0 {
            write!(f, "{months}M")?;
        }
        if self.days != 0 {
            write!(f, "{}D", self.days)?;
        }
        let nanos = self.total_nanos();
        let per_second = i128::from(NANOS_PER_SECOND);
        let whole = nanos / per_second;
        let hours = whole / 3600;
        let minutes = (whole % 3600) / 60;
        let seconds = whole % 60;
        let fraction = nanos % per_second;
        let has_time = hours != 0 || minutes != 0 || seconds != 0 || fraction != 0;
        if !has_time {
            if years == 0 && months == 0 && self.days == 0 {
                f.write_str("T0S")?;
            }
            return Ok(());
        }
        f.write_str("T")?;
        if hours != 0 {
            write!(f, "{hours}H")?;
        }
        if minutes != 0 {
            write!(f, "{minutes}M")?;
        }
        if seconds != 0 || fraction != 0 {
            if seconds == 0 && fraction < 0 {
                f.write_str("-0")?;
            } else {
                write!(f, "{seconds}")?;
            }
            let fraction = u32::try_from(fraction.unsigned_abs()).expect("under one second");
            write_fraction(f, fraction)?;
            f.write_str("S")?;
        }
        Ok(())
    }
}

/// `.` and the nanoseconds without trailing zeros, or nothing when zero.
fn write_fraction(f: &mut fmt::Formatter<'_>, nanos: u32) -> fmt::Result {
    if nanos == 0 {
        return Ok(());
    }
    let digits = format!("{nanos:09}");
    write!(f, ".{}", digits.trim_end_matches('0'))
}

/// `Z` for UTC, otherwise `+HH:MM`, with `:SS` when the offset has seconds.
fn write_offset(f: &mut fmt::Formatter<'_>, offset_seconds: i32) -> fmt::Result {
    if offset_seconds == 0 {
        return f.write_str("Z");
    }
    let sign = if offset_seconds < 0 { '-' } else { '+' };
    let total = offset_seconds.unsigned_abs();
    let (hours, minutes, seconds) = (total / 3600, (total % 3600) / 60, total % 60);
    write!(f, "{sign}{hours:02}:{minutes:02}")?;
    if seconds != 0 {
        write!(f, ":{seconds:02}")?;
    }
    Ok(())
}

/// Whether a zone name is only an offset (`Z`, `+01:00`), which the offset
/// already prints.
pub(super) fn is_offset_spelling(zone: &str) -> bool {
    zone.eq_ignore_ascii_case("z") || zone.starts_with('+') || zone.starts_with('-')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn time(hour: u8, minute: u8, second: u8, nanosecond: u32) -> LocalTime {
        LocalTime {
            hour,
            minute,
            second,
            nanosecond,
        }
    }

    #[test]
    fn dates_print_as_iso() {
        let date = Date {
            year: 2024,
            month: 3,
            day: 9,
        };
        assert_eq!(date.to_string(), "2024-03-09");
        let far = Date {
            year: 12345,
            month: 1,
            day: 1,
        };
        assert_eq!(far.to_string(), "+12345-01-01");
        let before = Date {
            year: -44,
            month: 3,
            day: 15,
        };
        assert_eq!(before.to_string(), "-0044-03-15");
    }

    #[test]
    fn times_print_seconds_and_trimmed_fractions() {
        assert_eq!(time(9, 5, 0, 0).to_string(), "09:05:00");
        assert_eq!(time(9, 5, 7, 120_000_000).to_string(), "09:05:07.12");
        let zoned = Time {
            time: time(23, 0, 0, 0),
            offset_seconds: -(5 * 3600 + 30 * 60),
        };
        assert_eq!(zoned.to_string(), "23:00:00-05:30");
        let utc = Time {
            time: time(1, 2, 3, 0),
            offset_seconds: 0,
        };
        assert_eq!(utc.to_string(), "01:02:03Z");
    }

    #[test]
    fn datetimes_print_offset_and_zone() {
        let value = DateTime {
            date: Date {
                year: 2024,
                month: 1,
                day: 1,
            },
            time: time(9, 0, 0, 0),
            offset_seconds: 9 * 3600,
            zone: Some("Asia/Tokyo".into()),
        };
        assert_eq!(value.to_string(), "2024-01-01T09:00:00+09:00[Asia/Tokyo]");
        let offset_only = DateTime {
            zone: Some("+09:00".into()),
            ..value.clone()
        };
        assert_eq!(offset_only.to_string(), "2024-01-01T09:00:00+09:00");
    }

    #[test]
    fn durations_split_and_print_as_iso() {
        let d = Duration::from_nanos(14, 3, (4 * 3600 + 5 * 60 + 6) * 1_000_000_000 + 500_000_000);
        assert_eq!(d.to_string(), "P1Y2M3DT4H5M6.5S");
        assert_eq!(Duration::from_nanos(0, 0, 0).to_string(), "PT0S");
        assert_eq!(Duration::from_nanos(0, 7, 0).to_string(), "P7D");

        let negative = Duration::from_nanos(0, 0, -1_500_000_000);
        assert_eq!((negative.seconds, negative.nanoseconds), (-2, 500_000_000));
        assert_eq!(negative.total_nanos(), -1_500_000_000);
        assert_eq!(negative.to_string(), "PT-1.5S");
        assert_eq!(
            Duration::from_nanos(0, 0, -500_000_000).to_string(),
            "PT-0.5S"
        );
    }
}
