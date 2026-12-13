//! Issue #50: an area drawn on the Map lens returns exactly the places a
//! direct query returns, on the `typed` fixture.
//!
//! Each case draws a shape the way the lens does ([`area::box_from_corners`],
//! [`area::circle_from`]), turns it into the shared filter's area
//! ([`area::area_filter`]) and compiles it. The compiled statement must
//! explain as a read and run under safe mode on the snapshot, with the
//! fixture's point index, and give the same node ids as a hand-written
//! `point.withinBBox` or `point.distance` query with the same values as
//! parameters. A box across the antimeridian is split by the compiler; it is
//! checked against the union of two direct boxes.
//!
//! `typed` has eight places: Lisbon, Nairobi, Tokyo, Sydney, Sao Paulo,
//! Reykjavik, Toronto and Mumbai (`fixtures/src/typed.cypher`). The tests
//! skip with a message when the fixtures have not been built
//! (`scripts/build-fixtures.sh`), unless `RELATITOR_REQUIRE_FIXTURES=1`.

mod support;

use std::collections::BTreeSet;

use relatitor_core::basemap::projection::LonLat;
use relatitor_core::engine::RelateEngine;
use relatitor_core::explore::area::{self, Shape};
use relatitor_core::explore::filter::{CompiledFilter, Filter, Output, compile};
use relatitor_core::result::{QueryKind, ResultSet, Value};
use relatitor_core::session::{Location, Params, RunOptions, Session};

const DIRECT_BOX: &str = "MATCH (p:Place) \
     WHERE point.withinBBox(p.location, point({longitude: $w, latitude: $s}), \
     point({longitude: $e, latitude: $n})) RETURN id(p) AS id LIMIT 100";
const DIRECT_CIRCLE: &str = "MATCH (p:Place) \
     WHERE point.distance(p.location, point({longitude: $x, latitude: $y})) <= $m \
     RETURN id(p) AS id LIMIT 100";

fn open() -> Option<Session> {
    let path = support::fixture("typed")?;
    let session =
        Session::open_snapshot(&RelateEngine, &Location::path(&path)).expect("open the fixture");
    assert!(session.safe_mode(), "the snapshot opens with safe mode on");
    Some(session)
}

fn floats(entries: &[(&str, f64)]) -> Params {
    entries
        .iter()
        .map(|(k, v)| ((*k).to_owned(), Value::Float(*v)))
        .collect()
}

fn run(session: &Session, statement: &str, params: Params) -> ResultSet {
    session
        .run(statement.to_owned(), params, RunOptions::background(true))
        .wait()
        .unwrap_or_else(|e| panic!("run failed: {e}\n{statement}"))
}

/// The ids of the places the compiled area keeps, checked to be a read.
fn compiled_ids(session: &Session, compiled: &CompiledFilter) -> BTreeSet<i64> {
    let explained = session
        .explain(compiled.statement.clone(), compiled.params.clone())
        .wait()
        .unwrap_or_else(|e| panic!("explain failed: {e}\n{}", compiled.statement));
    assert_eq!(explained.query_kind, QueryKind::Read);
    let result = run(session, &compiled.statement, compiled.params.clone());
    result
        .rows
        .iter()
        .map(|row| match &row[0] {
            Value::Node(node) => node.id,
            other => panic!("not a node: {other:?}"),
        })
        .collect()
}

fn direct_ids(result: &ResultSet) -> BTreeSet<i64> {
    result
        .rows
        .iter()
        .map(|row| match &row[0] {
            Value::Integer(id) => *id,
            other => panic!("not an id: {other:?}"),
        })
        .collect()
}

fn names(session: &Session, ids: &BTreeSet<i64>) -> Vec<String> {
    let result = run(
        session,
        "MATCH (p:Place) WHERE id(p) IN $ids RETURN p.name ORDER BY p.name LIMIT 100",
        Params::from([(
            "ids".to_owned(),
            Value::List(ids.iter().map(|i| Value::Integer(*i)).collect()),
        )]),
    );
    result
        .rows
        .iter()
        .map(|row| match &row[0] {
            Value::String(name) => name.clone(),
            other => panic!("not a name: {other:?}"),
        })
        .collect()
}

fn compile_shape(shape: &Shape) -> CompiledFilter {
    let filter = Filter {
        area: Some(area::area_filter(shape, "location")),
        ..Filter::label("Place")
    };
    compile(&filter, &Output::Nodes { limit: 100 }).expect("the area compiles")
}

/// One box case: west, south, east, north, whether the drag crossed the
/// antimeridian, and the places expected inside.
struct BoxCase {
    west: f64,
    south: f64,
    east: f64,
    north: f64,
    crossed: bool,
    expected: &'static [&'static str],
}

const BOXES: &[BoxCase] = &[
    BoxCase {
        west: -30.,
        south: 30.,
        east: 40.,
        north: 70.,
        crossed: false,
        expected: &["Lisbon", "Reykjavik"],
    },
    BoxCase {
        west: -90.,
        south: -40.,
        east: -40.,
        north: 50.,
        crossed: false,
        expected: &["Sao Paulo", "Toronto"],
    },
    BoxCase {
        west: 60.,
        south: -40.,
        east: 160.,
        north: 40.,
        crossed: false,
        expected: &["Mumbai", "Sydney", "Tokyo"],
    },
    // The edges of the world, exactly.
    BoxCase {
        west: -180.,
        south: -90.,
        east: 180.,
        north: 90.,
        crossed: false,
        expected: &[
            "Lisbon",
            "Mumbai",
            "Nairobi",
            "Reykjavik",
            "Sao Paulo",
            "Sydney",
            "Tokyo",
            "Toronto",
        ],
    },
    // Across the antimeridian.
    BoxCase {
        west: 130.,
        south: -40.,
        east: -70.,
        north: 50.,
        crossed: true,
        expected: &["Sydney", "Tokyo", "Toronto"],
    },
    BoxCase {
        west: 150.,
        south: -40.,
        east: -150.,
        north: 0.,
        crossed: true,
        expected: &["Sydney"],
    },
];

/// Acceptance: a box over part of the map returns exactly the places a
/// direct `point.withinBBox` query returns; a box across the antimeridian
/// returns the union of two direct boxes, one each side of it.
#[test]
fn a_drawn_box_returns_what_a_direct_query_returns() {
    let Some(session) = open() else { return };
    for case in BOXES {
        let corner_a = LonLat::new(case.west, case.south);
        let corner_b = LonLat::new(case.east, case.north);
        let drawn = area::box_from_corners(corner_a, corner_b, case.crossed);
        assert_eq!(drawn.west, case.west);
        assert_eq!(drawn.east, case.east);
        let compiled = compile_shape(&Shape::Box(drawn));
        let got = compiled_ids(&session, &compiled);
        let direct = |w: f64, e: f64| {
            direct_ids(&run(
                &session,
                DIRECT_BOX,
                floats(&[("w", w), ("s", case.south), ("e", e), ("n", case.north)]),
            ))
        };
        let want = if case.west > case.east {
            let mut both = direct(case.west, 180.);
            both.extend(direct(-180., case.east));
            both
        } else {
            direct(case.west, case.east)
        };
        assert_eq!(got, want, "box {:?}", (case.west, case.east));
        assert_eq!(
            names(&session, &got),
            case.expected,
            "box {:?}",
            (case.west, case.east)
        );
    }
}

/// One circle case: the centre, the radius in metres, and how many places
/// are within it.
const CIRCLES: &[(f64, f64, f64, usize)] = &[
    (-9.14, 38.72, 50_000., 1),
    (-9.14, 38.72, 3_000_000., 2),
    (-9.14, 38.72, 7_000_000., 4),
    (100., 0., 5_000_000., 1),
    (0., 0., 1., 0),
];

/// Acceptance: a circle's count matches a direct `point.distance` count.
#[test]
fn a_drawn_circle_counts_what_a_direct_query_counts() {
    let Some(session) = open() else { return };
    for &(lon, lat, metres, expected) in CIRCLES {
        let shape = Shape::Circle {
            centre: LonLat::new(lon, lat),
            metres,
        };
        let filter = Filter {
            area: Some(area::area_filter(&shape, "location")),
            ..Filter::label("Place")
        };
        let count = compile(&filter, &Output::Count).expect("the area compiles");
        let counted = run(&session, &count.statement, count.params.clone());
        let Value::Integer(n) = counted.rows[0][0] else {
            panic!("not a count: {:?}", counted.rows);
        };
        let direct = run(
            &session,
            DIRECT_CIRCLE,
            floats(&[("x", lon), ("y", lat), ("m", metres)]),
        );
        assert_eq!(n as usize, direct.rows.len(), "circle {lon} {lat} {metres}");
        assert_eq!(n as usize, expected, "circle {lon} {lat} {metres}");
        // The nodes too, not only the count.
        let got = compiled_ids(&session, &compile_shape(&shape));
        assert_eq!(got, direct_ids(&direct));
    }
}

/// A circle drawn by dragging from Lisbon to Paris keeps the places within
/// that distance, as the haversine radius says.
#[test]
fn a_circle_drawn_from_a_drag_uses_its_radius_in_metres() {
    let Some(session) = open() else { return };
    let shape = area::circle_from(LonLat::new(-9.14, 38.72), LonLat::new(2.35, 48.86));
    let Shape::Circle { metres, .. } = shape else {
        panic!("a circle");
    };
    assert!((1_400_000. ..1_500_000.).contains(&metres), "{metres}");
    let got = compiled_ids(&session, &compile_shape(&shape));
    assert_eq!(names(&session, &got), ["Lisbon"]);
}
