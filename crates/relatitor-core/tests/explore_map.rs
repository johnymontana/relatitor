//! Issue #49: the Map lens's places on the `typed` and `lens` fixtures.
//!
//! Every statement is planned first (it must be a read) and runs under
//! `RunOptions::background(true)`: a timeout and safe mode on, on a snapshot
//! opened with safe mode on. The tests skip with a message when the fixtures
//! have not been built (`scripts/build-fixtures.sh`), unless
//! `RELATITOR_REQUIRE_FIXTURES=1`.
//!
//! The expected places come from `fixtures/src/typed.cypher` (eight places in
//! eight countries) and `fixtures/src/lens.cypher` (eleven WGS-84 cities in
//! Portugal and Spain and Gridtown, a Cartesian point; each city has two
//! records about it and its roads, so Evora, Badajoz, Merida, Salamanca and
//! Madrid, with three roads, weigh 5 and the others 4).

mod support;

use std::collections::BTreeSet;

use relatitor_core::engine::RelateEngine;
use relatitor_core::explore::filter::{CompiledFilter, Filter, PlaceWeight, PropertyEquals};
use relatitor_core::explore::map::{
    MAP_POINT_LIMIT, MapPoints, MapStatements, cap_words, load_points, not_mappable_words,
};
use relatitor_core::result::{QueryKind, Value};
use relatitor_core::session::{Location, RunOptions, Session};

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

fn load(session: &Session, filter: &Filter, weight: PlaceWeight, limit: usize) -> MapPoints {
    let statements = MapStatements::new(filter, "location", &weight, limit).expect("compiles");
    assert_read(session, &statements.srids);
    assert_read(session, &statements.places);
    if let Some(filtered) = &statements.filtered {
        assert_read(session, filtered);
    }
    load_points(session, statements, RunOptions::background(true))
        .wait()
        .expect("the places load")
}

/// West, south, east, north of each country of the `typed` places, drawn by
/// hand around the country with a little room.
fn country_box(country: &str) -> (f64, f64, f64, f64) {
    match country {
        "Portugal" => (-9.6, 36.9, -6.1, 42.2),
        "Kenya" => (33.9, -4.7, 41.95, 5.1),
        "Japan" => (122.9, 24.0, 154.0, 45.6),
        "Australia" => (112.9, -43.7, 153.7, -10.6),
        "Brazil" => (-74.0, -33.8, -34.7, 5.3),
        "Iceland" => (-24.6, 63.3, -13.4, 66.6),
        "Canada" => (-141.0, 41.6, -52.6, 83.1),
        "India" => (68.1, 6.7, 97.4, 35.5),
        other => panic!("no box for {other}"),
    }
}

fn country_of(place: &str) -> &'static str {
    match place {
        "Lisbon" => "Portugal",
        "Nairobi" => "Kenya",
        "Tokyo" => "Japan",
        "Sydney" => "Australia",
        "Sao Paulo" => "Brazil",
        "Reykjavik" => "Iceland",
        "Toronto" => "Canada",
        "Mumbai" => "India",
        other => panic!("no country for {other}"),
    }
}

/// Acceptance: the `typed` fixture's points appear in the right countries.
#[test]
fn typed_places_fall_in_their_countries() {
    let Some(session) = open("typed") else { return };
    let points = load(
        &session,
        &Filter::label("Place"),
        PlaceWeight::Degree,
        MAP_POINT_LIMIT,
    );
    assert_eq!(points.places.len(), 8);
    assert_eq!(points.mappable_total, 8);
    assert_eq!(points.not_mappable, 0);
    assert_eq!(cap_words(points.places.len(), points.mappable_total), None);
    let mut seen = BTreeSet::new();
    for place in &points.places {
        let country = country_of(&place.caption);
        let (west, south, east, north) = country_box(country);
        assert!(
            (west..=east).contains(&place.at.lon) && (south..=north).contains(&place.at.lat),
            "{} at {:?} is not in {country}",
            place.caption,
            place.at
        );
        assert!(place.in_filter);
        seen.insert(country);
    }
    assert_eq!(seen.len(), 8, "{seen:?}");
}

/// The `lens` fixture: eleven places, Gridtown not mappable, and the weight
/// by degree as the roads and records say.
#[test]
fn lens_cities_by_degree_and_the_cartesian_point() {
    let Some(session) = open("lens") else { return };
    let points = load(
        &session,
        &Filter::label("City"),
        PlaceWeight::Degree,
        MAP_POINT_LIMIT,
    );
    assert_eq!(points.places.len(), 11);
    assert_eq!(points.mappable_total, 11);
    assert_eq!(points.not_mappable, 1);
    assert_eq!(
        not_mappable_words(points.not_mappable).as_deref(),
        Some("1 point is not on the map: it is not a WGS-84 point")
    );
    assert!(points.places.iter().all(|p| p.caption != "Gridtown"));
    let heavy: BTreeSet<&str> = points.places[..5]
        .iter()
        .map(|p| p.caption.as_str())
        .collect();
    assert_eq!(
        heavy,
        BTreeSet::from(["Badajoz", "Evora", "Madrid", "Merida", "Salamanca"])
    );
    assert!(points.places[..5].iter().all(|p| p.weight == 5.));
    assert!(points.places[5..].iter().all(|p| p.weight == 4.));
    // Every place is in Portugal or Spain.
    for p in &points.places {
        assert!(
            (-9.6..=-3.0).contains(&p.at.lon) && (36.0..=44.0).contains(&p.at.lat),
            "{p:?}"
        );
    }
    // The same load twice gives the same order.
    let again = load(
        &session,
        &Filter::label("City"),
        PlaceWeight::Degree,
        MAP_POINT_LIMIT,
    );
    assert_eq!(again.places, points.places);
}

/// The cap applies, and is stated, when the limit is lower than the places.
#[test]
fn the_cap_applies_and_is_stated() {
    let Some(session) = open("lens") else { return };
    let points = load(&session, &Filter::label("City"), PlaceWeight::Degree, 5);
    assert_eq!(points.places.len(), 5);
    assert_eq!(points.mappable_total, 11);
    assert_eq!(
        cap_words(points.places.len(), points.mappable_total).as_deref(),
        Some("5 of 11")
    );
    // The heaviest are the ones kept.
    assert!(points.places.iter().all(|p| p.weight == 5.));
}

/// A property weight, and a filter with a condition: every place is read,
/// and only those that pass are marked in the filter.
#[test]
fn a_filter_marks_the_places_that_pass_it() {
    let Some(session) = open("lens") else { return };
    let by_id = load(
        &session,
        &Filter::label("City"),
        PlaceWeight::Property("id".into()),
        MAP_POINT_LIMIT,
    );
    let order: Vec<&str> = by_id.places.iter().map(|p| p.caption.as_str()).collect();
    assert_eq!(order.first(), Some(&"Madrid"));
    assert_eq!(order.last(), Some(&"Porto"));
    assert_eq!(by_id.places[0].weight, 10.);

    let filter = Filter {
        equals: Some(PropertyEquals {
            property: "name".into(),
            value: Value::String("Lisbon".into()),
        }),
        ..Filter::label("City")
    };
    let points = load(&session, &filter, PlaceWeight::Degree, MAP_POINT_LIMIT);
    assert_eq!(points.places.len(), 11);
    let passing: Vec<&str> = points
        .places
        .iter()
        .filter(|p| p.in_filter)
        .map(|p| p.caption.as_str())
        .collect();
    assert_eq!(passing, ["Lisbon"]);
    // The statement shown is the filtered one.
    assert!(
        points
            .statement
            .statement
            .contains("n[$equalsProperty] = $equalsValue")
    );
}
