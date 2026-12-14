//! Property profiles on the fixtures (issue #20): the `typed` fixture's text
//! date and mixed-type property, every profile statement under safe mode, and
//! a profile that is stopped.

mod support;

use std::path::Path;

use relatitor_core::catalog::{
    Catalog, DISTINCT_CAP, Mark, Owner, PropertyRow, filter_rows, marks_with, profile,
    profile_statements, property_rows,
};
use relatitor_core::engine::RelateEngine;
use relatitor_core::result::{Date, Value};
use relatitor_core::session::{Location, Namespace, RunOptions, Session, SessionError};
use support::{fixture, fixture_rl};

fn open(store: &Path) -> Session {
    Session::open_snapshot(&RelateEngine, &Location::path(store))
        .unwrap_or_else(|err| panic!("open {}: {err}", store.display()))
}

/// No timeout, no row limit, no safe mode: for a statement the test cancels
/// itself. `RunOptions::unguarded` is test-only inside the core (issue #195).
fn no_timeout() -> RunOptions {
    RunOptions {
        timeout: None,
        row_limit: None,
        safe_mode: Some(false),
        namespace: Namespace::Data,
    }
}

fn rows_of(session: &Session) -> Vec<PropertyRow> {
    let catalog = Catalog::load(session, RunOptions::default())
        .wait()
        .expect("the catalog loads");
    property_rows(&catalog)
}

fn find<'a>(rows: &'a [PropertyRow], label: &str, property: &str) -> &'a PropertyRow {
    let at = filter_rows(rows, Some(label), property)
        .into_iter()
        .find(|&at| rows[at].property == property)
        .unwrap_or_else(|| panic!("no row {label}.{property}"));
    &rows[at]
}

#[test]
fn typed_fixture_profiles_the_text_date_and_the_mixed_types() {
    for store in [fixture("typed"), fixture_rl("typed")]
        .into_iter()
        .flatten()
    {
        let at = store.display();
        let session = open(&store);
        let rows = rows_of(&session);

        // `db.schema.nodeTypeProperties()` lists both types of a mixed
        // property; the row marks it.
        let code = find(&rows, "Event", "code");
        assert_eq!(code.types, ["INTEGER NOT NULL", "STRING NOT NULL"], "{at}");
        assert_eq!(code.marks, [Mark::MixedTypes], "{at}");
        assert_eq!(code.mandatory, Some(true), "{at}");
        let p = profile(&session, code, RunOptions::default())
            .wait()
            .unwrap_or_else(|err| panic!("{at}: profile of code: {err}"));
        assert_eq!((p.sampled, p.present, p.distinct), (20, 20, 20), "{at}");
        assert!(!p.distinct_capped);
        // The integers give the range, the strings their lengths.
        assert_eq!(p.min, Some(Value::Integer(202_402)), "{at}");
        assert_eq!(p.max, Some(Value::Integer(202_512)), "{at}");
        assert_eq!(p.length, Some((4, 5)), "{at}: EV-1 to EV-23");
        assert!(!p.date_as_text, "{at}");

        // The date stored as text.
        let reported = find(&rows, "Event", "reported");
        assert_eq!(reported.types, ["STRING NOT NULL"], "{at}");
        assert!(reported.marks.is_empty(), "{at}");
        let p = profile(&session, reported, RunOptions::default())
            .wait()
            .unwrap_or_else(|err| panic!("{at}: profile of reported: {err}"));
        assert!(p.date_as_text, "{at}");
        assert_eq!(p.length, Some((10, 10)), "{at}");
        assert_eq!(p.min, None, "{at}: no range for text");
        assert_eq!(marks_with(reported, Some(&p)), [Mark::DateAsText], "{at}");

        // A real date: its range, and not text.
        let on = find(&rows, "Event", "on");
        let p = profile(&session, on, RunOptions::default())
            .wait()
            .unwrap_or_else(|err| panic!("{at}: profile of on: {err}"));
        assert_eq!(
            p.min,
            Some(Value::Date(Date {
                year: 2024,
                month: 1,
                day: 1
            })),
            "{at}"
        );
        assert!(matches!(p.max, Some(Value::Date(_))), "{at}");
        assert!(!p.date_as_text && p.length.is_none(), "{at}");

        // The point index marks its property.
        assert_eq!(
            find(&rows, "Place", "location").marks,
            [Mark::Indexed],
            "{at}"
        );

        // A relationship type with no properties gives no row; an Event's
        // `url` is plain text.
        assert!(
            !rows
                .iter()
                .any(|r| r.owner == Owner::RelationshipType("HELD_IN".into())),
            "{at}"
        );
        let url = find(&rows, "Event", "url");
        let p = profile(&session, url, RunOptions::default())
            .wait()
            .unwrap();
        assert!(!p.date_as_text, "{at}");
        assert!(p.distinct <= DISTINCT_CAP);
    }
}

#[test]
fn vectors_profile_their_dimension_and_sparsity() {
    let Some(store) = fixture("vectors") else {
        return;
    };
    let session = open(&store);
    let rows = rows_of(&session);
    for property in ["embedding", "embeddingList"] {
        let row = find(&rows, "Item", property);
        let p = profile(&session, row, RunOptions::default())
            .wait()
            .unwrap_or_else(|err| panic!("profile of {property}: {err}"));
        let vector = p.vector.unwrap_or_else(|| panic!("{property} is a vector"));
        assert_eq!(vector.dimension, 8, "{property}");
        // Item 18 has one non-zero coordinate; item 19 is all zero.
        assert!(
            (vector.sparse_share - 2. / 20.).abs() < 1e-9,
            "{property}: {}",
            vector.sparse_share
        );
    }
}

/// Every statement of every property of every fixture runs under the app's
/// default options: safe mode on, a timeout.
#[test]
fn every_profile_statement_passes_safe_mode() {
    let options = RunOptions::default();
    assert_eq!(options.safe_mode, Some(true));
    assert!(options.timeout.is_some());
    for name in ["basic", "typed", "vectors", "document", "findings"] {
        let Some(store) = fixture(name) else {
            continue;
        };
        let session = open(&store);
        let rows = rows_of(&session);
        assert!(!rows.is_empty(), "{name} has properties");
        for row in &rows {
            for (statement, params) in profile_statements(row) {
                session
                    .run(&statement, params, options)
                    .wait()
                    .unwrap_or_else(|err| panic!("{name}: {statement}: {err}"));
            }
            profile(&session, row, options)
                .wait()
                .unwrap_or_else(|err| panic!("{name}: profile of {}: {err}", row.property));
        }
    }
}

/// A profile sent behind a statement that never ends, then cancelled, never
/// runs and ends as cancelled.
#[test]
fn a_cancelled_profile_ends_cancelled() {
    let Some(store) = fixture("typed") else {
        return;
    };
    let session = open(&store);
    let rows = rows_of(&session);
    let row = find(&rows, "Event", "summary");
    let endless = session.run(
        "UNWIND range(1, 1000000000) AS x WITH x WHERE x < 0 RETURN count(x) AS n",
        Default::default(),
        no_timeout(),
    );
    let pending = profile(&session, row, RunOptions::default());
    pending.cancel();
    let blocker = endless.cancel_token();
    blocker.cancel();
    assert_eq!(pending.wait(), Err(SessionError::Cancelled));
    let _ = endless.wait();
}
