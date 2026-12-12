//! A zoned date-time on another zone's clock (issue #278).
//!
//! Table cells and the inspector show a `ZONED DATETIME` on the device's
//! clock. The core does the conversion but never reads the device's zone: the
//! app reads it once at start and passes it in, so every test here names its
//! zone.
//!
//! The stored offset is what the conversion trusts. A value's zone name is not
//! looked up again, so a name and an offset that disagree (rules that changed
//! since the value was written) still convert from the instant the engine
//! stored.

use chrono::{
    Datelike, NaiveDate, NaiveDateTime, NaiveTime, Offset, TimeDelta, TimeZone, Timelike,
};

use super::display::{readable_datetime, readable_on_clock};
use super::temporal::{Date, DateTime, LocalTime};

/// A time zone with its rules, from the IANA database that `chrono-tz` builds
/// in. The engine depends on the same crate.
pub use chrono_tz::Tz;

/// The zone with this IANA name (`Europe/Lisbon`), or `None` when the name is
/// not one. Names are matched as written.
pub fn parse_zone(name: &str) -> Option<Tz> {
    name.parse().ok()
}

/// The same instant as `dt`, on `zone`'s clock: its date, its time (with the
/// nanoseconds kept), its offset at that instant, and its name. `None` when
/// the value is outside the range chrono handles (years beyond about
/// ±262,000) or is not a valid date and time.
pub fn to_zone(dt: &DateTime, zone: Tz) -> Option<DateTime> {
    let year = i32::try_from(dt.date.year).ok()?;
    let date = NaiveDate::from_ymd_opt(year, u32::from(dt.date.month), u32::from(dt.date.day))?;
    let time = NaiveTime::from_hms_nano_opt(
        u32::from(dt.time.hour),
        u32::from(dt.time.minute),
        u32::from(dt.time.second),
        dt.time.nanosecond,
    )?;
    let local = NaiveDateTime::new(date, time);
    let utc = local.checked_sub_signed(TimeDelta::seconds(i64::from(dt.offset_seconds)))?;
    let offset_seconds = zone.offset_from_utc_datetime(&utc).fix().local_minus_utc();
    let there = utc.checked_add_signed(TimeDelta::seconds(i64::from(offset_seconds)))?;
    Some(DateTime {
        date: Date {
            year: i64::from(there.year()),
            month: u8::try_from(there.month()).ok()?,
            day: u8::try_from(there.day()).ok()?,
        },
        time: LocalTime {
            hour: u8::try_from(there.hour()).ok()?,
            minute: u8::try_from(there.minute()).ok()?,
            second: u8::try_from(there.second()).ok()?,
            nanosecond: there.nanosecond(),
        },
        offset_seconds,
        zone: Some(zone.name().to_owned()),
    })
}

/// A zoned date-time as a cell shows it. With a zone, the value is put on that
/// zone's clock and read with its offset but without the zone's name, which
/// every cell would share: `1 Jan 2027, 13:30 +09:00`. A zero offset reads as
/// `+00:00`. With no zone, or a value that cannot be converted, it reads as
/// stored, as [`readable_datetime`] gives it.
pub fn readable_datetime_in(dt: &DateTime, zone: Option<Tz>) -> String {
    match zone.and_then(|zone| to_zone(dt, zone)) {
        Some(there) => readable_on_clock(&there, true),
        None => readable_datetime(dt),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(
        (year, month, day): (i64, u8, u8),
        (hour, minute, second, nanosecond): (u8, u8, u8, u32),
        offset_seconds: i32,
        zone: Option<&str>,
    ) -> DateTime {
        DateTime {
            date: Date { year, month, day },
            time: LocalTime {
                hour,
                minute,
                second,
                nanosecond,
            },
            offset_seconds,
            zone: zone.map(str::to_owned),
        }
    }

    fn lisbon() -> Tz {
        parse_zone("Europe/Lisbon").expect("a zone")
    }

    #[test]
    fn zone_names_parse_as_written() {
        assert_eq!(parse_zone("Asia/Tokyo"), Some(Tz::Asia__Tokyo));
        assert_eq!(parse_zone("UTC"), Some(Tz::UTC));
        assert_eq!(parse_zone("Not/AZone"), None);
        assert_eq!(parse_zone(""), None);
    }

    #[test]
    fn the_offset_follows_daylight_saving_in_lisbon() {
        // Summer time starts at 01:00 UTC on 29 March 2026.
        let before = at((2026, 3, 29), (0, 30, 0, 0), 0, None);
        let after = at((2026, 3, 29), (1, 30, 0, 0), 0, None);
        let before = to_zone(&before, lisbon()).expect("converts");
        let after = to_zone(&after, lisbon()).expect("converts");
        assert_eq!(
            before,
            at((2026, 3, 29), (0, 30, 0, 0), 0, Some("Europe/Lisbon"))
        );
        assert_eq!(
            after,
            at((2026, 3, 29), (2, 30, 0, 0), 3600, Some("Europe/Lisbon"))
        );
        assert_eq!(
            readable_datetime_in(&at((2026, 3, 29), (0, 30, 0, 0), 0, None), Some(lisbon())),
            "29 Mar 2026, 00:30 +00:00"
        );
        assert_eq!(
            readable_datetime_in(&at((2026, 3, 29), (1, 30, 0, 0), 0, None), Some(lisbon())),
            "29 Mar 2026, 02:30 +01:00"
        );
    }

    #[test]
    fn the_offset_follows_daylight_saving_in_new_york() {
        // Daylight time starts at 07:00 UTC on 8 March 2026.
        let zone = Some(Tz::America__New_York);
        let before = at((2026, 3, 8), (6, 30, 0, 0), 0, Some("UTC"));
        let after = at((2026, 3, 8), (7, 30, 0, 0), 0, Some("UTC"));
        assert_eq!(
            readable_datetime_in(&before, zone),
            "8 Mar 2026, 01:30 -05:00"
        );
        assert_eq!(
            readable_datetime_in(&after, zone),
            "8 Mar 2026, 03:30 -04:00"
        );
        // And it ends at 06:00 UTC on 1 November 2026.
        let autumn = at((2026, 11, 1), (6, 30, 0, 0), 0, None);
        assert_eq!(
            readable_datetime_in(&autumn, zone),
            "1 Nov 2026, 01:30 -05:00"
        );
    }

    #[test]
    fn a_conversion_can_change_the_date_and_the_year() {
        let new_york_eve = at(
            (2026, 12, 31),
            (23, 30, 0, 0),
            -5 * 3600,
            Some("America/New_York"),
        );
        let tokyo = to_zone(&new_york_eve, Tz::Asia__Tokyo).expect("converts");
        assert_eq!(
            tokyo,
            at((2027, 1, 1), (13, 30, 0, 0), 9 * 3600, Some("Asia/Tokyo"))
        );
        assert_eq!(
            readable_datetime_in(&new_york_eve, Some(Tz::Asia__Tokyo)),
            "1 Jan 2027, 13:30 +09:00"
        );
        // Backwards over a leap day.
        let early = at((2028, 3, 1), (2, 0, 0, 0), 3600, None);
        assert_eq!(
            readable_datetime_in(&early, Some(Tz::America__Los_Angeles)),
            "29 Feb 2028, 17:00 -08:00"
        );
    }

    #[test]
    fn the_stored_offset_wins_over_the_stored_zone_name() {
        // Lisbon is on +00:00 in December, but the stored offset says +05:00:
        // the instant is 09:00 UTC, so 09:00 in Lisbon, not 14:00.
        let odd = at(
            (2026, 12, 11),
            (14, 0, 0, 0),
            5 * 3600,
            Some("Europe/Lisbon"),
        );
        assert_eq!(
            to_zone(&odd, lisbon()),
            Some(at((2026, 12, 11), (9, 0, 0, 0), 0, Some("Europe/Lisbon")))
        );
    }

    #[test]
    fn nanoseconds_are_kept() {
        let precise = at((2026, 12, 11), (14, 3, 5, 123_456_789), 3600, None);
        let utc = to_zone(&precise, Tz::UTC).expect("converts");
        assert_eq!(utc.time.nanosecond, 123_456_789);
        assert_eq!(utc.time.second, 5);
        assert_eq!(utc.time.hour, 13);
        assert_eq!(
            readable_datetime_in(&precise, Some(Tz::UTC)),
            "11 Dec 2026, 13:03:05.123456789 +00:00"
        );
    }

    #[test]
    fn with_no_zone_a_value_reads_as_stored() {
        for dt in [
            at((2026, 12, 11), (14, 3, 0, 0), 3600, Some("Europe/Lisbon")),
            at((2026, 12, 11), (14, 3, 0, 0), 3600, Some("+01:00")),
            at((2026, 12, 11), (23, 59, 59, 0), 0, None),
        ] {
            assert_eq!(readable_datetime_in(&dt, None), readable_datetime(&dt));
        }
    }

    #[test]
    fn a_value_out_of_range_reads_as_stored() {
        let far = at((1_000_000, 1, 1), (0, 0, 0, 0), 0, Some("Europe/Lisbon"));
        assert_eq!(to_zone(&far, lisbon()), None);
        assert_eq!(
            readable_datetime_in(&far, Some(lisbon())),
            readable_datetime(&far)
        );
        let bad_day = at((2026, 2, 30), (0, 0, 0, 0), 0, None);
        assert_eq!(to_zone(&bad_day, lisbon()), None);
    }
}
