//! A test-only encoder of RBT1 version 1, the layout in `rbt.rs`, and the
//! hand-made sample tier committed as `tests/data/basemap/sample-v1.rbt`.
//!
//! This is not the converter from TopoJSON; that goes with the tier build
//! pipeline (#47). It writes a [`Topology`] exactly as it is, so the tests can
//! check `read(encode(t)) == t` and build damaged files on purpose.

use super::model::Kind;
use super::rbt::{Column, ColumnType, Geometry, MAGIC, TopoLayer, Topology, VERSION};
use super::varint::{put_i, put_u, zigzag};

/// Encodes a topology by layout version 1.
pub(crate) fn encode(t: &Topology) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(MAGIC);
    out.push(VERSION);
    out.extend_from_slice(&t.grid.to_le_bytes());

    put_u(&mut out, t.strings.len() as u64);
    for s in &t.strings {
        put_u(&mut out, s.len() as u64);
        out.extend_from_slice(s.as_bytes());
    }

    let arc_count = t.starts.len().saturating_sub(1);
    put_u(&mut out, arc_count as u64);
    let (mut x, mut y) = (0i64, 0i64);
    for w in t.starts.windows(2) {
        let arc = &t.points[w[0] as usize..w[1] as usize];
        put_u(&mut out, arc.len() as u64);
        for p in arc {
            put_i(&mut out, i64::from(p[0]) - x);
            put_i(&mut out, i64::from(p[1]) - y);
            (x, y) = (i64::from(p[0]), i64::from(p[1]));
        }
    }

    put_u(&mut out, t.layers.len() as u64);
    for l in &t.layers {
        put_u(&mut out, u64::from(l.name));
        out.push(match l.kind {
            Kind::Point => 0,
            Kind::Line => 1,
            Kind::Polygon => 2,
        });
        put_u(&mut out, l.columns.len() as u64);
        for c in &l.columns {
            put_u(&mut out, u64::from(c.name));
            out.push(c.ty as u8);
        }
        put_u(&mut out, l.geometries.len() as u64);
        let mut prev = 0i64;
        let mut refs = |out: &mut Vec<u8>, list: &[i64]| {
            put_u(out, list.len() as u64);
            for &r in list {
                put_i(out, r.wrapping_sub(prev));
                prev = r;
            }
        };
        let (mut px, mut py) = (0i64, 0i64);
        for g in &l.geometries {
            match g {
                Geometry::Points(pts) => {
                    put_u(&mut out, pts.len() as u64);
                    for p in pts {
                        put_i(&mut out, i64::from(p[0]) - px);
                        put_i(&mut out, i64::from(p[1]) - py);
                        (px, py) = (i64::from(p[0]), i64::from(p[1]));
                    }
                }
                Geometry::Lines(parts) => {
                    put_u(&mut out, parts.len() as u64);
                    for part in parts {
                        refs(&mut out, part);
                    }
                }
                Geometry::Polygons(polys) => {
                    put_u(&mut out, polys.len() as u64);
                    for rings in polys {
                        put_u(&mut out, rings.len() as u64);
                        for ring in rings {
                            refs(&mut out, ring);
                        }
                    }
                }
            }
        }
        for c in &l.columns {
            for &v in &c.values {
                put_u(&mut out, v);
            }
        }
    }
    out
}

/// The stored value of a string column: the string's index + 1.
pub(crate) fn str_value(index: u32) -> u64 {
    u64::from(index) + 1
}

/// The stored value of an integer column.
pub(crate) fn int_value(v: i64) -> u64 {
    zigzag(v) + 1
}

/// The stored value of a tenths column, from the number of tenths.
pub(crate) fn tenths_value(tenths: i64) -> u64 {
    zigzag(tenths) + 1
}

/// A null in any column.
pub(crate) const NULL: u64 = 0;

/// Grid units of a longitude and latitude on the sample's grid of 0.001
/// degrees.
fn at(lon_thousandths: i32, lat_thousandths: i32) -> [i32; 2] {
    [180_000 + lon_thousandths, 90_000 + lat_thousandths]
}

/// The hand-made sample tier. Grid 0.001 degrees.
///
/// - `countries` (polygons): Westland, the square from 1° W to 0°, 0° to
///   1° N, and Østmark, the square east of it. Arc 0 is their shared border
///   on the meridian: Westland uses it forwards, Østmark backwards. Columns
///   `name` (string), `pop` (integer, null for Østmark) and `mz` (tenths:
///   1.7 and 0).
/// - `rivers` (lines): one feature of two parts, arcs 3 and 4; `name` null,
///   `mz` 2.5.
/// - `places` (points): three, named Ålesund, Port Lune and null, with
///   populations 100, 2,500,000 and null.
/// - `lakes` (polygons): a `name` column and no features.
pub(crate) fn sample() -> Topology {
    let strings = [
        "countries",
        "name",
        "pop",
        "mz",
        "rivers",
        "places",
        "lakes",
        "Westland",
        "Østmark",
        "Ålesund",
        "Port Lune",
    ];
    let arcs: [&[[i32; 2]]; 5] = [
        // 0: the shared border, south to north on the meridian.
        &[at(0, 0), at(0, 1000)],
        // 1: the rest of Westland, from the border's north end round to its
        // south end.
        &[at(0, 1000), at(-1000, 1000), at(-1000, 0), at(0, 0)],
        // 2: the rest of Østmark, from the border's south end round to its
        // north end.
        &[at(0, 0), at(1000, 0), at(1000, 1000), at(0, 1000)],
        // 3 and 4: the two parts of the river.
        &[at(-500, -1000), at(-400, -500)],
        &[at(500, -1000), at(600, -800), at(700, -600)],
    ];
    let mut points = Vec::new();
    let mut starts = vec![0u32];
    for a in arcs {
        points.extend_from_slice(a);
        starts.push(points.len() as u32);
    }
    let col = |name: u32, ty: ColumnType, values: Vec<u64>| Column { name, ty, values };
    Topology {
        grid: 0.001,
        strings: strings.iter().map(|s| (*s).to_owned()).collect(),
        points,
        starts,
        layers: vec![
            TopoLayer {
                name: 0,
                kind: Kind::Polygon,
                columns: vec![
                    col(1, ColumnType::Str, vec![str_value(7), str_value(8)]),
                    col(2, ColumnType::Int, vec![int_value(1200), NULL]),
                    col(
                        3,
                        ColumnType::Tenths,
                        vec![tenths_value(17), tenths_value(0)],
                    ),
                ],
                geometries: vec![
                    Geometry::Polygons(vec![vec![vec![0, 1]]]),
                    Geometry::Polygons(vec![vec![vec![2, !0]]]),
                ],
            },
            TopoLayer {
                name: 4,
                kind: Kind::Line,
                columns: vec![
                    col(1, ColumnType::Str, vec![NULL]),
                    col(3, ColumnType::Tenths, vec![tenths_value(25)]),
                ],
                geometries: vec![Geometry::Lines(vec![vec![3], vec![4]])],
            },
            TopoLayer {
                name: 5,
                kind: Kind::Point,
                columns: vec![
                    col(1, ColumnType::Str, vec![str_value(9), str_value(10), NULL]),
                    col(
                        2,
                        ColumnType::Int,
                        vec![int_value(100), int_value(2_500_000), NULL],
                    ),
                ],
                geometries: vec![
                    Geometry::Points(vec![at(-200, 500)]),
                    Geometry::Points(vec![at(500, 250)]),
                    Geometry::Points(vec![at(900, -900)]),
                ],
            },
            TopoLayer {
                name: 6,
                kind: Kind::Polygon,
                columns: vec![col(1, ColumnType::Str, vec![])],
                geometries: vec![],
            },
        ],
    }
}
