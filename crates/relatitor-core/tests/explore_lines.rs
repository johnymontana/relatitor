//! Issue #51: lines between places on the `lens` and `typed` fixtures.
//!
//! Every statement is planned first (it must be a read) and runs under
//! `RunOptions::background(true)`: a timeout and safe mode on, on a snapshot
//! opened with safe mode on. The tests skip with a message when the fixtures
//! have not been built (`scripts/build-fixtures.sh`), unless
//! `RELATITOR_REQUIRE_FIXTURES=1`.
//!
//! The `lens` fixture (`fixtures/src/lens.cypher`) has eleven WGS-84 cities
//! and Gridtown, a Cartesian point, joined by fourteen roads: a chain
//! through all twelve and three shortcuts. One road, Madrid to Gridtown,
//! ends on the Cartesian point, so the ROAD path draws thirteen lines. Each
//! record is about one city, so the path through Record pairs no two
//! places.

mod support;

use std::collections::{BTreeMap, BTreeSet};

use relatitor_core::catalog::load_schema_patterns;
use relatitor_core::engine::RelateEngine;
use relatitor_core::explore::filter::{CompiledFilter, Filter, PlaceWeight};
use relatitor_core::explore::lines::{
    CandidatePath, LINE_PAIR_LIMIT, PATHS_SHOWN, candidate_paths, capped_words, lines_statement,
    load_pairs, load_paths, paths_statement,
};
use relatitor_core::explore::map::{MAP_POINT_LIMIT, MapStatements, Place, load_points};
use relatitor_core::result::{QueryKind, Value};
use relatitor_core::session::{Location, Params, RunOptions, Session};

fn open(name: &str) -> Option<Session> {
    let path = support::fixture(name)?;
    let session =
        Session::open_snapshot(&RelateEngine, &Location::path(&path)).expect("open the fixture");
    assert!(session.safe_mode(), "the snapshot opens with safe mode on");
    Some(session)
}

fn assert_read(session: &Session, compiled: &CompiledFilter) {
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
}

fn places(session: &Session, label: &str, property: &str) -> Vec<Place> {
    let statements = MapStatements::new(
        &Filter::label(label),
        property,
        &PlaceWeight::Degree,
        MAP_POINT_LIMIT,
    )
    .expect("compiles");
    load_points(session, statements, RunOptions::background(true))
        .wait()
        .expect("the places load")
        .places
}

fn paths(session: &Session, from: &str) -> Vec<CandidatePath> {
    let patterns = load_schema_patterns(session, RunOptions::background(true))
        .wait()
        .expect("the patterns load");
    let found = candidate_paths(&patterns, &[from.to_owned()], from, 3);
    // Every step of every path is a pattern of the schema.
    for path in &found {
        let mut at = path.from.clone();
        for step in &path.steps {
            let exists = patterns.iter().any(|p| {
                p.rel_type == step.rel_type
                    && if step.forward {
                        p.from == at && p.to == step.to
                    } else {
                        p.to == at && p.from == step.to
                    }
            });
            assert!(exists, "{} is not in the schema", path.words());
            at = step.to.clone();
        }
    }
    found
}

fn find(paths: &[CandidatePath], words: &str) -> CandidatePath {
    paths
        .iter()
        .find(|p| p.words() == words)
        .unwrap_or_else(|| {
            panic!(
                "no {words} among {:?}",
                paths.iter().map(|p| p.words()).collect::<Vec<_>>()
            )
        })
        .clone()
}

fn ids(places: &[Place]) -> Vec<i64> {
    places
        .iter()
        .map(|p| p.id.parse().expect("an id"))
        .collect()
}

/// Acceptance: the ROAD path draws one line per pair of connected cities,
/// with the cities' points as its ends, as a direct query says.
#[test]
fn road_lines_join_the_cities_the_roads_join() {
    let Some(session) = open("lens") else { return };
    let cities = places(&session, "City", "location");
    assert_eq!(cities.len(), 11);
    let found = paths(&session, "City");
    assert_eq!(found[0].words(), "City -ROAD-> City");
    let road = find(&found, "City -ROAD-> City");
    let compiled = lines_statement(
        &road,
        "location",
        "location",
        &ids(&cities),
        LINE_PAIR_LIMIT,
    )
    .expect("compiles");
    assert_read(&session, &compiled);
    let read = load_pairs(
        &session,
        compiled,
        LINE_PAIR_LIMIT,
        RunOptions::background(true),
    )
    .wait()
    .expect("the pairs load under safe mode");
    assert_eq!(read.pairs.len(), 13);
    assert_eq!(capped_words(read.found, LINE_PAIR_LIMIT), None);
    assert!(read.pairs.iter().all(|p| p.paths == 1));

    // The direct query: every road, with both ends' points.
    let direct = session
        .run(
            "MATCH (a:City)-[:ROAD]->(b:City) RETURN id(a), a.location, id(b), b.location LIMIT 100",
            Params::new(),
            RunOptions::default(),
        )
        .wait()
        .expect("the roads");
    assert_eq!(direct.rows.len(), 14);
    let mut expected = BTreeSet::new();
    for row in &direct.rows {
        let (Value::Integer(a), Value::Point(pa), Value::Integer(b), Value::Point(pb)) =
            (&row[0], &row[1], &row[2], &row[3])
        else {
            panic!("{row:?}");
        };
        if pa.is_geographic() && pb.is_geographic() {
            expected.insert((
                a.to_string(),
                format!("{:.6},{:.6}", pa.x, pa.y),
                b.to_string(),
                format!("{:.6},{:.6}", pb.x, pb.y),
            ));
        }
    }
    let drawn: BTreeSet<_> = read
        .pairs
        .iter()
        .map(|p| {
            (
                p.from_id.clone(),
                format!("{:.6},{:.6}", p.from.lon, p.from.lat),
                p.to_id.clone(),
                format!("{:.6},{:.6}", p.to.lon, p.to.lat),
            )
        })
        .collect();
    assert_eq!(drawn, expected);
    // The ends are the places the map drew.
    let at: BTreeMap<&str, (f64, f64)> = cities
        .iter()
        .map(|c| (c.id.as_str(), (c.at.lon, c.at.lat)))
        .collect();
    for pair in &read.pairs {
        assert_eq!(at[pair.from_id.as_str()], (pair.from.lon, pair.from.lat));
        assert_eq!(at[pair.to_id.as_str()], (pair.to.lon, pair.to.lat));
    }

    // A click lists the path behind a pair: the one road.
    let porto = cities.iter().find(|c| c.caption == "Porto").unwrap();
    let coimbra = cities.iter().find(|c| c.caption == "Coimbra").unwrap();
    let compiled = paths_statement(
        &road,
        porto.id.parse().unwrap(),
        coimbra.id.parse().unwrap(),
        PATHS_SHOWN,
    )
    .unwrap();
    assert_read(&session, &compiled);
    let words = load_paths(&session, compiled, RunOptions::background(true))
        .wait()
        .expect("the paths load");
    assert_eq!(words, ["Porto -ROAD-> Coimbra"]);
}

/// The lines honour the places they are given: only lines from those places.
#[test]
fn lines_start_only_at_the_places_given() {
    let Some(session) = open("lens") else { return };
    let cities = places(&session, "City", "location");
    let road = find(&paths(&session, "City"), "City -ROAD-> City");
    let porto: Vec<Place> = cities
        .iter()
        .filter(|c| c.caption == "Porto")
        .cloned()
        .collect();
    let compiled =
        lines_statement(&road, "location", "location", &ids(&porto), LINE_PAIR_LIMIT).unwrap();
    let read = load_pairs(
        &session,
        compiled,
        LINE_PAIR_LIMIT,
        RunOptions::background(true),
    )
    .wait()
    .unwrap();
    // Porto to Coimbra, and the shortcut Porto to Badajoz.
    assert_eq!(read.pairs.len(), 2);
    assert!(read.pairs.iter().all(|p| p.from_id == porto[0].id));
    // No places, no lines.
    let compiled = lines_statement(&road, "location", "location", &[], LINE_PAIR_LIMIT).unwrap();
    let read = load_pairs(
        &session,
        compiled,
        LINE_PAIR_LIMIT,
        RunOptions::background(true),
    )
    .wait()
    .unwrap();
    assert!(read.pairs.is_empty());
}

/// The cap applies, and is stated, when the limit is lower than the pairs;
/// the most paths come first. Two roads apart, some pairs have two paths.
#[test]
fn the_pair_cap_applies_and_is_stated() {
    let Some(session) = open("lens") else { return };
    let cities = places(&session, "City", "location");
    let two = find(&paths(&session, "City"), "City -ROAD-> City -ROAD-> City");
    let compiled = lines_statement(&two, "location", "location", &ids(&cities), 3).unwrap();
    assert_read(&session, &compiled);
    let read = load_pairs(&session, compiled, 3, RunOptions::background(true))
        .wait()
        .expect("the pairs load under safe mode");
    assert_eq!(read.pairs.len(), 3);
    assert_eq!(read.found, 4);
    assert_eq!(
        capped_words(read.found, 3).as_deref(),
        Some("3 of more than 3 pairs, the most paths first")
    );
    let counts: Vec<u64> = read.pairs.iter().map(|p| p.paths).collect();
    let mut sorted = counts.clone();
    sorted.sort_by(|a, b| b.cmp(a));
    assert_eq!(counts, sorted);
}

/// Paths through an intermediate label run under safe mode: through Record
/// on `lens` (no pair: each record is about one city) and through Event on
/// `typed`.
#[test]
fn paths_through_another_label_run_under_safe_mode() {
    let Some(session) = open("lens") else { return };
    let cities = places(&session, "City", "location");
    let found = paths(&session, "City");
    let via = find(&found, "City <-ABOUT- Record -ABOUT-> City");
    let compiled =
        lines_statement(&via, "location", "location", &ids(&cities), LINE_PAIR_LIMIT).unwrap();
    assert_read(&session, &compiled);
    let read = load_pairs(
        &session,
        compiled,
        LINE_PAIR_LIMIT,
        RunOptions::background(true),
    )
    .wait()
    .expect("the pairs load under safe mode");
    assert!(read.pairs.is_empty(), "{:?}", read.pairs);
    // A three-step path too.
    let three = found
        .iter()
        .find(|p| p.steps.len() == 3)
        .expect("a path of three steps");
    let compiled = lines_statement(
        three,
        "location",
        "location",
        &ids(&cities),
        LINE_PAIR_LIMIT,
    )
    .unwrap();
    assert_read(&session, &compiled);
    load_pairs(
        &session,
        compiled,
        LINE_PAIR_LIMIT,
        RunOptions::background(true),
    )
    .wait()
    .expect("a three-step path loads under safe mode");

    let Some(typed) = open("typed") else { return };
    let places_typed = places(&typed, "Place", "location");
    let found = paths(&typed, "Place");
    let via = find(&found, "Place <-HELD_IN- Event -HELD_IN-> Place");
    let compiled = lines_statement(
        &via,
        "location",
        "location",
        &ids(&places_typed),
        LINE_PAIR_LIMIT,
    )
    .unwrap();
    assert_read(&typed, &compiled);
    load_pairs(
        &typed,
        compiled,
        LINE_PAIR_LIMIT,
        RunOptions::background(true),
    )
    .wait()
    .expect("the typed pairs load under safe mode");
}
