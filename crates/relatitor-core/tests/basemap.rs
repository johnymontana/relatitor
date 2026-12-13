//! The basemap tier reader against the committed sample tier,
//! `tests/data/basemap/sample-v1.rbt` (RBT1 layout version 1, ADR-0055).
//!
//! The sample is embedded at compile time, so the test reads the same bytes
//! on every platform; `.gitattributes` marks `*.rbt` binary so a Windows
//! checkout never converts its line endings. The unit tests in
//! `src/basemap/tests.rs` check that the test-only encoder reproduces it byte
//! for byte, and rewrite it with `RELATITOR_BLESS=1`.

use relatitor_core::basemap::{
    ColumnType, Geometry, Kind, MAGIC, ReadError, Reference, VERSION, Value, load, read,
};

const SAMPLE: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/data/basemap/sample-v1.rbt"
));

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

fn close_all(a: &[[f64; 2]], b: &[[f64; 2]]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(p, q)| close(p[0], q[0]) && close(p[1], q[1]))
}

fn close_bbox(a: [f64; 4], b: [f64; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| close(*x, y))
}

#[test]
fn the_sample_is_version_one() {
    assert_eq!(&SAMPLE[..4], MAGIC);
    assert_eq!(SAMPLE[4], VERSION);
    assert_eq!(VERSION, 1);
}

#[test]
fn the_sample_decodes_to_its_topology() {
    let t = read(SAMPLE).expect("the committed sample reads");
    assert_eq!(t.grid, 0.001);
    assert_eq!(t.arc_count(), 5);
    assert_eq!(t.strings.len(), 11);

    let layers: Vec<(&str, Kind, usize)> = t
        .layers
        .iter()
        .map(|l| (t.string(l.name).expect("name"), l.kind, l.geometries.len()))
        .collect();
    assert_eq!(
        layers,
        [
            ("countries", Kind::Polygon, 2),
            ("rivers", Kind::Line, 1),
            ("places", Kind::Point, 3),
            ("lakes", Kind::Polygon, 0),
        ]
    );

    // Both polygons use arc 0, their shared border: one forwards, the other
    // backwards.
    let countries = &t.layers[0];
    assert_eq!(
        countries.geometries,
        [
            Geometry::Polygons(vec![vec![vec![0, 1]]]),
            Geometry::Polygons(vec![vec![vec![2, !0]]]),
        ]
    );
    assert_eq!(
        t.arc(0),
        Some(&[[180_000, 90_000], [180_000, 91_000]][..]),
        "the shared border, on the meridian"
    );

    // Columns of all three types, with nulls and non-ASCII names.
    let types: Vec<(&str, ColumnType)> = countries
        .columns
        .iter()
        .map(|c| (t.string(c.name).expect("column name"), c.ty))
        .collect();
    assert_eq!(
        types,
        [
            ("name", ColumnType::Str),
            ("pop", ColumnType::Int),
            ("mz", ColumnType::Tenths)
        ]
    );
    let value = |layer: usize, column: &str, feature: usize| {
        let l = &t.layers[layer];
        t.value(t.column(l, column).expect("column"), feature)
    };
    assert_eq!(value(0, "name", 0), Some(Value::Str("Westland")));
    assert_eq!(value(0, "name", 1), Some(Value::Str("Østmark")));
    assert_eq!(value(0, "pop", 0), Some(Value::Int(1200)));
    assert_eq!(value(0, "pop", 1), None);
    assert_eq!(value(0, "mz", 0), Some(Value::Tenths(1.7)));
    assert_eq!(value(0, "mz", 1), Some(Value::Tenths(0.0)));
    assert_eq!(value(1, "name", 0), None);
    assert_eq!(value(1, "mz", 0), Some(Value::Tenths(2.5)));
    assert_eq!(value(2, "name", 0), Some(Value::Str("Ålesund")));
    assert_eq!(value(2, "name", 1), Some(Value::Str("Port Lune")));
    assert_eq!(value(2, "name", 2), None);
    assert_eq!(value(2, "pop", 1), Some(Value::Int(2_500_000)));
    assert_eq!(value(2, "pop", 2), None);
    assert_eq!(t.layers[3].columns.len(), 1);
}

#[test]
fn the_sample_loads_into_features_in_degrees() {
    let tier = load(SAMPLE).expect("the committed sample loads");
    assert_eq!(tier.layers.len(), 4);

    let countries = tier.layer("countries").expect("countries");
    let [west, east] = &countries.features[..] else {
        panic!("two countries, not {}", countries.features.len());
    };
    assert_eq!(west.name.as_deref(), Some("Westland"));
    assert_eq!(west.min_zoom, 1.7);
    assert_eq!(west.parts.len(), 1);
    assert!(close_all(
        &west.parts[0],
        &[[0.0, 0.0], [0.0, 1.0], [-1.0, 1.0], [-1.0, 0.0], [0.0, 0.0]]
    ));
    assert!(close_bbox(west.bbox, [-1.0, 0.0, 0.0, 1.0]));

    assert_eq!(east.name.as_deref(), Some("Østmark"));
    assert_eq!(east.min_zoom, 0.0);
    // The border comes back reversed: north to south.
    assert!(close_all(
        &east.parts[0],
        &[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.0, 0.0]]
    ));
    assert!(close_bbox(east.bbox, [0.0, 0.0, 1.0, 1.0]));

    let rivers = tier.layer("rivers").expect("rivers");
    assert_eq!(rivers.kind, Kind::Line);
    let river = &rivers.features[0];
    assert_eq!(river.name, None);
    assert_eq!(river.min_zoom, 2.5);
    assert_eq!(river.parts.len(), 2);
    assert!(close_all(&river.parts[0], &[[-0.5, -1.0], [-0.4, -0.5]]));
    assert!(close_all(
        &river.parts[1],
        &[[0.5, -1.0], [0.6, -0.8], [0.7, -0.6]]
    ));
    assert!(close_bbox(river.bbox, [-0.5, -1.0, 0.7, -0.5]));

    let places = tier.layer("places").expect("places");
    let names: Vec<Option<&str>> = places.features.iter().map(|f| f.name.as_deref()).collect();
    assert_eq!(names, [Some("Ålesund"), Some("Port Lune"), None]);
    let at: Vec<[f64; 2]> = places.features.iter().map(|f| f.parts[0][0]).collect();
    assert!(close_all(&at, &[[-0.2, 0.5], [0.5, 0.25], [0.9, -0.9]]));
    assert!(close_bbox(places.features[2].bbox, [0.9, -0.9, 0.9, -0.9]));

    assert!(tier.layer("lakes").expect("lakes").features.is_empty());
    assert_eq!(tier.vertex_count(), 5 + 5 + 2 + 3 + 3);
}

#[test]
fn every_truncation_of_the_sample_is_refused() {
    for len in 0..SAMPLE.len() {
        assert!(
            read(&SAMPLE[..len]).is_err(),
            "a prefix of {len} bytes was read"
        );
    }
    assert_eq!(read(&[]), Err(ReadError::Truncated));
    assert_eq!(read(&SAMPLE[..4]), Err(ReadError::Truncated));
}

#[test]
fn a_damaged_sample_is_refused_or_read_but_never_panics() {
    let mut refused = 0;
    for i in 0..SAMPLE.len() {
        for bit in 0..8 {
            let mut d = SAMPLE.to_vec();
            d[i] ^= 1 << bit;
            match load(&d) {
                Ok(_) => {}
                Err(_) => refused += 1,
            }
        }
    }
    assert!(refused > 0);

    let mut d = SAMPLE.to_vec();
    d[0] = b'G';
    assert_eq!(read(&d), Err(ReadError::BadMagic));
    for v in [0, 2] {
        let mut d = SAMPLE.to_vec();
        d[4] = v;
        assert_eq!(read(&d), Err(ReadError::Version(v)));
    }
    let mut d = SAMPLE.to_vec();
    d.extend_from_slice(b"\0");
    assert_eq!(read(&d), Err(ReadError::TrailingBytes));
}

#[test]
fn a_bad_reference_names_its_table() {
    // The last byte is the lakes layer's feature count (0), after its
    // column's name and type. Changing the column's name to string 11, one
    // past the table, is refused.
    let mut d = SAMPLE.to_vec();
    let n = d.len();
    assert_eq!(
        &d[n - 3..],
        &[1, 0, 0],
        "lakes: column name, type, features"
    );
    d[n - 3] = 11;
    assert_eq!(read(&d), Err(ReadError::BadReference(Reference::String)));
}
