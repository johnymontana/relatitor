//! Culling the basemap to the view, and keeping its seams out of the picture.
//!
//! Natural Earth splits every feature at ±180°, so a feature's longitudes all
//! lie in -180..=180 and its projected x in 0..=1. The world repeats east and
//! west, so each copy of the world in view is drawn on its own, shifted by a
//! whole world width: no line ever joins one copy to the next across the
//! antimeridian. Copies are numbered by that shift: copy 0 is x in 0..1, copy
//! -1 is x in -1..0.
//!
//! Positions here are on the projected world square ([`super::projection`]):
//! x east from 0 at 180° west, y south from 0 at the top. Latitudes are
//! clamped to ±[`MAX_LATITUDE`] before projecting, so the poles fall on the
//! world's top and bottom edges.
//!
//! The edges a split leaves are not coastlines or borders. [`split_at_seams`]
//! drops them from a ring before it is stroked: an edge along the antimeridian
//! (where Natural Earth cut Fiji or Chukotka) and an edge beyond
//! ±[`MAX_LATITUDE`] (Antarctica's ring along the south pole), so stroking
//! draws no stray line at the world's edges.

use std::ops::RangeInclusive;

use super::projection::{LonLat, MAX_LATITUDE, project};
use super::viewport::{ScreenPoint, Viewport};

/// How close to ±180° a longitude counts as on the antimeridian, in degrees.
const SEAM_EPSILON: f64 = 1e-6;

/// A rectangle of the projected world, `x` not wrapped: the part of the world
/// a view shows, perhaps across several copies.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldRect {
    pub min_x: f64,
    pub min_y: f64,
    pub max_x: f64,
    pub max_y: f64,
}

impl WorldRect {
    pub const fn new(min_x: f64, min_y: f64, max_x: f64, max_y: f64) -> Self {
        Self {
            min_x,
            min_y,
            max_x,
            max_y,
        }
    }

    /// The part of the world `viewport` shows, grown by `margin_px` pixels on
    /// every side.
    pub fn of_view(viewport: &Viewport, margin_px: f64) -> Self {
        let tl = viewport.screen_to_world(ScreenPoint::new(-margin_px, -margin_px));
        let br = viewport.screen_to_world(ScreenPoint::new(
            viewport.width() + margin_px,
            viewport.height() + margin_px,
        ));
        Self::new(tl.x, tl.y, br.x, br.y)
    }
}

/// The copies of the world that `view` overlaps, west to east.
pub fn world_copies(view: &WorldRect) -> RangeInclusive<i32> {
    // Copy k covers x in k..k + 1; a view ending exactly at k does not reach
    // copy k.
    let first = view.min_x.floor();
    let last = view.max_x.ceil() - 1.;
    if !(first.is_finite() && last.is_finite()) || last < first {
        #[allow(clippy::reversed_empty_ranges)]
        return 0..=-1;
    }
    // A view is never more than a few worlds wide; clamp so a bad viewport
    // cannot ask for millions of copies.
    let first = first.max(-64.) as i32;
    let last = last.min(64.) as i32;
    first..=last
}

/// The box, on the projected world, of a box in degrees `[min lon, min lat,
/// max lon, max lat]`: `[min x, min y, max x, max y]`. The north edge gives
/// the smaller y.
pub fn world_bbox(bbox: [f64; 4]) -> [f64; 4] {
    let nw = project(LonLat::new(bbox[0], bbox[3]));
    let se = project(LonLat::new(bbox[2], bbox[1]));
    [nw.x, nw.y, se.x, se.y]
}

/// Whether a feature whose box in degrees is `bbox` shows in `view` on copy
/// `copy` of the world.
pub fn intersects(bbox: [f64; 4], view: &WorldRect, copy: i32) -> bool {
    intersects_world(world_bbox(bbox), view, copy)
}

/// Whether a box already on the projected world shows in `view` on copy
/// `copy`.
pub fn intersects_world(bbox: [f64; 4], view: &WorldRect, copy: i32) -> bool {
    let shift = f64::from(copy);
    bbox[0] + shift <= view.max_x
        && bbox[2] + shift >= view.min_x
        && bbox[1] <= view.max_y
        && bbox[3] >= view.min_y
}

/// Whether the edge from `a` to `b` is a seam the data was cut along rather
/// than a coastline or border: both ends on the same side of the antimeridian,
/// or both beyond the same ±[`MAX_LATITUDE`].
pub fn is_seam(a: [f64; 2], b: [f64; 2]) -> bool {
    let on_meridian = |lon: f64, side: f64| (lon - side).abs() <= SEAM_EPSILON;
    (on_meridian(a[0], 180.) && on_meridian(b[0], 180.))
        || (on_meridian(a[0], -180.) && on_meridian(b[0], -180.))
        || (a[1] >= MAX_LATITUDE && b[1] >= MAX_LATITUDE)
        || (a[1] <= -MAX_LATITUDE && b[1] <= -MAX_LATITUDE)
}

/// A ring or line of `[longitude, latitude]` split into the runs to stroke:
/// every [`is_seam`] edge is left out, and runs of fewer than two points are
/// dropped.
pub fn split_at_seams(points: &[[f64; 2]]) -> Vec<Vec<[f64; 2]>> {
    let mut runs = Vec::new();
    let mut run: Vec<[f64; 2]> = Vec::new();
    for (i, &p) in points.iter().enumerate() {
        if i > 0 && is_seam(points[i - 1], p) {
            if run.len() >= 2 {
                runs.push(std::mem::take(&mut run));
            } else {
                run.clear();
            }
        }
        run.push(p);
    }
    if run.len() >= 2 {
        runs.push(run);
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIJI: [f64; 4] = [177.0, -19.2, 180.0, -16.0];
    const FIJI_EAST: [f64; 4] = [-180.0, -16.8, -178.2, -15.7];
    const CHUKOTKA: [f64; 4] = [-180.0, 64.2, -168.9, 71.6];

    fn view(v: &Viewport) -> WorldRect {
        WorldRect::of_view(v, 0.)
    }

    #[test]
    fn a_world_view_covers_its_copies() {
        // A wide view at the smallest zoom shows the world and a piece of its
        // neighbours each side.
        let v = Viewport::new(1000., 360.);
        let r = view(&v);
        assert_eq!(world_copies(&r), -1..=1);
        let tall = Viewport::new(256., 256.);
        assert_eq!(world_copies(&view(&tall)), 0..=0);
        assert!(world_copies(&WorldRect::new(f64::NAN, 0., 1., 1.)).is_empty());
    }

    #[test]
    fn a_feature_west_of_the_antimeridian_shows_across_it() {
        // A view centred on the antimeridian, across it.
        let mut v = Viewport::new(640., 360.);
        v.fit(
            super::super::projection::GeoBox::new(170., -25., -170., -10.),
            0.,
        );
        let r = view(&v);
        let copies: Vec<i32> = world_copies(&r).collect();
        // Fiji west of 180 shows on one copy, its eastern islands on the next,
        // and each copy draws only its own.
        let west: Vec<i32> = copies
            .iter()
            .copied()
            .filter(|&c| intersects(FIJI, &r, c))
            .collect();
        let east: Vec<i32> = copies
            .iter()
            .copied()
            .filter(|&c| intersects(FIJI_EAST, &r, c))
            .collect();
        assert_eq!(west.len(), 1, "{copies:?}");
        assert_eq!(east.len(), 1, "{copies:?}");
        assert_eq!(east[0], west[0] + 1);
        // Something on the far side of the world does not show.
        assert!(
            !copies
                .iter()
                .any(|&c| intersects([-10., 35., 4., 44.], &r, c))
        );
    }

    #[test]
    fn chukotka_and_fiji_project_to_the_edges_of_the_world() {
        let fiji = world_bbox(FIJI);
        assert!((fiji[2] - 1.).abs() < 1e-12, "{fiji:?}");
        let chukotka = world_bbox(CHUKOTKA);
        assert!(chukotka[0].abs() < 1e-12, "{chukotka:?}");
        assert!(chukotka[1] < chukotka[3]);
    }

    #[test]
    fn antarctica_shows_at_world_view_and_stays_on_the_world() {
        let antarctica = [-180., -90., 180., -60.5];
        let b = world_bbox(antarctica);
        assert!(
            (b[3] - 1.).abs() < 1e-12,
            "the pole clamps to the edge: {b:?}"
        );
        let v = Viewport::new(640., 360.);
        assert!(intersects(antarctica, &view(&v), 0));
    }

    #[test]
    fn seams_are_dropped_from_rings() {
        // Chukotka's piece: a coast, then down the antimeridian, then back.
        let ring = vec![
            [-180., 65.],
            [-175., 66.],
            [-170., 67.],
            [-180., 69.],
            [-180., 65.],
        ];
        let runs = split_at_seams(&ring);
        assert_eq!(
            runs,
            vec![vec![[-180., 65.], [-175., 66.], [-170., 67.], [-180., 69.]]]
        );
        // Antarctica's ring along the pole and up both sides of the
        // antimeridian: only the coast is left.
        let antarctica = vec![
            [-180., -90.],
            [-180., -84.],
            [-60., -70.],
            [60., -68.],
            [180., -84.],
            [180., -90.],
            [-180., -90.],
        ];
        let runs = split_at_seams(&antarctica);
        assert_eq!(
            runs,
            vec![vec![[-180., -84.], [-60., -70.], [60., -68.], [180., -84.]]]
        );
        // A ring with no seam stays whole.
        let iberia = vec![[-9., 43.], [3., 42.], [-6., 36.], [-9., 43.]];
        assert_eq!(split_at_seams(&iberia), vec![iberia.clone()]);
        assert!(split_at_seams(&[[0., 0.]]).is_empty());
    }

    #[test]
    fn a_seam_needs_both_ends_on_it() {
        assert!(is_seam([180., 1.], [180., 2.]));
        assert!(is_seam([-180., 1.], [-180., 2.]));
        assert!(!is_seam([180., 1.], [-180., 2.]));
        assert!(!is_seam([179., 1.], [180., 2.]));
        assert!(is_seam([0., -90.], [10., -86.]));
        assert!(!is_seam([0., -80.], [10., -86.]));
        assert!(is_seam([0., 89.], [10., 86.]));
    }
}
