//! Search areas drawn on the map (issue #50, ADR-0023), with no UI.
//!
//! A [`Shape`] is what the Map lens's Box and Circle tools draw: a box of
//! longitudes and latitudes, or a centre and a radius in metres. It becomes
//! the shared filter's area through [`area_filter`], and the filter compiler
//! writes the statement (`point.withinBBox` for a box, `point.distance` for a
//! circle); the app never builds Cypher. [`shape_of`] goes the other way, so
//! the lens draws an area set anywhere.
//!
//! The geometry of drawing is here too, so it is tested on every platform:
//! the box a drag makes ([`box_from_drag`], [`box_from_corners`]), the circle
//! ([`circle_from`]), the handles of a shape on screen ([`handles`]), which
//! one the pointer is on ([`hit_handle`]) and what dragging it does
//! ([`drag_handle`]).
//!
//! Longitudes. The map shows copies of the world side by side, so a drag can
//! pass over the antimeridian. A box that does keeps its west edge east of its
//! east edge ([`GeoBox::crosses_antimeridian`]), and the compiler splits it in
//! two. A box is never wider than the world: a drag across a whole world or
//! more gives the full width, -180 to 180.

use super::filter::{self, AreaFilter};
use super::polygon::Ring;
use crate::basemap::projection::{GeoBox, LonLat, circle_ring, distance_m, wrap_lon};
use crate::basemap::viewport::{ScreenPoint, Viewport};

/// How far from a handle, in logical pixels, the pointer still takes it.
pub const HANDLE_SLOP: f64 = 6.0;
/// The side of a handle's square, in logical pixels.
pub const HANDLE_SIZE: f64 = 7.0;

/// A search area as drawn on the map.
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    /// The points inside a box; it may cross the antimeridian.
    Box(GeoBox),
    /// The points within `metres` of `centre`.
    Circle {
        centre: LonLat,
        metres: f64,
    },
    Polygon(Vec<LonLat>),
}

/// The active map tool for drawing or entering a search area.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MapTool {
    /// Pans; a click selects. The area's corner, edge and radius handles
    /// still resize it.
    #[default]
    Select,
    /// Draws a box from corner to corner.
    Box,
    /// Draws a circle from its centre.
    Circle,
    Polygon,
}

impl MapTool {
    /// Parse comma-separated WGS-84 coordinates in longitude, latitude order.
    /// Validate before replacing an existing filter. West greater than east
    /// specifies a box across the antimeridian, just like a drag across it.
    pub fn coordinates(self, text: &str) -> Result<Shape, String> {
        let values = text
            .split(',')
            .map(|n| n.trim().parse::<f64>())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| "Enter numbers separated by commas.")?;
        match (self, values.as_slice()) {
            (Self::Box, &[west, south, east, north]) => {
                filter::check_box(west, south, east, north)
                    .map_err(|_| "Check the coordinates. South cannot exceed north.")?;
                Ok(Shape::Box(GeoBox::new(west, south, east, north)))
            }
            (Self::Circle, &[lon, lat, metres]) => {
                filter::check_radius(lon, lat, metres).map_err(
                    |_| "Check the coordinates and enter a nonnegative radius in metres.",
                )?;
                Ok(Shape::Circle {
                    centre: LonLat::new(lon, lat),
                    metres,
                })
            }
            (Self::Polygon, pairs) if pairs.len().is_multiple_of(2) => {
                let ring: Vec<_> = pairs
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&[lon, lat]| (lon, lat))
                    .collect();
                Ring::new(&ring).map_err(|why| format!("Cannot apply this area because {why}."))?;
                Ok(Shape::Polygon(
                    ring.into_iter().map(|(x, y)| LonLat::new(x, y)).collect(),
                ))
            }
            (Self::Box, _) => Err("Enter west, south, east and north.".into()),
            (Self::Circle, _) => Err("Enter longitude, latitude and radius in metres.".into()),
            (Self::Polygon, _) => Err("Enter a longitude and latitude for each vertex.".into()),
            (Self::Select, _) => Err("Choose Box, Circle or Polygon.".into()),
        }
    }
}

/// A handle of a shape on the map.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Handle {
    /// A box's corner: 0 north-west, 1 north-east, 2 south-east, 3
    /// south-west.
    Corner(u8),
    /// The middle of a box's edge: 0 north, 1 east, 2 south, 3 west.
    Edge(u8),
    /// The shape's middle: dragging it moves the shape.
    Move,
    /// A circle's edge, due east of its centre: dragging it sets the radius.
    Radius,
    Vertex(usize),
}

/// The box between two corners of a drag, in longitudes from -180 to 180
/// (others are wrapped). `crossed` says the drag passed over the antimeridian, so the box
/// runs the other way round: from the larger longitude east past 180° to the
/// smaller. Latitudes are clamped to ±90 and put in order.
pub fn box_from_corners(a: LonLat, b: LonLat, crossed: bool) -> GeoBox {
    let (lo, hi) = order(in_range(a.lon), in_range(b.lon));
    let (south, north) = order(clamp_lat(a.lat), clamp_lat(b.lat));
    if crossed {
        GeoBox::new(hi, south, lo, north)
    } else {
        GeoBox::new(lo, south, hi, north)
    }
}

/// The box a drag from `from` to `to` makes, the longitudes as the map gives
/// them before wrapping (a point on the copy of the world to the east of the
/// middle one has a longitude past 180). A drag across a whole world or more
/// gives the full width.
pub fn box_from_drag(from: LonLat, to: LonLat) -> GeoBox {
    let (west, east) = order(from.lon, to.lon);
    let (south, north) = order(clamp_lat(from.lat), clamp_lat(to.lat));
    normal_box(west, south, east, north)
}

/// The circle a drag from `centre` to `edge` makes: the radius is the
/// distance between them on the sphere, in metres.
pub fn circle_from(centre: LonLat, edge: LonLat) -> Shape {
    let centre = LonLat::new(wrap_lon(centre.lon), clamp_lat(centre.lat));
    Shape::Circle {
        centre,
        metres: distance_m(centre, edge),
    }
}

/// The handles of `shape` in the view, in view pixels, on the copy of the
/// world nearest the centre: a box's four corners, the middles of its four
/// edges and its middle; a circle's middle and its edge due east.
pub fn handles(shape: &Shape, viewport: &Viewport) -> Vec<(Handle, ScreenPoint)> {
    match shape {
        Shape::Polygon(vertices) => viewport
            .path_to_screen(vertices)
            .into_iter()
            .enumerate()
            .map(|(i, p)| (Handle::Vertex(i), p))
            .collect(),
        Shape::Box(bbox) => {
            let (tl, br) = viewport.box_to_screen(*bbox);
            let (mx, my) = ((tl.x + br.x) / 2., (tl.y + br.y) / 2.);
            vec![
                (Handle::Corner(0), tl),
                (Handle::Corner(1), ScreenPoint::new(br.x, tl.y)),
                (Handle::Corner(2), br),
                (Handle::Corner(3), ScreenPoint::new(tl.x, br.y)),
                (Handle::Edge(0), ScreenPoint::new(mx, tl.y)),
                (Handle::Edge(1), ScreenPoint::new(br.x, my)),
                (Handle::Edge(2), ScreenPoint::new(mx, br.y)),
                (Handle::Edge(3), ScreenPoint::new(tl.x, my)),
                (Handle::Move, ScreenPoint::new(mx, my)),
            ]
        }
        Shape::Circle { centre, metres } => {
            let (c, edge) = circle_on_screen(*centre, *metres, viewport);
            vec![(Handle::Move, c), (Handle::Radius, edge)]
        }
    }
}

/// The handle under the pointer at `at`, in view pixels: the nearest within
/// [`HANDLE_SLOP`] of the pointer, a corner, edge or radius handle before the
/// middle. Elsewhere inside the shape the pointer takes [`Handle::Move`], so
/// the shape can be dragged from anywhere in it. `None` outside it.
pub fn hit_handle(shape: &Shape, viewport: &Viewport, at: ScreenPoint) -> Option<Handle> {
    let all = handles(shape, viewport);
    let near = all
        .iter()
        .filter(|(h, _)| *h != Handle::Move)
        .map(|(h, p)| {
            // Handles are painted on every visible world copy.
            let size = viewport.world_size();
            let delta = (p.x - at.x).rem_euclid(size);
            (*h, delta.min(size - delta).max((p.y - at.y).abs()))
        })
        .filter(|(_, d)| *d <= HANDLE_SLOP)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(h, _)| h);
    if near.is_some() {
        return near;
    }
    let inside = match shape {
        Shape::Polygon(_) => false,
        Shape::Box(bbox) => {
            let (tl, br) = viewport.box_to_screen(*bbox);
            (tl.x..=br.x).contains(&at.x) && (tl.y..=br.y).contains(&at.y)
        }
        Shape::Circle { centre, metres } => {
            let (c, edge) = circle_on_screen(*centre, *metres, viewport);
            let r = (edge.x - c.x).hypot(edge.y - c.y).max(HANDLE_SLOP);
            (at.x - c.x).hypot(at.y - c.y) <= r
        }
    };
    inside.then_some(Handle::Move)
}

/// `shape` after `handle` is dragged from `from` to `to`. It is worked out
/// from the shape as it was when the drag started each time, so a drag that
/// comes back leaves it as it was. A corner or an edge dragged past the
/// opposite one turns the box over rather than making it empty; a box is
/// never wider than the world; a moved shape stays between the poles.
pub fn drag_handle(shape: &Shape, handle: Handle, from: LonLat, to: LonLat) -> Shape {
    match *shape {
        Shape::Polygon(ref vertices) => {
            let mut moved = vertices.clone();
            if let Handle::Vertex(i) = handle
                && let Some(vertex) = moved.get_mut(i)
            {
                *vertex = LonLat::new(in_range(to.lon), clamp_lat(to.lat));
            }
            Shape::Polygon(moved)
        }
        Shape::Box(bbox) => {
            let west = bbox.west;
            let east = if bbox.crosses_antimeridian() {
                bbox.east + 360.
            } else {
                bbox.east
            };
            let (mut w, mut s, mut e, mut n) = (west, bbox.south, east, bbox.north);
            let lon = |old: f64| near_lon(to.lon, old);
            let lat = clamp_lat(to.lat);
            match handle {
                Handle::Corner(0) => (w, n) = (lon(w), lat),
                Handle::Corner(1) => (e, n) = (lon(e), lat),
                Handle::Corner(2) => (e, s) = (lon(e), lat),
                Handle::Corner(_) => (w, s) = (lon(w), lat),
                Handle::Edge(0) => n = lat,
                Handle::Edge(1) => e = lon(e),
                Handle::Edge(2) => s = lat,
                Handle::Edge(_) => w = lon(w),
                Handle::Move => {
                    let dlon = wrap_lon(to.lon - from.lon);
                    let dlat = (to.lat - from.lat).clamp(-90. - s, 90. - n);
                    (w, e, s, n) = (w + dlon, e + dlon, s + dlat, n + dlat);
                }
                Handle::Radius | Handle::Vertex(_) => {}
            }
            let (w, e) = order(w, e);
            let (s, n) = order(s, n);
            Shape::Box(normal_box(w, s, e, n))
        }
        Shape::Circle { centre, metres } => match handle {
            Handle::Move => {
                let lat = clamp_lat(centre.lat + (to.lat - from.lat));
                let lon = wrap_lon(centre.lon + wrap_lon(to.lon - from.lon));
                Shape::Circle {
                    centre: LonLat::new(lon, lat),
                    metres,
                }
            }
            Handle::Radius => Shape::Circle {
                centre,
                metres: distance_m(centre, to),
            },
            Handle::Corner(_) | Handle::Edge(_) | Handle::Vertex(_) => shape.clone(),
        },
    }
}

/// The shared filter's area for `shape` on the point `property`.
pub fn area_filter(shape: &Shape, property: &str) -> AreaFilter {
    match *shape {
        Shape::Polygon(ref vertices) => AreaFilter::Polygon {
            property: property.into(),
            ring: vertices.iter().map(|v| (v.lon, v.lat)).collect(),
        },
        Shape::Box(b) => AreaFilter::Box {
            property: property.to_owned(),
            west: b.west,
            south: b.south,
            east: b.east,
            north: b.north,
        },
        Shape::Circle { centre, metres } => AreaFilter::Radius {
            property: property.to_owned(),
            longitude: centre.lon,
            latitude: centre.lat,
            metres,
        },
    }
}

/// The shape to draw for the shared filter's area.
pub fn shape_of(area: &AreaFilter) -> Option<Shape> {
    match area {
        AreaFilter::Box {
            west,
            south,
            east,
            north,
            ..
        } => Some(Shape::Box(GeoBox::new(*west, *south, *east, *north))),
        AreaFilter::Radius {
            longitude,
            latitude,
            metres,
            ..
        } => Some(Shape::Circle {
            centre: LonLat::new(*longitude, *latitude),
            metres: *metres,
        }),
        AreaFilter::Region { .. } => None,
        AreaFilter::Polygon { ring, .. } => Some(Shape::Polygon(
            ring.iter()
                .map(|&(lon, lat)| LonLat::new(lon, lat))
                .collect(),
        )),
    }
}

/// The property an area searches.
pub fn area_property(area: &AreaFilter) -> &str {
    match area {
        AreaFilter::Box { property, .. }
        | AreaFilter::Radius { property, .. }
        | AreaFilter::Region { property, .. }
        | AreaFilter::Polygon { property, .. } => property,
    }
}

/// Where the search ran, for the side panel: the engine predicate the area
/// compiled to.
pub fn engine_words(area: &AreaFilter) -> &'static str {
    match area {
        AreaFilter::Box { .. } => "The search ran in the engine (point.withinBBox).",
        AreaFilter::Radius { .. } => "The search ran in the engine (point.distance).",
        AreaFilter::Region { .. } => {
            "Relate returned WGS-84 points. The app tested region outlines and assigned near misses within 5 km."
        }
        AreaFilter::Polygon { .. } => {
            "Relate returned points in the bounding box (point.withinBBox). The app tested each point against the polygon."
        }
    }
}

/// A circle's middle and its edge due east, in view pixels, kept on one copy
/// of the world.
fn circle_on_screen(
    centre: LonLat,
    metres: f64,
    viewport: &Viewport,
) -> (ScreenPoint, ScreenPoint) {
    let ring = circle_ring(centre, metres, 4);
    let path = viewport.path_to_screen(&[centre, ring[1]]);
    (path[0], path[1])
}

/// A box from its west and east edges as unwrapped longitudes, west not east
/// of east: wrapped into -180 to 180, keeping an east edge on 180 at 180, and
/// the full width when it spans the world.
fn normal_box(west: f64, south: f64, east: f64, north: f64) -> GeoBox {
    if east - west >= 360. {
        return GeoBox::new(-180., south, 180., north);
    }
    let w = wrap_lon(west);
    let mut e = wrap_lon(east);
    if e == -180. && east > west {
        e = 180.;
    }
    GeoBox::new(w, south, e, north)
}

/// `lon` wrapped into -180 to 180, keeping 180 itself.
fn in_range(lon: f64) -> f64 {
    if (-180. ..=180.).contains(&lon) {
        lon
    } else {
        wrap_lon(lon)
    }
}

/// `lon` moved by whole turns to be nearest `old`.
fn near_lon(lon: f64, old: f64) -> f64 {
    old + wrap_lon(lon - old)
}

fn clamp_lat(lat: f64) -> f64 {
    if lat.is_nan() {
        0.
    } else {
        lat.clamp(-90., 90.)
    }
}

fn order(a: f64, b: f64) -> (f64, f64) {
    if a <= b { (a, b) } else { (b, a) }
}

#[cfg(test)]
#[path = "area_tests.rs"]
mod tests;
