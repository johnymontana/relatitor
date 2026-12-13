//! Border lines from polygon layers, each drawn once.
//!
//! Neighbouring countries share their border as one arc of the tier's
//! topology (ADR-0055). Stroking every country's rings would draw each border
//! twice, and with a translucent border colour the shared borders would come
//! out darker than the coasts. So the admin 0 and admin 2 lines are built from
//! the arcs the layer's polygons use, each arc once, with the `min_zoom` of
//! the first feature to show it. The seams Natural Earth cut along (the
//! antimeridian, the south pole) are left out ([`super::cull::split_at_seams`]).

use std::collections::HashMap;

use super::cull::split_at_seams;
use super::model::{Tier, bbox_of};
use super::rbt::{ColumnType, Geometry, ReadError, Topology, Value, read};

/// One border line: a run of points in degrees.
#[derive(Debug, Clone, PartialEq)]
pub struct Outline {
    pub points: Vec<[f64; 2]>,
    /// `[min lon, min lat, max lon, max lat]`.
    pub bbox: [f64; 4],
    /// The smallest `min_zoom` of the features that share the line.
    pub min_zoom: f32,
}

/// The lines of the polygon layer `layer`: every arc its features use, once,
/// split at the seams. Empty when the tier has no such layer.
pub fn outlines(topology: &Topology, layer: &str) -> Vec<Outline> {
    let Some(l) = topology
        .layers
        .iter()
        .find(|l| topology.string(l.name) == Some(layer))
    else {
        return Vec::new();
    };
    let zooms = topology
        .column(l, "mz")
        .filter(|c| c.ty == ColumnType::Tenths);
    // Arc index to the smallest min_zoom of the features that use it, in the
    // order the arcs are first met.
    let mut order: Vec<usize> = Vec::new();
    let mut zoom_of: HashMap<usize, f32> = HashMap::new();
    for (i, g) in l.geometries.iter().enumerate() {
        let Geometry::Polygons(polygons) = g else {
            continue;
        };
        let min_zoom = match zooms.and_then(|c| topology.value(c, i)) {
            Some(Value::Tenths(z)) => z as f32,
            _ => 0.,
        };
        for &r in polygons.iter().flatten().flatten() {
            let arc = if r >= 0 { r } else { !r };
            let Ok(arc) = usize::try_from(arc) else {
                continue;
            };
            zoom_of
                .entry(arc)
                .and_modify(|z| *z = z.min(min_zoom))
                .or_insert_with(|| {
                    order.push(arc);
                    min_zoom
                });
        }
    }
    let mut out = Vec::new();
    for arc in order {
        let Some(points) = topology.arc(arc) else {
            continue;
        };
        let degrees: Vec<[f64; 2]> = points.iter().map(|&p| topology.lon_lat(p)).collect();
        let min_zoom = zoom_of[&arc];
        for run in split_at_seams(&degrees) {
            out.push(Outline {
                bbox: bbox_of(std::slice::from_ref(&run)),
                points: run,
                min_zoom,
            });
        }
    }
    out
}

/// A tier decoded for drawing: its plain features and the border lines of
/// its countries (admin 0) and counties (admin 2).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DrawTier {
    pub tier: Tier,
    pub admin0: Vec<Outline>,
    pub admin2: Vec<Outline>,
}

/// Decodes a tier file for drawing.
pub fn decode(bytes: &[u8]) -> Result<DrawTier, ReadError> {
    let topology = read(bytes)?;
    Ok(DrawTier {
        tier: topology.to_tier()?,
        admin0: outlines(&topology, "countries"),
        admin2: outlines(&topology, "admin2"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::basemap::Kind;
    use crate::basemap::rbt::{Column, TopoLayer};

    /// Two squares sharing an edge (arc 0), the right one reaching the
    /// antimeridian, plus a line layer.
    fn topology() -> Topology {
        // Grid of one degree; x = lon + 180, y = lat + 90.
        let p = |lon: i32, lat: i32| [lon + 180, lat + 90];
        let arcs: Vec<Vec<[i32; 2]>> = vec![
            // 0: the shared edge, lon 170, lat 0 to 10.
            vec![p(170, 0), p(170, 10)],
            // 1: the left square's other three sides.
            vec![p(170, 10), p(160, 10), p(160, 0), p(170, 0)],
            // 2: the right square: top, down the antimeridian, bottom.
            vec![p(170, 10), p(180, 10), p(180, 0), p(170, 0)],
        ];
        let mut points = Vec::new();
        let mut starts = vec![0];
        for a in &arcs {
            points.extend_from_slice(a);
            starts.push(points.len() as u32);
        }
        Topology {
            grid: 1.,
            strings: vec!["countries".into(), "mz".into()],
            points,
            starts,
            layers: vec![TopoLayer {
                name: 0,
                kind: Kind::Polygon,
                columns: vec![Column {
                    name: 1,
                    ty: ColumnType::Tenths,
                    // Zigzag tenths plus one: 3.0 is 30, zigzag 60, stored 61;
                    // 1.0 is 10, zigzag 20, stored 21.
                    values: vec![61, 21],
                }],
                geometries: vec![
                    Geometry::Polygons(vec![vec![vec![0, 1]]]),
                    Geometry::Polygons(vec![vec![vec![2, !0]]]),
                ],
            }],
        }
    }

    #[test]
    fn a_shared_border_is_one_line() {
        let t = topology();
        let lines = outlines(&t, "countries");
        // Arc 0 once, arc 1, and arc 2 split where it runs down the
        // antimeridian.
        assert_eq!(lines.len(), 4, "{lines:?}");
        assert_eq!(lines[0].points, vec![[170., 0.], [170., 10.]]);
        // The shared border shows with the earlier of its two features.
        assert_eq!(lines[0].min_zoom, 1.);
        assert_eq!(lines[1].min_zoom, 3.);
        assert_eq!(lines[2].points, vec![[170., 10.], [180., 10.]]);
        assert_eq!(lines[3].points, vec![[180., 0.], [170., 0.]]);
        assert_eq!(lines[3].bbox, [170., 0., 180., 0.]);
        assert!(outlines(&t, "admin2").is_empty());
    }
}
