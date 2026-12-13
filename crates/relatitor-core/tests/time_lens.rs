//! Issue #43: the Time lens's counts on the `typed` fixture. Its 20 events
//! fall one a month from January 2024 to December 2025, with none from July
//! to October 2024 (`fixtures/src/typed.cypher`), on `Event.on` (a `DATE`)
//! and on `Event.startsAt` (a `ZONED DATETIME` in eight time zones, the same
//! day on its own clock).
//!
//! Every statement is explained (it must be a read) and run with safe mode
//! on and a timeout. The tests skip with a message when the fixtures have not
//! been built (`scripts/build-fixtures.sh`), unless
//! `RELATITOR_REQUIRE_FIXTURES=1`.

mod support;

use relatitor_core::engine::RelateEngine;
use relatitor_core::explore::PropertyKind;
use relatitor_core::explore::filter::{CompiledFilter, Filter};
use relatitor_core::explore::time::{
    Weekday, busiest, day_counts, heatmap, months, weeks, year_counts, year_statement,
    years_statement,
};
use relatitor_core::result::{Date, QueryKind, ResultSet, Value};
use relatitor_core::session::{Location, Params, RunOptions, Session};

fn open(name: &str) -> Option<Session> {
    let path = support::fixture(name)?;
    let session =
        Session::open_snapshot(&RelateEngine, &Location::path(&path)).expect("open the fixture");
    assert!(session.safe_mode());
    Some(session)
}

fn run(session: &Session, compiled: &CompiledFilter) -> ResultSet {
    let explained = session
        .explain(compiled.statement.clone(), compiled.params.clone())
        .wait()
        .unwrap_or_else(|e| panic!("explain failed: {e}\n{}", compiled.statement));
    assert_eq!(
        explained.query_kind,
        QueryKind::Read,
        "{}",
        compiled.statement
    );
    session
        .run(
            compiled.statement.clone(),
            compiled.params.clone(),
            RunOptions::background(true),
        )
        .wait()
        .unwrap_or_else(|e| panic!("run failed: {e}\n{}", compiled.statement))
}

const ZONED: PropertyKind = PropertyKind::DateTime { zoned: true };

/// The two properties, each with its kind and the statement that counts
/// one day directly.
fn properties() -> [(&'static str, PropertyKind, &'static str); 2] {
    [
        (
            "on",
            PropertyKind::Date,
            "MATCH (n:Event) WHERE n.on = $day RETURN count(*) AS count LIMIT 1",
        ),
        (
            "startsAt",
            ZONED,
            "MATCH (n:Event) WHERE date.truncate('day', n.startsAt) = $day \
             RETURN count(*) AS count LIMIT 1",
        ),
    ]
}

fn date(year: i64, month: u8, day: u8) -> Date {
    Date { year, month, day }
}

/// Acceptance 1: two years, with the gap visible in the days and months.
#[test]
fn typed_shows_two_years_with_the_gap() {
    let Some(session) = open("typed") else { return };
    let filter = Filter::label("Event");
    for (property, kind, _) in properties() {
        let years = year_counts(&run(&session, &years_statement(&filter, property).unwrap()).rows);
        assert_eq!(years, [(2024, 8), (2025, 12)], "{property}");

        let days_2024 = day_counts(
            2024,
            &run(
                &session,
                &year_statement(&filter, property, &kind, 2024).unwrap(),
            )
            .rows,
        );
        assert_eq!(days_2024.total(), 8, "{property}");
        let by_month = months(&days_2024);
        assert_eq!(by_month, [1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 1, 1], "{property}");
        // The heatmap has no shaded day from July to October 2024.
        let cells = heatmap(&days_2024, Weekday::Monday);
        assert_eq!(cells.len(), 366);
        assert!(
            cells
                .iter()
                .filter(|c| (7..=10).contains(&c.date.month))
                .all(|c| c.count == 0 && c.band.is_none()),
            "{property}"
        );
        assert_eq!(cells.iter().filter(|c| c.band == Some(3)).count(), 8);
        // Weeks, regrouped from the days, hold the same total.
        for first in [Weekday::Monday, Weekday::Sunday, Weekday::Saturday] {
            let total: u64 = weeks(&days_2024, first).iter().map(|(_, c)| c).sum();
            assert_eq!(total, 8, "{property} {first:?}");
        }
        assert_eq!(busiest(&days_2024), Some((date(2024, 1, 1), 1)));

        let days_2025 = day_counts(
            2025,
            &run(
                &session,
                &year_statement(&filter, property, &kind, 2025).unwrap(),
            )
            .rows,
        );
        assert_eq!(days_2025.total(), 12, "{property}");
        assert_eq!(months(&days_2025), [1; 12], "{property}");
        // An empty year in between has nothing.
        let days_2023 = day_counts(
            2023,
            &run(
                &session,
                &year_statement(&filter, property, &kind, 2023).unwrap(),
            )
            .rows,
        );
        assert_eq!(days_2023.total(), 0);
    }
}

/// Acceptance 2: each day's count in the heatmap equals a direct count, for
/// every day with data and a sample of days without.
#[test]
fn heatmap_counts_equal_a_direct_count() {
    let Some(session) = open("typed") else { return };
    let filter = Filter::label("Event");
    for (property, kind, direct) in properties() {
        for year in [2024, 2025] {
            let days = day_counts(
                year,
                &run(
                    &session,
                    &year_statement(&filter, property, &kind, year).unwrap(),
                )
                .rows,
            );
            let cells = heatmap(&days, Weekday::Sunday);
            let sampled = cells
                .iter()
                .enumerate()
                .filter(|(i, c)| c.count > 0 || i % 29 == 0)
                .map(|(_, c)| c);
            let mut checked = 0;
            for cell in sampled {
                let mut params = Params::new();
                params.insert("day".into(), Value::Date(cell.date));
                let result = session
                    .run(direct, params, RunOptions::background(true))
                    .wait()
                    .unwrap_or_else(|e| panic!("{direct}: {e}"));
                assert_eq!(
                    result.rows,
                    [vec![Value::Integer(cell.count as i64)]],
                    "{property} {}",
                    cell.date
                );
                checked += 1;
            }
            assert!(checked > 12, "{property} {year}: {checked} days checked");
        }
    }
}
