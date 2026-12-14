//! The text of a date, a datetime, a time of day and a duration, read as the
//! Params panel's Date, Datetime, Time and Duration kinds read it (issues
//! #193, #351).
//!
//! Each reader takes the ISO 8601 text Cypher's `toString` prints, which is
//! what the result model's `Display` writes, so a value shown in a cell or
//! kept in the history reads back as the same value. Nothing here builds
//! Cypher: the value goes to the engine as a parameter.

use chrono::{NaiveDate, NaiveDateTime, NaiveTime, Offset, TimeZone};
use chrono_tz::GapInfo;

use super::ParamError;
use crate::result::{
    Date, DateTime, Duration, LocalDateTime, LocalTime, Time, Tz, Value, parse_zone, to_zone,
};

/// The widest year Cypher allows, either side of year 0.
const MAX_YEAR: i64 = 999_999_999;
/// The widest UTC offset Cypher allows, in seconds: 18 hours.
const MAX_OFFSET: i32 = 18 * 3600;
const NANOS_PER_SECOND: i128 = 1_000_000_000;

/// A date such as `2024-05-01`: a year of at least four digits, with a sign
/// when it is wider or before year 0 (`+10000-01-01`, `-0044-03-15`), then
/// the month and the day, two digits each. The day must be in the month,
/// counting 29 February only in a leap year.
pub(super) fn parse_date(text: &str) -> Option<Date> {
    let (negative, rest) = match text.as_bytes().first()? {
        b'+' => (false, &text[1..]),
        b'-' => (true, &text[1..]),
        _ => (false, text),
    };
    let (year, rest) = rest.split_once('-')?;
    let (month, day) = rest.split_once('-')?;
    if year.len() < 4 || month.len() != 2 || day.len() != 2 {
        return None;
    }
    let year = digits(year)?;
    let year = if negative { -year } else { year };
    let month = u8::try_from(digits(month)?).ok()?;
    let day = u8::try_from(digits(day)?).ok()?;
    if year.abs() > MAX_YEAR || !(1..=12).contains(&month) {
        return None;
    }
    (1..=days_in_month(year, month))
        .contains(&day)
        .then_some(Date { year, month, day })
}

/// A datetime such as `2024-05-01T09:30:00+02:00[Europe/Berlin]`: a date,
/// `T`, a time of day `HH:MM`, `HH:MM:SS` or `HH:MM:SS.fffffffff`, then
/// optionally `Z` or an offset (`+02:00`, `-05:30`, `+05:45:30`), then
/// optionally a time zone's name in brackets.
///
/// Without a zone or an offset the value stays local. With both, the
/// offset must be one the zone uses at the given date and time.
pub(super) fn parse_datetime(text: &str) -> Result<Value, ParamError> {
    resolve_datetime(text).map(|(value, _)| value)
}

/// The value and whether the clock skipped the time given (#352).
pub(super) fn resolve_datetime(text: &str) -> Result<(Value, bool), ParamError> {
    let (rest, zone) = match text.strip_suffix(']') {
        Some(inner) => {
            let (rest, zone) = inner.rsplit_once('[').ok_or(ParamError::NotADatetime)?;
            (rest, Some(zone))
        }
        None => (text, None),
    };
    let (date, rest) = rest.split_once('T').ok_or(ParamError::NotADatetime)?;
    let date = parse_date(date).ok_or(ParamError::NotADatetime)?;
    let (time, offset) = split_offset(rest);
    let time = parse_time(time).ok_or(ParamError::NotADatetime)?;
    let offset = match offset {
        None => None,
        Some(OffsetText::Utc) => Some((0, Some("Z".to_owned()))),
        Some(OffsetText::Seconds(text)) => Some((parse_offset(text)?, None)),
    };
    let Some((offset_seconds, utc_zone)) = offset else {
        return match zone {
            Some(name) => named_datetime(name, date, time),
            None => Ok((Value::LocalDateTime(LocalDateTime { date, time }), false)),
        };
    };
    let zone = match zone {
        Some(name) => {
            let tz = parse_zone(name).ok_or_else(|| ParamError::UnknownZone(name.to_owned()))?;
            if !zone_uses_offset(tz, &date, &time, offset_seconds) {
                return Err(ParamError::ZoneOffsetMismatch(name.to_owned()));
            }
            Some(name.to_owned())
        }
        // `Z` keeps the zone `Z`, as the engine's `datetime()` reads it.
        None => utc_zone,
    };
    Ok((
        Value::DateTime(DateTime {
            date,
            time,
            offset_seconds,
            zone,
        }),
        false,
    ))
}

/// Resolve a name without an explicit offset as the engine's `datetime()`
/// does. The first occurrence wins when the same clock time occurs twice.
fn named_datetime(name: &str, date: Date, time: LocalTime) -> Result<(Value, bool), ParamError> {
    let tz = parse_zone(name).ok_or_else(|| ParamError::UnknownZone(name.to_owned()))?;
    let wall = naive(&date, &time).ok_or(ParamError::ZoneWithoutOffset)?;
    if let Some(offset) = tz.offset_from_local_datetime(&wall).earliest() {
        let dt = DateTime {
            date,
            time,
            offset_seconds: offset.fix().local_minus_utc(),
            zone: Some(name.to_owned()),
        };
        return Ok((Value::DateTime(dt), false));
    }

    // Read the skipped time on the old offset, then put that instant on
    // the zone's clock. This moves it by the actual gap, even for a
    // half-hour change or a skipped date.
    let (_, before) = GapInfo::new(&wall, &tz)
        .and_then(|gap| gap.begin)
        .ok_or(ParamError::ZoneWithoutOffset)?;
    let old = DateTime {
        date,
        time,
        offset_seconds: before.fix().local_minus_utc(),
        zone: None,
    };
    let moved = to_zone(&old, tz).ok_or(ParamError::ZoneWithoutOffset)?;
    Ok((Value::DateTime(moved), true))
}

/// A time of day such as `09:30:00+02:00` (issue #351): `HH:MM`, `HH:MM:SS`
/// or `HH:MM:SS.fffffffff`, then optionally `Z` or an offset (`+02:00`,
/// `-05:30`, `+05:45:30`), at most 18 hours either way.
///
/// With `Z` or an offset it is a zoned time (`ZONED TIME`); without, a local
/// one (`LOCAL TIME`). A time zone's name in brackets is refused: a time of
/// day has no date, so a named zone has no fixed offset.
pub(super) fn parse_time_of_day(text: &str) -> Result<Value, ParamError> {
    let bad = ParamError::NotATime;
    if text.contains('[') {
        return Err(bad);
    }
    let (time, offset) = split_offset(text);
    let time = parse_time(time).ok_or(bad.clone())?;
    let offset_seconds = match offset {
        None => return Ok(Value::LocalTime(time)),
        Some(OffsetText::Utc) => 0,
        Some(OffsetText::Seconds(text)) => parse_offset(text).map_err(|_| bad)?,
    };
    Ok(Value::Time(Time {
        time,
        offset_seconds,
    }))
}

/// How a datetime's text ends after its time of day.
enum OffsetText<'a> {
    Utc,
    Seconds(&'a str),
}

/// The time of day and the offset after it, if any. A time of day holds no
/// sign and no `Z`, so the first of those starts the offset.
fn split_offset(text: &str) -> (&str, Option<OffsetText<'_>>) {
    match text.find(['Z', '+', '-']) {
        Some(at) if &text[at..] == "Z" => (&text[..at], Some(OffsetText::Utc)),
        Some(at) => (&text[..at], Some(OffsetText::Seconds(&text[at..]))),
        None => (text, None),
    }
}

/// `HH:MM`, `HH:MM:SS`, or `HH:MM:SS.` and one to nine digits.
fn parse_time(text: &str) -> Option<LocalTime> {
    let (clock, fraction) = match text.split_once('.') {
        Some((clock, fraction)) => (clock, Some(fraction)),
        None => (text, None),
    };
    let mut parts = clock.split(':');
    let hour = two_digits(parts.next()?)?;
    let minute = two_digits(parts.next()?)?;
    let second = match parts.next() {
        Some(second) => two_digits(second)?,
        None if fraction.is_none() => 0,
        None => return None,
    };
    if parts.next().is_some() || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let nanosecond = match fraction {
        Some(fraction) => nanos_of(fraction)?,
        None => 0,
    };
    Some(LocalTime {
        hour,
        minute,
        second,
        nanosecond,
    })
}

/// `+HH:MM` or `-HH:MM`, with `:SS` when the offset has seconds, at most 18
/// hours either way.
fn parse_offset(text: &str) -> Result<i32, ParamError> {
    let bad = ParamError::NotADatetime;
    let (sign, rest) = match text.as_bytes().first() {
        Some(b'+') => (1, &text[1..]),
        Some(b'-') => (-1, &text[1..]),
        _ => return Err(bad),
    };
    let mut parts = rest.split(':');
    let hours = parts.next().and_then(two_digits).ok_or(bad.clone())?;
    let minutes = parts.next().and_then(two_digits).ok_or(bad.clone())?;
    let seconds = match parts.next() {
        Some(seconds) => two_digits(seconds).ok_or(bad.clone())?,
        None => 0,
    };
    if parts.next().is_some() || minutes > 59 || seconds > 59 {
        return Err(bad);
    }
    let total = i32::from(hours) * 3600 + i32::from(minutes) * 60 + i32::from(seconds);
    if total > MAX_OFFSET {
        return Err(bad);
    }
    Ok(sign * total)
}

/// Whether `tz` uses `offset_seconds` at this wall-clock date and time: one
/// of its offsets there when the clocks go back, none in the hour skipped
/// when they go forward. A date beyond chrono's range is not checked.
fn zone_uses_offset(tz: Tz, date: &Date, time: &LocalTime, offset_seconds: i32) -> bool {
    let Some(wall) = naive(date, time) else {
        return true;
    };
    tz.offset_from_local_datetime(&wall)
        .earliest()
        .into_iter()
        .chain(tz.offset_from_local_datetime(&wall).latest())
        .any(|offset| offset.fix().local_minus_utc() == offset_seconds)
}

fn naive(date: &Date, time: &LocalTime) -> Option<NaiveDateTime> {
    let date = NaiveDate::from_ymd_opt(
        i32::try_from(date.year).ok()?,
        u32::from(date.month),
        u32::from(date.day),
    )?;
    let time = NaiveTime::from_hms_nano_opt(
        u32::from(time.hour),
        u32::from(time.minute),
        u32::from(time.second),
        time.nanosecond,
    )?;
    Some(date.and_time(time))
}

/// A duration in ISO 8601, as Cypher prints it: `P`, then years, months,
/// weeks and days, then `T` and hours, minutes and seconds, each a whole
/// number with its letter, in that order, any of them left out:
/// `P1Y2M3DT4H5M6.5S`, `P2W`, `PT0S`. Only the seconds take a fraction, of up
/// to nine digits. A part may be negative (`PT-0.5S`), and a `-` before the
/// `P` negates the whole duration. `P` alone and a `T` with nothing after it
/// are refused.
pub(super) fn parse_duration(text: &str) -> Option<Duration> {
    let (negative, rest) = match text.as_bytes().first()? {
        b'-' => (true, &text[1..]),
        b'+' => (false, &text[1..]),
        _ => (false, text),
    };
    let rest = rest.strip_prefix('P')?;
    let (date_part, time_part) = match rest.split_once('T') {
        Some((date, time)) => (date, Some(time)),
        None => (rest, None),
    };
    if time_part == Some("") || (date_part.is_empty() && time_part.is_none()) {
        return None;
    }
    let (mut months, mut days, mut nanos) = (0i128, 0i128, 0i128);
    for (amount, unit) in parts(date_part, &['Y', 'M', 'W', 'D'])? {
        let whole = amount.whole()?;
        match unit {
            'Y' => months = months.checked_add(whole.checked_mul(12)?)?,
            'M' => months = months.checked_add(whole)?,
            'W' => days = days.checked_add(whole.checked_mul(7)?)?,
            _ => days = days.checked_add(whole)?,
        }
    }
    for (amount, unit) in parts(time_part.unwrap_or(""), &['H', 'M', 'S'])? {
        let part = match unit {
            'H' => amount.whole()?.checked_mul(3600 * NANOS_PER_SECOND)?,
            'M' => amount.whole()?.checked_mul(60 * NANOS_PER_SECOND)?,
            _ => amount.nanos()?,
        };
        nanos = nanos.checked_add(part)?;
    }
    if negative {
        (months, days, nanos) = (-months, -days, -nanos);
    }
    i64::try_from(nanos.div_euclid(NANOS_PER_SECOND)).ok()?;
    Some(Duration::from_nanos(
        i64::try_from(months).ok()?,
        i64::try_from(days).ok()?,
        nanos,
    ))
}

/// One number of a duration, as typed before its letter.
struct Amount<'a> {
    negative: bool,
    whole: &'a str,
    fraction: Option<&'a str>,
}

impl Amount<'_> {
    /// The number when it has no fraction.
    fn whole(&self) -> Option<i128> {
        if self.fraction.is_some() {
            return None;
        }
        let whole = i128::from(digits(self.whole)?);
        Some(if self.negative { -whole } else { whole })
    }

    /// The number as seconds, in nanoseconds.
    fn nanos(&self) -> Option<i128> {
        let fraction = match self.fraction {
            Some(fraction) => i128::from(nanos_of(fraction)?),
            None => 0,
        };
        let magnitude = i128::from(digits(self.whole)?)
            .checked_mul(NANOS_PER_SECOND)?
            .checked_add(fraction)?;
        Some(if self.negative { -magnitude } else { magnitude })
    }
}

/// The numbers of one half of a duration and their letters, which must come
/// from `units` in that order, each at most once. `None` when anything else
/// is in the text.
fn parts<'a>(mut text: &'a str, units: &[char]) -> Option<Vec<(Amount<'a>, char)>> {
    let mut found = Vec::new();
    let mut next_unit = 0;
    while !text.is_empty() {
        let end = text.find(|c: char| c.is_ascii_alphabetic())?;
        let unit = text[end..].chars().next()?;
        let at = units[next_unit..].iter().position(|u| *u == unit)? + next_unit;
        next_unit = at + 1;
        let number = &text[..end];
        let (negative, number) = match number.strip_prefix('-') {
            Some(number) => (true, number),
            None => (false, number),
        };
        let (whole, fraction) = match number.split_once('.') {
            Some((whole, fraction)) => (whole, Some(fraction)),
            None => (number, None),
        };
        found.push((
            Amount {
                negative,
                whole,
                fraction,
            },
            unit,
        ));
        text = &text[end + unit.len_utf8()..];
    }
    Some(found)
}

/// A run of ASCII digits as a number; `None` when empty, when anything else
/// is in it, or when it does not fit.
fn digits(text: &str) -> Option<i64> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// Exactly two digits.
fn two_digits(text: &str) -> Option<u8> {
    if text.len() != 2 {
        return None;
    }
    u8::try_from(digits(text)?).ok()
}

/// One to nine digits after a decimal point, as nanoseconds.
fn nanos_of(fraction: &str) -> Option<u32> {
    if fraction.is_empty() || fraction.len() > 9 {
        return None;
    }
    let value = u32::try_from(digits(fraction)?).ok()?;
    Some(value * 10u32.pow(9 - fraction.len() as u32))
}

/// The number of days in `month` of `year`, in the proleptic Gregorian
/// calendar Cypher uses.
fn days_in_month(year: i64, month: u8) -> u8 {
    match month {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn is_leap(year: i64) -> bool {
    year.rem_euclid(4) == 0 && (year.rem_euclid(100) != 0 || year.rem_euclid(400) == 0)
}

#[cfg(test)]
mod tests;
