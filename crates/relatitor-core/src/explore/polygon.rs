//! The map draws straight segments in Web Mercator. Test that same ring,
//! unwrapping adjacent longitudes onto one copy of the world, including a
//! polygon straddling 180°. A point on an edge belongs to the polygon.

use super::filter::{self, FilterError};
use crate::basemap::projection::{GeoBox, LonLat, project, wrap_lon};

type Vertex = (f64, f64);

#[derive(Debug, Clone, PartialEq)]
pub struct Ring {
    vertices: Vec<Vertex>,
    pub(super) bounds: GeoBox,
    middle: f64,
}

fn height(lon: f64, lat: f64) -> f64 {
    project(LonLat::new(lon, lat)).y * 360.
}

fn orient(a: Vertex, b: Vertex, c: Vertex) -> i8 {
    let u = (b.0 - a.0) * (c.1 - a.1);
    let v = (b.1 - a.1) * (c.0 - a.0);
    let tolerance = 16. * f64::EPSILON * (u.abs() + v.abs());
    if (u - v).abs() <= tolerance {
        0
    } else if u > v {
        1
    } else {
        -1
    }
}

fn between(a: Vertex, b: Vertex, p: Vertex) -> bool {
    (a.0.min(b.0)..=a.0.max(b.0)).contains(&p.0) && (a.1.min(b.1)..=a.1.max(b.1)).contains(&p.1)
}

fn intersects(a: Vertex, b: Vertex, c: Vertex, d: Vertex) -> bool {
    let (p, q, r, s) = (
        orient(a, b, c),
        orient(a, b, d),
        orient(c, d, a),
        orient(c, d, b),
    );
    (p * q < 0 && r * s < 0)
        || (p == 0 && between(a, b, c))
        || (q == 0 && between(a, b, d))
        || (r == 0 && between(c, d, a))
        || (s == 0 && between(c, d, b))
}

impl Ring {
    pub fn new(input: &[(f64, f64)]) -> Result<Self, FilterError> {
        let mut vertices = Vec::with_capacity(input.len());
        let (mut west, mut east, mut south, mut north) =
            (f64::INFINITY, f64::NEG_INFINITY, 90_f64, -90_f64);
        let mut anchor = input.first().ok_or(FilterError::EmptyPolygon)?.0;
        for &(lon, lat) in input {
            filter::check_point(lon, lat)?;
            let lon = adjacent(lon, anchor);
            west = west.min(lon);
            east = east.max(lon);
            south = south.min(lat);
            north = north.max(lat);
            vertices.push((lon, height(lon, lat)));
            anchor = lon;
        }
        if vertices.first() == vertices.last() {
            vertices.pop();
        }
        let n = vertices.len();
        if n < 3 {
            return Err(FilterError::EmptyPolygon);
        }
        if east - west >= 360. || (vertices[0].0 - vertices[n - 1].0).abs() > 180. {
            return Err(FilterError::WrappedPolygon);
        }
        for i in 0..n {
            let (a, b, c) = (vertices[i], vertices[(i + 1) % n], vertices[(i + 2) % n]);
            // Consecutive edges can touch only at their common endpoint.
            if a == b || (orient(a, b, c) == 0 && (between(a, b, c) || between(b, c, a))) {
                return Err(FilterError::SelfIntersection);
            }
            for j in i + 2..n {
                if i == 0 && j == n - 1 {
                    continue;
                }
                if intersects(a, b, vertices[j], vertices[(j + 1) % n]) {
                    return Err(FilterError::SelfIntersection);
                }
            }
        }
        let wrap = |lon: f64| {
            if (-180. ..180.).contains(&lon) {
                lon
            } else {
                wrap_lon(lon)
            }
        };
        let mut bounds = GeoBox::new(wrap(west), south, wrap(east), north);
        if bounds.east == -180. && east > west {
            bounds.east = 180.;
        }
        Ok(Self {
            vertices,
            bounds,
            middle: (west + east) * 0.5,
        })
    }

    pub fn contains(&self, point: LonLat) -> bool {
        let p = (
            adjacent(point.lon, self.middle),
            height(point.lon, point.lat),
        );
        let mut a = self.vertices[self.vertices.len() - 1];
        let mut inside = false;
        for &b in &self.vertices {
            let direction = orient(a, b, p);
            if direction == 0 && between(a, b, p) {
                return true;
            }
            if (a.1 > p.1) != (b.1 > p.1) && (direction > 0) == (b.1 > a.1) {
                inside = !inside;
            }
            a = b;
        }
        inside
    }
}

fn adjacent(lon: f64, anchor: f64) -> f64 {
    // Keep the original precision when the point is already on this copy.
    lon - ((lon - anchor + 180.) / 360.).floor() * 360.
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concave_ring_matches_the_union_of_rectangles_including_edges() {
        let ring = Ring::new(&[
            (0., 0.),
            (6., 0.),
            (6., 6.),
            (4., 6.),
            (4., 2.),
            (2., 2.),
            (2., 6.),
            (0., 6.),
        ])
        .unwrap();
        for i in -5..=65 {
            for j in -5..=65 {
                let point = LonLat::new(f64::from(i) / 10., f64::from(j) / 10.);
                let expected = (0..=60).contains(&i)
                    && (0..=60).contains(&j)
                    && (j <= 20 || !(21..40).contains(&i));
                assert_eq!(ring.contains(point), expected, "{point:?}");
            }
        }
    }

    #[test]
    fn refuses_crossings_touches_and_folded_edges() {
        for vertices in [
            vec![(0., 0.), (3., 3.), (0., 3.), (3., 0.)],
            vec![(0., 0.), (3., 0.), (3., 3.), (1., 0.), (0., 3.)],
            vec![(0., 0.), (3., 0.), (1., 0.), (0., 3.)],
            vec![(0., 0.), (3., 0.), (3., 0.), (0., 3.)],
        ] {
            assert_eq!(Ring::new(&vertices), Err(FilterError::SelfIntersection));
        }
    }

    #[test]
    fn ring_at_the_seam_uses_the_short_arc() {
        let ring =
            Ring::new(&[(175., 0.), (-175., 0.), (-175., 5.), (175., 5.), (175., 0.)]).unwrap();
        assert!(ring.bounds.crosses_antimeridian());
        assert!(ring.contains(LonLat::new(-177., 3.)));
        assert!(ring.contains(LonLat::new(177., 3.)));
        assert!(!ring.contains(LonLat::new(0., 3.)));
    }
}
