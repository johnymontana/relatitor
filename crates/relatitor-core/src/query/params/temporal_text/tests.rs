use super::*;
use crate::query::{ParamKind, parse_param};

fn datetime_value(text: &str) -> Result<Value, ParamError> {
    parse_param(ParamKind::Datetime, text)
}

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

const SECOND: i128 = 1_000_000_000;

#[test]
fn dates_read_with_wide_and_negative_years() {
    assert_eq!(parse_date("2024-05-01"), Some(date(2024, 5, 1)));
    assert_eq!(parse_date("0000-01-01"), Some(date(0, 1, 1)));
    assert_eq!(parse_date("+10000-01-01"), Some(date(10_000, 1, 1)));
    assert_eq!(parse_date("-0044-03-15"), Some(date(-44, 3, 15)));
    assert_eq!(
        parse_date("+999999999-12-31"),
        Some(date(999_999_999, 12, 31))
    );
    assert_eq!(parse_date("+1000000000-01-01"), None);
}

#[test]
fn dates_are_refused_when_malformed_or_not_in_the_calendar() {
    for text in [
        "",
        "tomorrow",
        "2024",
        "2024-05",
        "24-05-01",
        "2024-5-1",
        "2024-05-01x",
        "2024-13-01",
        "2024-00-10",
        "2024-04-31",
        "2024-05-00",
        "2024/05/01",
        "2024-05-01T09:00",
        "--2024-05-01",
    ] {
        assert_eq!(parse_date(text), None, "{text:?}");
    }
}

#[test]
fn february_has_a_29th_only_in_leap_years() {
    assert!(parse_date("2024-02-29").is_some());
    assert!(parse_date("2000-02-29").is_some());
    assert!(parse_date("2023-02-29").is_none());
    assert!(parse_date("1900-02-29").is_none());
    assert!(parse_date("2100-02-29").is_none());
    // The proleptic calendar: year 0 and year -4 are leap years.
    assert!(parse_date("0000-02-29").is_some());
    assert!(parse_date("-0004-02-29").is_some());
    assert!(parse_date("-0001-02-29").is_none());
}

#[test]
fn a_datetime_without_an_offset_is_local() {
    assert_eq!(
        datetime_value("2024-05-01T09:30"),
        Ok(Value::LocalDateTime(LocalDateTime {
            date: date(2024, 5, 1),
            time: time(9, 30, 0, 0),
        }))
    );
    assert_eq!(
        datetime_value("2024-05-01T09:30:15.25"),
        Ok(Value::LocalDateTime(LocalDateTime {
            date: date(2024, 5, 1),
            time: time(9, 30, 15, 250_000_000),
        }))
    );
}

#[test]
fn a_datetime_with_an_offset_or_z_is_zoned() {
    let zoned = |offset_seconds, zone: Option<&str>| {
        Ok(Value::DateTime(DateTime {
            date: date(2024, 5, 1),
            time: time(9, 30, 0, 0),
            offset_seconds,
            zone: zone.map(str::to_owned),
        }))
    };
    assert_eq!(
        datetime_value("2024-05-01T09:30:00+02:00"),
        zoned(7200, None)
    );
    assert_eq!(
        datetime_value("2024-05-01T09:30-05:30"),
        zoned(-19_800, None)
    );
    assert_eq!(
        datetime_value("2024-05-01T09:30+05:45:30"),
        zoned(20_730, None)
    );
    // `Z` keeps the zone `Z`, as the engine's `datetime()` gives it.
    assert_eq!(datetime_value("2024-05-01T09:30Z"), zoned(0, Some("Z")));
    assert_eq!(
        datetime_value("2024-05-01T09:30:00+02:00[Europe/Berlin]"),
        zoned(7200, Some("Europe/Berlin"))
    );
    assert_eq!(
        datetime_value("2024-05-01T09:30Z[UTC]"),
        zoned(0, Some("UTC"))
    );
}

#[test]
fn malformed_datetimes_are_refused() {
    for text in [
        "",
        "tomorrow",
        "2024-05-01",
        "2024-05-01T",
        "2024-05-01 09:30",
        "2024-05-01T9:30",
        "2024-05-01T24:00",
        "2024-05-01T09:60",
        "2024-05-01T09:30:60",
        "2024-05-01T09:30.5",
        "2024-05-01T09:30:00.",
        "2024-05-01T09:30:00.1234567891",
        "2024-05-01T09:30:00:00",
        "2024-02-30T09:30",
        "2024-05-01T09:30+2",
        "2024-05-01T09:30+02:60",
        "2024-05-01T09:30+19:00",
        "2024-05-01T09:30ZZ",
        "2024-05-01T09:30+02:00Europe/Berlin]",
    ] {
        assert_eq!(
            datetime_value(text),
            Err(ParamError::NotADatetime),
            "{text:?}"
        );
    }
}

#[test]
fn a_zone_needs_a_real_name_that_uses_its_offset() {
    assert_eq!(
        datetime_value("2024-05-01T09:30+02:00[Mars/Olympus]"),
        Err(ParamError::UnknownZone("Mars/Olympus".into()))
    );
    // Berlin is on +01:00 in winter and +02:00 in summer.
    assert_eq!(
        datetime_value("2024-07-01T09:30+01:00[Europe/Berlin]"),
        Err(ParamError::ZoneOffsetMismatch("Europe/Berlin".into()))
    );
    assert!(datetime_value("2024-01-01T09:30+01:00[Europe/Berlin]").is_ok());
    // When the clocks go back the hour repeats: both offsets are right.
    assert!(datetime_value("2024-10-27T02:30+02:00[Europe/Berlin]").is_ok());
    assert!(datetime_value("2024-10-27T02:30+01:00[Europe/Berlin]").is_ok());
    // When they go forward the hour is skipped: no offset is right.
    assert_eq!(
        datetime_value("2024-03-31T02:30+01:00[Europe/Berlin]"),
        Err(ParamError::ZoneOffsetMismatch("Europe/Berlin".into()))
    );
}

#[test]
fn a_named_zone_needs_a_real_name_and_a_date_in_range() {
    assert_eq!(
        datetime_value("2024-05-01T09:30[Mars/Olympus]"),
        Err(ParamError::UnknownZone("Mars/Olympus".into()))
    );
    assert_eq!(
        datetime_value("2024-05-01T09:30[]"),
        Err(ParamError::UnknownZone(String::new()))
    );
    assert_eq!(
        datetime_value("+999999-05-01T09:30[Europe/Berlin]"),
        Err(ParamError::ZoneWithoutOffset)
    );
}

#[test]
fn a_zone_without_offset_round_trips_with_its_offset() {
    for (text, expected, moved) in [
        (
            "2024-05-01T09:30[Europe/Berlin]",
            "2024-05-01T09:30:00+02:00[Europe/Berlin]",
            false,
        ),
        (
            "2024-01-15T09:30[Europe/Berlin]",
            "2024-01-15T09:30:00+01:00[Europe/Berlin]",
            false,
        ),
        (
            "2024-10-27T02:30[Europe/Berlin]",
            "2024-10-27T02:30:00+02:00[Europe/Berlin]",
            false,
        ),
        (
            "2024-03-31T02:00[Europe/Berlin]",
            "2024-03-31T03:00:00+02:00[Europe/Berlin]",
            true,
        ),
        (
            "2024-03-31T02:30[Europe/Berlin]",
            "2024-03-31T03:30:00+02:00[Europe/Berlin]",
            true,
        ),
        (
            "2024-03-31T02:59:59.999999999[Europe/Berlin]",
            "2024-03-31T03:59:59.999999999+02:00[Europe/Berlin]",
            true,
        ),
        (
            "2024-03-31T03:00[Europe/Berlin]",
            "2024-03-31T03:00:00+02:00[Europe/Berlin]",
            false,
        ),
        (
            "2024-10-06T02:15[Australia/Lord_Howe]",
            "2024-10-06T02:45:00+11:00[Australia/Lord_Howe]",
            true,
        ),
        (
            "2011-12-30T12:00[Pacific/Apia]",
            "2011-12-31T12:00:00+14:00[Pacific/Apia]",
            true,
        ),
    ] {
        let value = datetime_value(text).expect("reads");
        let Value::DateTime(dt) = &value else {
            panic!("{text} read as {value:?}");
        };
        assert_eq!(dt.to_string(), expected);
        assert_eq!(
            ParamKind::Datetime.diagnostic(text),
            moved.then(|| ParamDiagnostic::ClockGap {
                moved_to: dt.clone()
            }),
            "{text}"
        );
        assert_eq!(datetime_value(expected), Ok(value), "{expected}");
        assert_eq!(ParamKind::Datetime.diagnostic(expected), None);
    }
}

#[test]
fn only_a_valid_gap_has_a_notice_and_supplies_the_adjusted_parameter() {
    use crate::query::{ParamRow, params_from_rows};

    let text = " 2024-03-31T02:30[Europe/Berlin] ";
    let row = ParamRow {
        name: "p".into(),
        kind: ParamKind::Datetime,
        text: text.into(),
    };
    let Some(ParamDiagnostic::ClockGap { moved_to }) = row.kind.diagnostic(&row.text) else {
        panic!("expected a clock gap");
    };
    let params = params_from_rows(&[row]).unwrap();
    assert_eq!(params["p"], Value::DateTime(moved_to));
    assert_eq!(ParamKind::String.diagnostic(text), None);
    assert_eq!(ParamKind::Datetime.diagnostic("2024-03-31T02:30"), None);
    assert_eq!(
        ParamKind::Datetime.diagnostic("2024-03-31T02:30+01:00[Europe/Berlin]"),
        None
    );
}

#[test]
fn durations_read_every_part() {
    let d = parse_duration("P1Y2M3W4DT5H6M7.5S").expect("a duration");
    assert_eq!(d.months, 14);
    assert_eq!(d.days, 25);
    assert_eq!(
        d.total_nanos(),
        (5 * 3600 + 6 * 60 + 7) * SECOND + SECOND / 2
    );
    assert_eq!(
        parse_duration("P1DT2H30M"),
        Some(Duration::from_nanos(0, 1, (2 * 3600 + 30 * 60) * SECOND))
    );
    assert_eq!(parse_duration("PT0S"), Some(Duration::from_nanos(0, 0, 0)));
    assert_eq!(parse_duration("P2W"), Some(Duration::from_nanos(0, 14, 0)));
    assert_eq!(
        parse_duration("PT0.000000001S"),
        Some(Duration::from_nanos(0, 0, 1))
    );
}

#[test]
fn durations_take_negative_parts_and_a_leading_minus() {
    assert_eq!(
        parse_duration("PT-0.5S"),
        Some(Duration::from_nanos(0, 0, -SECOND / 2))
    );
    assert_eq!(
        parse_duration("PT-1H-1M-1.5S"),
        Some(Duration::from_nanos(0, 0, -(3661 * SECOND + SECOND / 2)))
    );
    assert_eq!(
        parse_duration("P-1Y-2M"),
        Some(Duration::from_nanos(-14, 0, 0))
    );
    assert_eq!(
        parse_duration("-P1DT1H"),
        Some(Duration::from_nanos(0, -1, -3600 * SECOND))
    );
}

#[test]
fn malformed_durations_are_refused() {
    for text in [
        "",
        "P",
        "PT",
        "P1DT",
        "1D",
        "P1",
        "P1H",
        "PT1D",
        "P1D1Y",
        "P1Y1Y",
        "PT1S1M",
        "P1.5D",
        "PT1.5H",
        "PT1.S",
        "PT.5S",
        "PT1.0000000001S",
        "P 1D",
        "P1d",
        "next week",
        "P99999999999999999999Y",
        "PT99999999999999999H",
    ] {
        assert_eq!(parse_duration(text), None, "{text:?}");
    }
}

fn zoned_time(time: LocalTime, offset_seconds: i32) -> Value {
    Value::Time(Time {
        time,
        offset_seconds,
    })
}

#[test]
fn local_times_read_with_or_without_seconds_and_fractions() {
    for (text, expected) in [
        ("09:30", time(9, 30, 0, 0)),
        ("09:30:15", time(9, 30, 15, 0)),
        ("09:30:15.250", time(9, 30, 15, 250_000_000)),
        ("09:30:15.000000001", time(9, 30, 15, 1)),
        ("00:00", time(0, 0, 0, 0)),
        ("23:59:59.999999999", time(23, 59, 59, 999_999_999)),
    ] {
        assert_eq!(
            parse_time_of_day(text),
            Ok(Value::LocalTime(expected)),
            "{text:?}"
        );
    }
}

#[test]
fn zoned_times_read_with_z_or_an_offset() {
    for (text, expected) in [
        ("09:30Z", zoned_time(time(9, 30, 0, 0), 0)),
        ("09:30:00+02:00", zoned_time(time(9, 30, 0, 0), 7200)),
        (
            "09:30-05:30",
            zoned_time(time(9, 30, 0, 0), -(5 * 3600 + 1800)),
        ),
        (
            "09:30:15.5+05:45",
            zoned_time(time(9, 30, 15, 500_000_000), 5 * 3600 + 45 * 60),
        ),
        ("09:30+00:00", zoned_time(time(9, 30, 0, 0), 0)),
        ("09:30-00:00", zoned_time(time(9, 30, 0, 0), 0)),
        ("09:30+18:00", zoned_time(time(9, 30, 0, 0), 18 * 3600)),
        (
            "09:30-03:30:15",
            zoned_time(time(9, 30, 0, 0), -(3 * 3600 + 30 * 60 + 15)),
        ),
    ] {
        assert_eq!(parse_time_of_day(text), Ok(expected), "{text:?}");
    }
}

#[test]
fn malformed_times_and_named_zones_are_refused() {
    for text in [
        "",
        "noon",
        "24:00",
        "9:30",
        "09:60",
        "09:30:60",
        "09",
        "09:30:",
        "09:30.5",
        "09:30:15.",
        "09:30:15.1234567890",
        "09:30+19:00",
        "09:30+2:00",
        "09:30+02",
        "09:30ZZ",
        "09:30 Z",
        "09:30[Europe/Berlin]",
        "09:30+02:00[Europe/Berlin]",
        "09:30Z[UTC]",
        "2024-05-01T09:30:00",
        "2024-05-01T09:30:00+02:00",
    ] {
        assert_eq!(
            parse_time_of_day(text),
            Err(ParamError::NotATime),
            "{text:?}"
        );
    }
}
