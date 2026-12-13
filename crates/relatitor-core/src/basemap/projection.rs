//! Web Mercator, the projection of the basemap at every zoom (ADR-0022).
//!
//! A longitude and latitude ([`LonLat`], in degrees) projects to a
//! [`WorldPoint`]: the whole world as a unit square, x from 0 at 180° west to 1
//! at 180° east, y from 0 at the top ([`MAX_LATITUDE`] north) to 1 at the
//! bottom. Latitudes beyond [`MAX_LATITUDE`] clamp to it, so the poles project
//! to the top and bottom edges. Longitudes are not wrapped: 190° projects past
//! the right edge, which keeps a line that crosses the antimeridian continuous.
//! The viewport ([`super::viewport`]) turns world points into pixels.

use std::f64::consts::PI;

/// The latitude, in degrees, at which Web Mercator makes the world square:
/// `atan(sinh(π))`.
pub const MAX_LATITUDE: f64 = 85.051_128_779_806_59;

/// The mean radius of the Earth in metres (IUGG), for search circles.
pub const EARTH_RADIUS_M: f64 = 6_371_008.8;

/// A position on the Earth in degrees: longitude east and latitude north.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LonLat {
    pub lon: f64,
    pub lat: f64,
}

impl LonLat {
    pub const fn new(lon: f64, lat: f64) -> Self {
        Self { lon, lat }
    }
}

/// A point on the projected world, which is the unit square: x east from 0 at
/// 180° west, y south from 0 at [`MAX_LATITUDE`] north.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldPoint {
    pub x: f64,
    pub y: f64,
}

impl WorldPoint {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

/// Projects `p` to the world square. The latitude is clamped to
/// ±[`MAX_LATITUDE`]; the longitude is not wrapped.
pub fn project(p: LonLat) -> WorldPoint {
    let lat = p.lat.clamp(-MAX_LATITUDE, MAX_LATITUDE).to_radians();
    let x = (p.lon + 180.) / 360.;
    let y = (1. - (PI / 4. + lat / 2.).tan().ln() / PI) / 2.;
    WorldPoint { x, y }
}

/// The inverse of [`project`]. An x outside 0..1 gives a longitude outside
/// -180..180; the caller wraps it if it needs to.
pub fn unproject(w: WorldPoint) -> LonLat {
    let lon = w.x * 360. - 180.;
    let lat = (PI * (1. - 2. * w.y)).sinh().atan().to_degrees();
    LonLat { lon, lat }
}

/// Wraps a longitude into -180..180 (180 itself becomes -180). A longitude
/// already in range comes back unchanged, to the bit.
pub fn wrap_lon(lon: f64) -> f64 {
    if (-180. ..180.).contains(&lon) {
        lon
    } else {
        (lon + 180.).rem_euclid(360.) - 180.
    }
}

/// A box of longitudes and latitudes, in degrees. When `west` is greater than
/// `east` the box crosses the antimeridian: it runs east from `west` past 180°
/// to `east`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GeoBox {
    pub west: f64,
    pub south: f64,
    pub east: f64,
    pub north: f64,
}

impl GeoBox {
    /// The whole Web Mercator world.
    pub const WORLD: GeoBox = GeoBox {
        west: -180.,
        south: -MAX_LATITUDE,
        east: 180.,
        north: MAX_LATITUDE,
    };

    pub const fn new(west: f64, south: f64, east: f64, north: f64) -> Self {
        Self {
            west,
            south,
            east,
            north,
        }
    }

    /// Whether the box crosses the antimeridian (its west edge is east of its
    /// east edge).
    pub fn crosses_antimeridian(&self) -> bool {
        self.west > self.east
    }

    /// The box's width in degrees of longitude, counted east from `west`.
    pub fn width_degrees(&self) -> f64 {
        if self.crosses_antimeridian() {
            self.east + 360. - self.west
        } else {
            self.east - self.west
        }
    }

    /// Whether `p` is inside the box or on its edge. The longitude is wrapped
    /// first.
    pub fn contains(&self, p: LonLat) -> bool {
        if p.lat < self.south || p.lat > self.north {
            return false;
        }
        if self.width_degrees() >= 360. {
            return true;
        }
        let lon = wrap_lon(p.lon);
        let (west, east) = (wrap_lon(self.west), wrap_lon(self.east));
        // 180 wraps to -180; keep an east edge on the antimeridian at 180.
        let east = if east == -180. && self.east > 0. {
            180.
        } else {
            east
        };
        if west <= east {
            (west..=east).contains(&lon)
        } else {
            lon >= west || lon <= east
        }
    }

    /// The smallest box around `points`, the short way round: when the points
    /// sit on both sides of the antimeridian and the gap across it is the
    /// widest, the box crosses it. `None` for no points.
    pub fn around(points: impl IntoIterator<Item = LonLat>) -> Option<GeoBox> {
        let mut lons = Vec::new();
        let (mut south, mut north) = (f64::INFINITY, f64::NEG_INFINITY);
        for p in points {
            if !p.lon.is_finite() || !p.lat.is_finite() {
                continue;
            }
            lons.push(wrap_lon(p.lon));
            south = south.min(p.lat);
            north = north.max(p.lat);
        }
        if lons.is_empty() {
            return None;
        }
        lons.sort_by(f64::total_cmp);
        // The widest gap between neighbouring longitudes, the gap across the
        // antimeridian included, is the part of the world left out.
        let first = lons[0];
        let last = lons[lons.len() - 1];
        let mut gap = first + 360. - last;
        let (mut west, mut east) = (first, last);
        for pair in lons.windows(2) {
            let between = pair[1] - pair[0];
            if between > gap {
                gap = between;
                west = pair[1];
                east = pair[0];
            }
        }
        Some(GeoBox {
            west,
            south,
            east,
            north,
        })
    }
}

/// The ring of a circle of `metres` around `centre` on the sphere, as
/// `segments` points (at least 3), the first due north and going clockwise.
/// Longitudes stay near the centre's and are not wrapped, so a circle across
/// the antimeridian stays in one piece. A radius past the pole is drawn as far
/// as the projection allows; latitudes are clamped to ±90.
pub fn circle_ring(centre: LonLat, metres: f64, segments: usize) -> Vec<LonLat> {
    let segments = segments.max(3);
    let distance = (metres.max(0.) / EARTH_RADIUS_M).min(PI);
    let (lat1, lon1) = (centre.lat.to_radians(), centre.lon.to_radians());
    (0..segments)
        .map(|i| {
            let bearing = 2. * PI * i as f64 / segments as f64;
            let lat2 = (lat1.sin() * distance.cos() + lat1.cos() * distance.sin() * bearing.cos())
                .clamp(-1., 1.)
                .asin();
            let lon2 = lon1
                + (bearing.sin() * distance.sin() * lat1.cos())
                    .atan2(distance.cos() - lat1.sin() * lat2.sin());
            LonLat {
                lon: lon2.to_degrees(),
                lat: lat2.to_degrees().clamp(-90., 90.),
            }
        })
        .collect()
}

/// The great-circle distance between two points in metres (haversine).
pub fn distance_m(a: LonLat, b: LonLat) -> f64 {
    let (lat1, lat2) = (a.lat.to_radians(), b.lat.to_radians());
    let dlat = lat2 - lat1;
    let dlon = (b.lon - a.lon).to_radians();
    let h = (dlat / 2.).sin().powi(2) + lat1.cos() * lat2.cos() * (dlon / 2.).sin().powi(2);
    2. * EARTH_RADIUS_M * h.sqrt().min(1.).asin()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, eps: f64) -> bool {
        (a - b).abs() <= eps
    }

    #[test]
    fn the_origin_projects_to_the_middle() {
        let w = project(LonLat::new(0., 0.));
        assert!(close(w.x, 0.5, 1e-15) && close(w.y, 0.5, 1e-15), "{w:?}");
    }

    #[test]
    fn the_corners_of_the_world_are_the_corners_of_the_square() {
        let nw = project(LonLat::new(-180., MAX_LATITUDE));
        let se = project(LonLat::new(180., -MAX_LATITUDE));
        assert!(close(nw.x, 0., 1e-12) && close(nw.y, 0., 1e-12), "{nw:?}");
        assert!(close(se.x, 1., 1e-12) && close(se.y, 1., 1e-12), "{se:?}");
    }

    #[test]
    fn the_poles_clamp_to_the_edges() {
        assert_eq!(
            project(LonLat::new(10., 90.)),
            project(LonLat::new(10., MAX_LATITUDE))
        );
        assert_eq!(
            project(LonLat::new(10., -90.)),
            project(LonLat::new(10., -MAX_LATITUDE))
        );
        assert!(project(LonLat::new(0., 90.)).y.abs() < 1e-12);
        assert!(close(project(LonLat::new(0., -90.)).y, 1., 1e-12));
    }

    #[test]
    fn project_and_unproject_round_trip() {
        for lon in [-180., -123.4, -1., 0., 0.5, 45., 179.99] {
            for lat in [-85., -60., -12.5, 0., 0.001, 33.3, 51.5, 85.] {
                let back = unproject(project(LonLat::new(lon, lat)));
                assert!(
                    close(back.lon, lon, 1e-9) && close(back.lat, lat, 1e-9),
                    "{lon},{lat} -> {back:?}"
                );
            }
        }
    }

    #[test]
    fn longitudes_are_not_wrapped_by_projection() {
        assert!(close(project(LonLat::new(190., 0.)).x, 370. / 360., 1e-12));
        assert!(close(wrap_lon(190.), -170., 1e-12));
        assert!(close(wrap_lon(-190.), 170., 1e-12));
        assert_eq!(wrap_lon(180.), -180.);
    }

    #[test]
    fn a_box_with_west_east_of_east_crosses_the_antimeridian() {
        let fiji = GeoBox::new(170., -20., -170., -10.);
        assert!(fiji.crosses_antimeridian());
        assert!(close(fiji.width_degrees(), 20., 1e-12));
        assert!(fiji.contains(LonLat::new(179., -15.)));
        assert!(fiji.contains(LonLat::new(-175., -15.)));
        assert!(!fiji.contains(LonLat::new(0., -15.)));
        let iberia = GeoBox::new(-10., 36., 4., 44.);
        assert!(!iberia.crosses_antimeridian());
        assert!(iberia.contains(LonLat::new(-3.7, 40.4)));
        assert!(!iberia.contains(LonLat::new(-3.7, 50.)));
        assert!(GeoBox::WORLD.contains(LonLat::new(180., 0.)));
    }

    #[test]
    fn the_box_around_points_takes_the_short_way() {
        let europe = GeoBox::around([LonLat::new(-3.7, 40.4), LonLat::new(13.4, 52.5)]).unwrap();
        assert_eq!(europe, GeoBox::new(-3.7, 40.4, 13.4, 52.5));
        let pacific = GeoBox::around([
            LonLat::new(178., -18.),
            LonLat::new(-179., -16.),
            LonLat::new(-178., -17.),
        ])
        .unwrap();
        assert!(pacific.crosses_antimeridian(), "{pacific:?}");
        assert_eq!((pacific.west, pacific.east), (178., -178.));
        assert!(GeoBox::around([]).is_none());
    }

    #[test]
    fn a_circle_ring_is_the_radius_from_its_centre() {
        let centre = LonLat::new(-3.7, 40.4);
        let ring = circle_ring(centre, 50_000., 48);
        assert_eq!(ring.len(), 48);
        for p in &ring {
            assert!(close(distance_m(centre, *p), 50_000., 1e-3), "{p:?}");
        }
        // The first point is due north.
        assert!(close(ring[0].lon, centre.lon, 1e-9) && ring[0].lat > centre.lat);
        // A circle on the antimeridian stays in one piece.
        let across = circle_ring(LonLat::new(179.9, 0.), 100_000., 16);
        assert!(
            across.iter().all(|p| (p.lon - 179.9).abs() < 2.),
            "{across:?}"
        );
        assert_eq!(circle_ring(centre, 1., 1).len(), 3);
    }
}
