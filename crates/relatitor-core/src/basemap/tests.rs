//! The reader against the test-only encoder: round trips, the committed
//! sample, and files damaged on purpose.
//!
//! `sample_encodes_to_the_committed_bytes` compares the encoder's output for
//! [`write::sample`] with `tests/data/basemap/sample-v1.rbt`. After changing
//! the sample on purpose, rewrite the file with
//! `RELATITOR_BLESS=1 cargo test -p relatitor-core basemap`. The layout itself
//! must not change: a new layout is a new version (ADR-0055).

use super::model::{EMPTY_BBOX, Kind};
use super::rbt::{
    Column, ColumnType, Geometry, MAGIC, ReadError, Reference, TopoLayer, Topology, VERSION, Value,
    read,
};
use super::varint::{put_i, put_u};
use super::write::{NULL, encode, int_value, sample, str_value, tenths_value};

const SAMPLE_PATH: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/data/basemap/sample-v1.rbt"
);

/// The fixed part of every file: magic, version and a grid of 0.001.
fn header() -> Vec<u8> {
    let mut b = MAGIC.to_vec();
    b.push(VERSION);
    b.extend_from_slice(&0.001f64.to_le_bytes());
    b
}

fn empty(grid: f64) -> Topology {
    Topology {
        grid,
        strings: vec![],
        points: vec![],
        starts: vec![0],
        layers: vec![],
    }
}

fn layer(name: u32, kind: Kind, columns: Vec<Column>, geometries: Vec<Geometry>) -> TopoLayer {
    TopoLayer {
        name,
        kind,
        columns,
        geometries,
    }
}

#[test]
fn sample_encodes_to_the_committed_bytes() {
    let bytes = encode(&sample());
    if std::env::var_os("RELATITOR_BLESS").is_some() {
        let path = std::path::Path::new(SAMPLE_PATH);
        std::fs::create_dir_all(path.parent().expect("a parent folder")).expect("create folder");
        std::fs::write(path, &bytes).expect("write the sample");
        return;
    }
    let committed = std::fs::read(SAMPLE_PATH).expect(
        "tests/data/basemap/sample-v1.rbt is missing; \
         run RELATITOR_BLESS=1 cargo test -p relatitor-core basemap",
    );
    assert!(
        committed == bytes,
        "the encoder no longer reproduces tests/data/basemap/sample-v1.rbt byte for byte; \
         if the sample changed on purpose, run RELATITOR_BLESS=1 cargo test -p relatitor-core basemap"
    );
}

#[test]
fn sample_is_small() {
    let n = encode(&sample()).len();
    assert!((100..4096).contains(&n), "{n} bytes");
}

#[test]
fn round_trips() {
    let mut multi = sample();
    // A multipoint, a polygon with a hole, a multipolygon and backwards
    // references in a line.
    multi.layers.push(layer(
        5,
        Kind::Point,
        vec![],
        vec![Geometry::Points(vec![
            [0, 0],
            [i32::MAX, i32::MAX],
            [-5, 7],
        ])],
    ));
    multi.layers.push(layer(
        0,
        Kind::Polygon,
        vec![col(3, ColumnType::Tenths, vec![tenths_value(-15)])],
        vec![Geometry::Polygons(vec![
            vec![vec![0, 1], vec![!4, !3]],
            vec![vec![2, !0]],
        ])],
    ));
    multi.layers.push(layer(
        4,
        Kind::Line,
        vec![col(
            2,
            ColumnType::Int,
            vec![int_value(i64::MAX), int_value(i64::MIN + 1), NULL],
        )],
        vec![
            Geometry::Lines(vec![vec![!4, !3, 2]]),
            Geometry::Lines(vec![]),
            Geometry::Lines(vec![vec![0], vec![0]]),
        ],
    ));

    let mut empty_layers = empty(0.0001);
    empty_layers.strings = vec!["a".into(), "".into()];
    empty_layers.layers = vec![
        layer(0, Kind::Point, vec![], vec![]),
        layer(1, Kind::Line, vec![col(0, ColumnType::Int, vec![])], vec![]),
        layer(0, Kind::Polygon, vec![], vec![]),
    ];

    let mut arcs_only = empty(1.0);
    arcs_only.points = vec![[1, 2], [3, 4], [-1, -2]];
    arcs_only.starts = vec![0, 0, 3];

    for t in [sample(), multi, empty(0.001), empty_layers, arcs_only] {
        assert_eq!(read(&encode(&t)), Ok(t));
    }
}

fn col(name: u32, ty: ColumnType, values: Vec<u64>) -> Column {
    Column { name, ty, values }
}

#[test]
fn a_tier_with_no_features_resolves_to_no_layers() {
    let t = read(&encode(&empty(0.001))).expect("reads");
    assert_eq!(t.arc_count(), 0);
    assert_eq!(t.to_tier().expect("resolves").layers, vec![]);
}

#[test]
fn values_decode_by_column_type() {
    let t = sample();
    let countries = &t.layers[0];
    let name = t.column(countries, "name").expect("name");
    let pop = t.column(countries, "pop").expect("pop");
    let mz = t.column(countries, "mz").expect("mz");
    assert_eq!(t.value(name, 1), Some(Value::Str("Østmark")));
    assert_eq!(t.value(pop, 0), Some(Value::Int(1200)));
    assert_eq!(t.value(pop, 1), None);
    assert_eq!(t.value(mz, 0), Some(Value::Tenths(1.7)));
    assert_eq!(t.value(mz, 1), Some(Value::Tenths(0.0)));
    // Past the last feature.
    assert_eq!(t.value(mz, 2), None);
    assert!(t.column(countries, "code").is_none());
}

#[test]
fn arcs_and_paths_out_of_range_are_none() {
    let t = sample();
    assert_eq!(t.arc_count(), 5);
    assert_eq!(t.arc(4).map(<[_]>::len), Some(3));
    assert_eq!(t.arc(5), None);
    assert_eq!(t.arc(usize::MAX), None);
    assert_eq!(t.path(&[5]), None);
    assert_eq!(t.path(&[!5]), None);
    assert_eq!(t.path(&[i64::MIN]), None);
    assert_eq!(t.path(&[]), Some(vec![]));
}

#[test]
fn a_topology_broken_by_hand_does_not_resolve() {
    let mut t = sample();
    t.layers[0].geometries[0] = Geometry::Polygons(vec![vec![vec![9]]]);
    assert_eq!(t.to_tier(), Err(ReadError::BadReference(Reference::Arc)));

    let mut t = sample();
    t.layers[1].name = 99;
    assert_eq!(t.to_tier(), Err(ReadError::BadReference(Reference::String)));

    // Starts out of order, or past the points, give no arc.
    let mut t = sample();
    t.starts = vec![0, 4, 2, 99];
    assert_eq!(t.arc(1), None);
    assert_eq!(t.arc(2), None);
    assert!(t.to_tier().is_err());

    // Short column values and a string value past the table read as null.
    let mut t = sample();
    t.layers[0].columns[0].values = vec![str_value(99)];
    let tier = t.to_tier().expect("resolves");
    assert_eq!(tier.layers[0].features[0].name, None);
    assert_eq!(tier.layers[0].features[1].name, None);
}

#[test]
fn bad_magic_is_refused() {
    let mut b = encode(&sample());
    b[0] = b'X';
    assert_eq!(read(&b), Err(ReadError::BadMagic));
    assert_eq!(read(b"RBT2"), Err(ReadError::BadMagic));
    assert_eq!(read(b"not a tier file"), Err(ReadError::BadMagic));
}

#[test]
fn other_versions_are_refused() {
    for v in [0u8, 2, 255] {
        let mut b = encode(&sample());
        b[4] = v;
        assert_eq!(read(&b), Err(ReadError::Version(v)));
    }
}

#[test]
fn a_bad_grid_is_refused() {
    for grid in [0.0, -0.001, f64::NAN, f64::INFINITY] {
        assert_eq!(read(&encode(&empty(grid))), Err(ReadError::BadGrid));
    }
}

#[test]
fn every_truncation_is_refused() {
    let b = encode(&sample());
    for len in 0..b.len() {
        assert!(read(&b[..len]).is_err(), "a prefix of {len} bytes was read");
    }
}

#[test]
fn trailing_bytes_are_refused() {
    let mut b = encode(&sample());
    b.push(0);
    assert_eq!(read(&b), Err(ReadError::TrailingBytes));
}

#[test]
fn huge_counts_are_refused_before_allocating() {
    for n in [u64::MAX, u64::from(u32::MAX), 1 << 40] {
        let mut b = header();
        put_u(&mut b, n);
        assert_eq!(read(&b), Err(ReadError::Truncated), "a string count of {n}");
    }
    // One more string than bytes left.
    let mut b = header();
    put_u(&mut b, 3);
    b.extend_from_slice(&[0, 0]);
    assert_eq!(read(&b), Err(ReadError::Truncated));
    // A huge arc count, and a huge point count in an arc.
    let mut b = header();
    put_u(&mut b, 0);
    put_u(&mut b, u64::MAX >> 1);
    assert_eq!(read(&b), Err(ReadError::Truncated));
    let mut b = header();
    put_u(&mut b, 0);
    put_u(&mut b, 1);
    put_u(&mut b, 1u64 << 50);
    assert_eq!(read(&b), Err(ReadError::Truncated));
}

#[test]
fn arc_references_past_the_end_are_refused() {
    for r in [5, !5, i64::MAX, i64::MIN] {
        let mut t = sample();
        t.layers[1].geometries[0] = Geometry::Lines(vec![vec![3], vec![r]]);
        assert_eq!(
            read(&encode(&t)),
            Err(ReadError::BadReference(Reference::Arc)),
            "reference {r}"
        );
    }
    // Any reference in a tier with no arcs.
    let mut t = empty(0.001);
    t.strings = vec!["l".into()];
    t.layers = vec![layer(
        0,
        Kind::Polygon,
        vec![],
        vec![Geometry::Polygons(vec![vec![vec![0]]])],
    )];
    assert_eq!(
        read(&encode(&t)),
        Err(ReadError::BadReference(Reference::Arc))
    );
}

#[test]
fn string_indexes_past_the_end_are_refused() {
    let bad = Err(ReadError::BadReference(Reference::String));
    let mut t = sample();
    t.layers[2].name = 11;
    assert_eq!(read(&encode(&t)), bad, "a layer name");

    let mut t = sample();
    t.layers[2].columns[1].name = 1000;
    assert_eq!(read(&encode(&t)), bad, "a column name");

    let mut t = sample();
    t.layers[2].columns[0].values[2] = str_value(11);
    assert_eq!(read(&encode(&t)), bad, "a string value");

    let mut t = sample();
    t.layers[0].name = u32::MAX;
    assert_eq!(read(&encode(&t)), bad, "the largest index");

    // An integer column may hold any value.
    let mut t = sample();
    t.layers[2].columns[1].values[2] = str_value(11);
    assert!(read(&encode(&t)).is_ok());
}

#[test]
fn invalid_utf8_is_refused() {
    let mut b = encode(&sample());
    let at = b
        .windows(8)
        .position(|w| w == b"Westland")
        .expect("the name is in the file");
    b[at] = 0xff;
    assert_eq!(read(&b), Err(ReadError::BadUtf8));
}

#[test]
fn an_unknown_kind_or_column_type_is_refused() {
    // One string and one empty polygon layer: the file ends with the layer's
    // name, kind, column count and feature count.
    let mut t = empty(0.001);
    t.strings = vec!["l".into()];
    t.layers = vec![layer(0, Kind::Polygon, vec![], vec![])];
    let mut b = encode(&t);
    let kind = b.len() - 3;
    assert_eq!(b[kind], 2);
    b[kind] = 3;
    assert_eq!(read(&b), Err(ReadError::BadKind(3)));

    // With one column, the file ends with its name, type and the feature
    // count.
    t.layers[0].columns = vec![col(0, ColumnType::Tenths, vec![])];
    let mut b = encode(&t);
    let ty = b.len() - 2;
    assert_eq!(b[ty], 2);
    b[ty] = 7;
    assert_eq!(read(&b), Err(ReadError::BadColumnType(7)));
}

#[test]
fn coordinate_overflow_is_refused() {
    // An arc whose second point steps past i32::MAX.
    let mut b = header();
    put_u(&mut b, 0); // strings
    put_u(&mut b, 1); // arcs
    put_u(&mut b, 2); // points in the arc
    put_i(&mut b, i64::from(i32::MAX));
    put_i(&mut b, 0);
    put_i(&mut b, 1);
    put_i(&mut b, 0);
    put_u(&mut b, 0); // layers
    assert_eq!(read(&b), Err(ReadError::CoordinateOverflow));

    // A delta that overflows i64 itself.
    let mut b = header();
    put_u(&mut b, 0);
    put_u(&mut b, 1);
    put_u(&mut b, 2);
    put_i(&mut b, i64::from(i32::MIN));
    put_i(&mut b, 0);
    put_i(&mut b, i64::MIN);
    put_i(&mut b, 0);
    put_u(&mut b, 0);
    assert_eq!(read(&b), Err(ReadError::CoordinateOverflow));

    // A point of a point layer.
    let mut b = header();
    put_u(&mut b, 1);
    put_u(&mut b, 1);
    b.push(b'p');
    put_u(&mut b, 0); // arcs
    put_u(&mut b, 1); // layers
    put_u(&mut b, 0); // name
    b.push(0); // point
    put_u(&mut b, 0); // columns
    put_u(&mut b, 1); // features
    put_u(&mut b, 1); // points
    put_i(&mut b, 0);
    put_i(&mut b, -(1i64 << 40));
    assert_eq!(read(&b), Err(ReadError::CoordinateOverflow));
}

#[test]
fn an_overlong_varint_is_refused() {
    let mut b = header();
    b.extend_from_slice(&[0xff; 10]);
    b.push(0x01);
    assert_eq!(read(&b), Err(ReadError::BadVarint));
}

#[test]
fn flipping_any_byte_never_panics() {
    let b = encode(&sample());
    let mut refused = 0;
    for i in 0..b.len() {
        for flip in [0xff, 0x01, 0x80, 0x7f] {
            let mut d = b.clone();
            d[i] ^= flip;
            // Ok or Err; a panic fails the test.
            if let Ok(t) = read(&d) {
                // Whatever reads must also resolve.
                t.to_tier().expect("a topology that reads resolves");
            } else {
                refused += 1;
            }
        }
    }
    assert!(refused > 0);
}

#[test]
fn errors_say_what_is_wrong() {
    assert_eq!(
        ReadError::Version(2).to_string(),
        "unsupported tier layout version 2"
    );
    assert_eq!(
        ReadError::BadReference(Reference::Arc).to_string(),
        "an arc reference in the tier file is out of range"
    );
    let e: Box<dyn std::error::Error> = Box::new(ReadError::Truncated);
    assert_eq!(e.to_string(), "the tier file ends early");
}

#[test]
fn the_sample_loads_into_layers() {
    // The coordinates and values are checked against the committed file in
    // tests/basemap.rs.
    let tier = super::load(&encode(&sample())).expect("loads");
    let names: Vec<&str> = tier.layers.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["countries", "rivers", "places", "lakes"]);
    assert_eq!(tier.layer("countries").map(|l| l.features.len()), Some(2));
    assert_eq!(tier.layer("lakes").map(|l| l.features.len()), Some(0));
    assert_ne!(tier.layers[0].features[0].bbox, EMPTY_BBOX);
}
