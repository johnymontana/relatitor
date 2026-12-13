//! The map's viewport: which part of the Web Mercator world a view of a given
//! size shows, and the maths of pan, zoom and fit, with no UI (ADR-0004).
//!
//! At zoom `z` the world square is [`TILE`] × 2^z pixels wide. The viewport
//! keeps the world point at the centre of the view, the zoom and the view's
//! size in pixels. Screen coordinates are pixels from the view's top-left
//! corner, x right and y down. The world repeats east and west, so the centre's
//! x wraps into 0..1; vertically the map never leaves the view, which is why the
//! smallest zoom is the one at which the world fills the view's height.
//!
//! Zoom runs from the whole world to about zoom 8, a metropolitan area
//! (ADR-0022).

use super::projection::{GeoBox, LonLat, MAX_LATITUDE, WorldPoint, project, unproject, wrap_lon};

/// The smallest zoom.
pub const MIN_ZOOM: f64 = 0.0;
/// The largest zoom: about a metropolitan area (ADR-0022).
pub const MAX_ZOOM: f64 = 8.0;
/// The width of the world in pixels at zoom 0.
pub const TILE: f64 = 256.0;

/// A position in the view, in pixels from its top-left corner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenPoint {
    pub x: f64,
    pub y: f64,
}

impl ScreenPoint {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

/// The part of the world a view shows. See the module documentation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    center: WorldPoint,
    zoom: f64,
    width: f64,
    height: f64,
}

impl Viewport {
    /// A view `width` × `height` pixels showing the whole world, centred on
    /// 0°, 0°.
    pub fn new(width: f64, height: f64) -> Self {
        let mut viewport = Self {
            center: WorldPoint::new(0.5, 0.5),
            zoom: MIN_ZOOM,
            width: positive(width),
            height: positive(height),
        };
        viewport.zoom = viewport.min_zoom();
        viewport.settle();
        viewport
    }

    /// Changes the view's size, keeping the centre. The zoom rises if the
    /// world would no longer fill the view's height.
    pub fn resize(&mut self, width: f64, height: f64) {
        self.width = positive(width);
        self.height = positive(height);
        self.zoom = self.zoom.clamp(self.min_zoom(), MAX_ZOOM);
        self.settle();
    }

    pub fn zoom(&self) -> f64 {
        self.zoom
    }

    /// The world point at the middle of the view.
    pub fn center(&self) -> WorldPoint {
        self.center
    }

    /// The longitude and latitude at the middle of the view.
    pub fn center_lonlat(&self) -> LonLat {
        let p = unproject(self.center);
        LonLat::new(wrap_lon(p.lon), p.lat)
    }

    pub fn width(&self) -> f64 {
        self.width
    }

    pub fn height(&self) -> f64 {
        self.height
    }

    /// The world's width in pixels at the current zoom.
    pub fn world_size(&self) -> f64 {
        TILE * self.zoom.exp2()
    }

    /// The smallest zoom for this view: the one at which the world fills its
    /// height, and never below [`MIN_ZOOM`]. Provisional: a wide, short view
    /// shows the world more than once side by side.
    pub fn min_zoom(&self) -> f64 {
        (self.height / TILE).log2().clamp(MIN_ZOOM, MAX_ZOOM)
    }

    /// Where world point `w` falls in the view, without choosing a copy of the
    /// world: an x one more or less than the centre's is a world width away.
    pub fn world_to_screen(&self, w: WorldPoint) -> ScreenPoint {
        let scale = self.world_size();
        ScreenPoint {
            x: (w.x - self.center.x) * scale + self.width / 2.,
            y: (w.y - self.center.y) * scale + self.height / 2.,
        }
    }

    /// The world point at screen position `s`. Its x is not wrapped.
    pub fn screen_to_world(&self, s: ScreenPoint) -> WorldPoint {
        let scale = self.world_size();
        WorldPoint {
            x: self.center.x + (s.x - self.width / 2.) / scale,
            y: self.center.y + (s.y - self.height / 2.) / scale,
        }
    }

    /// Where `p` falls in the view, on the copy of the world nearest the
    /// centre.
    pub fn lonlat_to_screen(&self, p: LonLat) -> ScreenPoint {
        let mut w = project(p);
        w.x = self.center.x + (w.x - self.center.x + 0.5).rem_euclid(1.) - 0.5;
        self.world_to_screen(w)
    }

    /// The longitude and latitude at screen position `s`, the longitude
    /// wrapped into -180..180.
    pub fn screen_to_lonlat(&self, s: ScreenPoint) -> LonLat {
        let p = unproject(self.screen_to_world(s));
        LonLat::new(wrap_lon(p.lon), p.lat)
    }

    /// A line or ring in screen positions, kept continuous: the first point on
    /// the copy of the world nearest the centre, and each next point on the
    /// copy nearest the point before it, so a line across the antimeridian is
    /// not drawn the long way round. See [`Viewport::copy_offsets`] to draw
    /// the other copies.
    pub fn path_to_screen(&self, points: &[LonLat]) -> Vec<ScreenPoint> {
        let mut out = Vec::with_capacity(points.len());
        let mut previous: Option<f64> = None;
        for &p in points {
            let mut w = project(p);
            let anchor = previous.unwrap_or(self.center.x);
            w.x = anchor + (w.x - anchor + 0.5).rem_euclid(1.) - 0.5;
            previous = Some(w.x);
            out.push(self.world_to_screen(w));
        }
        out
    }

    /// The top-left and bottom-right corners of `bbox` in the view, on the
    /// copy of the world whose middle of the box is nearest the centre. A box
    /// that crosses the antimeridian is drawn across it, in one piece.
    pub fn box_to_screen(&self, bbox: GeoBox) -> (ScreenPoint, ScreenPoint) {
        let mut nw = project(LonLat::new(bbox.west, bbox.north));
        let mut se = project(LonLat::new(bbox.east, bbox.south));
        if bbox.crosses_antimeridian() {
            se.x += 1.;
        }
        let middle = (nw.x + se.x) / 2.;
        let shift = (middle - self.center.x + 0.5).rem_euclid(1.) - 0.5 + self.center.x - middle;
        nw.x += shift;
        se.x += shift;
        (self.world_to_screen(nw), self.world_to_screen(se))
    }

    /// The horizontal shifts, in pixels and whole world widths, at which a
    /// shape spanning `min_x..=max_x` on screen is at least partly in the
    /// view. Zero is in the list when the shape itself is in view.
    pub fn copy_offsets(&self, min_x: f64, max_x: f64) -> Vec<f64> {
        let scale = self.world_size();
        if !(min_x.is_finite() && max_x.is_finite()) || max_x < min_x {
            return Vec::new();
        }
        let first = ((-max_x) / scale).ceil() as i64;
        let last = ((self.width - min_x) / scale).floor() as i64;
        (first..=last).map(|k| k as f64 * scale).collect()
    }

    /// Moves the map by `dx`, `dy` pixels, as a drag does: the map follows the
    /// pointer. The centre's x wraps; y stops where the world's edge meets the
    /// view's.
    pub fn pan_by(&mut self, dx: f64, dy: f64) {
        let scale = self.world_size();
        self.center.x -= dx / scale;
        self.center.y -= dy / scale;
        self.settle();
    }

    /// Changes the zoom by `delta` keeping the point under screen position
    /// (`screen_x`, `screen_y`) where it is. The zoom is clamped to
    /// [`Viewport::min_zoom`]..=[`MAX_ZOOM`].
    pub fn zoom_about(&mut self, screen_x: f64, screen_y: f64, delta: f64) {
        if !delta.is_finite() {
            return;
        }
        let anchor = ScreenPoint::new(screen_x, screen_y);
        let fixed = self.screen_to_world(anchor);
        self.zoom = (self.zoom + delta).clamp(self.min_zoom(), MAX_ZOOM);
        let scale = self.world_size();
        self.center = WorldPoint {
            x: fixed.x - (screen_x - self.width / 2.) / scale,
            y: fixed.y - (screen_y - self.height / 2.) / scale,
        };
        self.settle();
    }

    /// Zooms one step in (`step` > 0) or out (`step` < 0) about the centre,
    /// as the + and − buttons do.
    pub fn zoom_by_step(&mut self, step: f64) {
        self.zoom_about(self.width / 2., self.height / 2., step);
    }

    /// Shows `bbox` as large as fits with `padding_px` on every side. A box
    /// that crosses the antimeridian fits the short way, across it. A box with
    /// no size fits at [`MAX_ZOOM`], centred on it. The zoom is clamped, so a
    /// box larger than the view at the smallest zoom shows centred.
    pub fn fit(&mut self, bbox: GeoBox, padding_px: f64) {
        let nw = project(LonLat::new(bbox.west, bbox.north));
        let mut se = project(LonLat::new(bbox.east, bbox.south));
        if bbox.crosses_antimeridian() {
            se.x += 1.;
        }
        let (dx, dy) = ((se.x - nw.x).abs(), (se.y - nw.y).abs());
        let padding = padding_px.max(0.);
        let room_x = (self.width - 2. * padding).max(1.);
        let room_y = (self.height - 2. * padding).max(1.);
        let zoom = if dx <= f64::EPSILON && dy <= f64::EPSILON {
            MAX_ZOOM
        } else {
            let scale = (room_x / dx.max(f64::EPSILON)).min(room_y / dy.max(f64::EPSILON));
            (scale / TILE).log2()
        };
        self.zoom = zoom.clamp(self.min_zoom(), MAX_ZOOM);
        self.center = WorldPoint::new((nw.x + se.x) / 2., (nw.y + se.y) / 2.);
        self.settle();
    }

    /// The longitudes and latitudes the view shows. When the view is wider
    /// than the world, every longitude; otherwise a box whose west may be east
    /// of its east, when the view spans the antimeridian.
    pub fn visible_box(&self) -> GeoBox {
        let top_left = self.screen_to_world(ScreenPoint::new(0., 0.));
        let bottom_right = self.screen_to_world(ScreenPoint::new(self.width, self.height));
        let north = unproject(WorldPoint::new(0., top_left.y.max(0.))).lat;
        let south = unproject(WorldPoint::new(0., bottom_right.y.min(1.))).lat;
        let (west, east) = if bottom_right.x - top_left.x >= 1. {
            (-180., 180.)
        } else {
            let west = wrap_lon(unproject(top_left).lon);
            let mut east = wrap_lon(unproject(bottom_right).lon);
            if east == -180. {
                east = 180.;
            }
            (west, east)
        };
        GeoBox {
            west,
            south: south.max(-MAX_LATITUDE),
            east,
            north: north.min(MAX_LATITUDE),
        }
    }

    /// Wraps the centre's x into 0..1 and keeps the world's top and bottom
    /// edges outside the view.
    fn settle(&mut self) {
        if !self.center.x.is_finite() || !self.center.y.is_finite() {
            self.center = WorldPoint::new(0.5, 0.5);
        }
        self.center.x = self.center.x.rem_euclid(1.);
        let half = self.height / 2. / self.world_size();
        self.center.y = if half >= 0.5 {
            0.5
        } else {
            self.center.y.clamp(half, 1. - half)
        };
    }
}

/// A view size of at least one pixel.
fn positive(size: f64) -> f64 {
    if size.is_finite() { size.max(1.) } else { 1. }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: f64 = 640.;
    const H: f64 = 360.;

    fn close(a: f64, b: f64, eps: f64) -> bool {
        (a - b).abs() <= eps
    }

    fn assert_screen_close(a: ScreenPoint, b: ScreenPoint, eps: f64) {
        assert!(
            close(a.x, b.x, eps) && close(a.y, b.y, eps),
            "{a:?} != {b:?} within {eps}"
        );
    }

    #[test]
    fn a_new_viewport_shows_the_whole_world_filling_its_height() {
        let v = Viewport::new(W, H);
        assert!(close(v.world_size(), H, 1e-9), "{}", v.world_size());
        assert_eq!(v.center(), WorldPoint::new(0.5, 0.5));
        let top = v.lonlat_to_screen(LonLat::new(0., MAX_LATITUDE));
        let bottom = v.lonlat_to_screen(LonLat::new(0., -MAX_LATITUDE));
        assert!(close(top.y, 0., 1e-9) && close(bottom.y, H, 1e-9));
        // A tall view cannot go below zoom 0.
        assert_eq!(Viewport::new(100., 100.).zoom(), MIN_ZOOM);
    }

    #[test]
    fn screen_and_world_round_trip() {
        let mut v = Viewport::new(W, H);
        v.zoom_about(100., 80., 2.3);
        let s = ScreenPoint::new(123.4, 222.2);
        assert_screen_close(v.world_to_screen(v.screen_to_world(s)), s, 1e-9);
        let p = v.screen_to_lonlat(s);
        assert_screen_close(v.lonlat_to_screen(p), s, 1e-9);
    }

    #[test]
    fn zoom_about_keeps_the_point_under_the_pointer() {
        let mut v = Viewport::new(W, H);
        v.fit(GeoBox::new(-10., 36., 4., 44.), 20.);
        for (sx, sy, delta) in [
            (100., 120., 1.),
            (500., 300., 0.37),
            (320., 180., -0.5),
            (10., 350., 2.),
            (600., 20., -1.25),
        ] {
            let before = v.screen_to_lonlat(ScreenPoint::new(sx, sy));
            v.zoom_about(sx, sy, delta);
            let after = v.lonlat_to_screen(before);
            assert_screen_close(after, ScreenPoint::new(sx, sy), 1e-9);
        }
    }

    #[test]
    fn zoom_clamps_at_both_ends() {
        let mut v = Viewport::new(W, H);
        v.zoom_about(320., 180., 100.);
        assert_eq!(v.zoom(), MAX_ZOOM);
        v.zoom_by_step(1.);
        assert_eq!(v.zoom(), MAX_ZOOM);
        v.zoom_about(320., 180., -100.);
        assert!(close(v.zoom(), v.min_zoom(), 1e-12));
        let mut tall = Viewport::new(200., 200.);
        tall.zoom_by_step(-3.);
        assert_eq!(tall.zoom(), MIN_ZOOM);
        assert!(!v.zoom().is_nan());
        v.zoom_about(320., 180., f64::NAN);
        assert!(close(v.zoom(), v.min_zoom(), 1e-12));
    }

    fn assert_fits(v: &Viewport, bbox: GeoBox, padding: f64) {
        let mut east = bbox.east;
        if bbox.crosses_antimeridian() {
            east += 360.;
        }
        let corners = [
            LonLat::new(bbox.west, bbox.north),
            LonLat::new(east, bbox.north),
            LonLat::new(bbox.west, bbox.south),
            LonLat::new(east, bbox.south),
        ];
        let path = v.path_to_screen(&corners);
        for s in path {
            assert!(
                s.x >= padding - 1e-6
                    && s.x <= v.width() - padding + 1e-6
                    && s.y >= padding - 1e-6
                    && s.y <= v.height() - padding + 1e-6,
                "{s:?} outside the padded view of {v:?}"
            );
        }
        assert!(v.zoom() <= MAX_ZOOM);
    }

    #[test]
    fn fit_puts_the_box_inside_the_padding() {
        let mut v = Viewport::new(W, H);
        for bbox in [
            GeoBox::new(-10., 36., 4., 44.),    // Iberia
            GeoBox::new(-125., 24., -66., 50.), // the United States
            GeoBox::new(100., -45., 180., 0.),  // to the antimeridian
            GeoBox::new(-0.2, 51.4, 0.1, 51.6), // London
            GeoBox::new(30., -35., 50., 60.),   // tall and narrow
        ] {
            v.fit(bbox, 24.);
            assert_fits(&v, bbox, 24.);
        }
    }

    #[test]
    fn fit_crosses_the_antimeridian_the_short_way() {
        let mut v = Viewport::new(W, H);
        let fiji = GeoBox::new(170., -22., -175., -12.);
        v.fit(fiji, 16.);
        assert_fits(&v, fiji, 16.);
        // Twenty-five degrees wide, not three hundred and thirty-five.
        assert!(v.zoom() > 3., "{}", v.zoom());
        let centre = v.center_lonlat();
        assert!(close(centre.lon.abs(), 177.5, 1e-6), "{centre:?}");
    }

    #[test]
    fn a_degenerate_box_fits_at_the_largest_zoom() {
        let mut v = Viewport::new(W, H);
        let madrid = LonLat::new(-3.7, 40.4);
        v.fit(
            GeoBox::new(madrid.lon, madrid.lat, madrid.lon, madrid.lat),
            20.,
        );
        assert_eq!(v.zoom(), MAX_ZOOM);
        assert_screen_close(
            v.lonlat_to_screen(madrid),
            ScreenPoint::new(W / 2., H / 2.),
            1e-6,
        );
    }

    #[test]
    fn a_box_larger_than_the_view_fits_at_the_smallest_zoom() {
        let mut v = Viewport::new(W, H);
        v.zoom_by_step(3.);
        v.fit(GeoBox::WORLD, 10.);
        assert!(close(v.zoom(), v.min_zoom(), 1e-12));
    }

    #[test]
    fn pan_wraps_east_and_west_and_stops_at_the_top_and_bottom() {
        let mut v = Viewport::new(W, H);
        v.zoom_by_step(2.);
        let size = v.world_size();
        let start = v.center();
        v.pan_by(size * 0.75, 0.);
        assert!(close(v.center().x, (start.x - 0.75).rem_euclid(1.), 1e-12));
        v.pan_by(size * 0.25, 0.);
        assert!(close(v.center().x, start.x, 1e-12));
        v.pan_by(-size * 3.5, 0.);
        assert!((0. ..1.).contains(&v.center().x));
        // Dragging down far shows the top edge of the world at the top of the
        // view and no further.
        v.pan_by(0., size * 10.);
        let top = v.world_to_screen(WorldPoint::new(0.5, 0.));
        assert!(close(top.y, 0., 1e-9), "{top:?}");
        v.pan_by(0., -size * 10.);
        let bottom = v.world_to_screen(WorldPoint::new(0.5, 1.));
        assert!(close(bottom.y, H, 1e-9), "{bottom:?}");
    }

    #[test]
    fn a_drag_moves_the_map_with_the_pointer() {
        let mut v = Viewport::new(W, H);
        v.zoom_by_step(2.);
        let p = LonLat::new(10., 20.);
        let before = v.lonlat_to_screen(p);
        v.pan_by(37., -12.);
        let after = v.lonlat_to_screen(p);
        assert_screen_close(
            after,
            ScreenPoint::new(before.x + 37., before.y - 12.),
            1e-9,
        );
    }

    #[test]
    fn resize_keeps_the_centre() {
        let mut v = Viewport::new(W, H);
        v.fit(GeoBox::new(-10., 36., 4., 44.), 20.);
        let centre = v.center();
        let zoom = v.zoom();
        v.resize(800., 500.);
        assert_eq!(v.center(), centre);
        assert_eq!(v.zoom(), zoom);
        // A view taller than the world at this zoom raises the zoom.
        let mut w = Viewport::new(W, H);
        w.resize(W, 1024.);
        assert!(close(w.zoom(), 2., 1e-12));
        assert!(close(w.world_size(), 1024., 1e-9));
    }

    #[test]
    fn visible_box_after_fit_contains_the_box() {
        let mut v = Viewport::new(W, H);
        for bbox in [
            GeoBox::new(-10., 36., 4., 44.),
            GeoBox::new(170., -22., -175., -12.),
            GeoBox::new(-0.2, 51.4, 0.1, 51.6),
        ] {
            v.fit(bbox, 12.);
            let vis = v.visible_box();
            for corner in [
                LonLat::new(bbox.west, bbox.north),
                LonLat::new(bbox.east, bbox.north),
                LonLat::new(bbox.west, bbox.south),
                LonLat::new(bbox.east, bbox.south),
            ] {
                assert!(vis.contains(corner), "{corner:?} not in {vis:?}");
            }
        }
        // The whole world at the smallest zoom of a wide view.
        let world = Viewport::new(W, H).visible_box();
        assert_eq!((world.west, world.east), (-180., 180.));
        assert!(close(world.north, MAX_LATITUDE, 1e-9));
    }

    #[test]
    fn a_path_across_the_antimeridian_stays_continuous() {
        let mut v = Viewport::new(W, H);
        v.fit(GeoBox::new(170., -22., -175., -12.), 16.);
        let path = v.path_to_screen(&[LonLat::new(175., -15.), LonLat::new(-178., -16.)]);
        assert!(path[1].x > path[0].x, "{path:?}");
        assert!(path[1].x - path[0].x < v.width());
    }

    #[test]
    fn a_box_on_screen_matches_its_corners_and_crosses_in_one_piece() {
        let mut v = Viewport::new(W, H);
        let iberia = GeoBox::new(-10., 36., 4., 44.);
        v.fit(iberia, 20.);
        let (tl, br) = v.box_to_screen(iberia);
        assert_screen_close(tl, v.lonlat_to_screen(LonLat::new(-10., 44.)), 1e-9);
        assert_screen_close(br, v.lonlat_to_screen(LonLat::new(4., 36.)), 1e-9);
        let fiji = GeoBox::new(170., -22., -175., -12.);
        v.fit(fiji, 20.);
        let (tl, br) = v.box_to_screen(fiji);
        assert!(br.x > tl.x && br.x - tl.x < W, "{tl:?} {br:?}");
        assert!(tl.x >= 20. - 1e-6 && br.x <= W - 20. + 1e-6);
    }

    #[test]
    fn copies_of_the_world_cover_the_view() {
        let v = Viewport::new(W, H);
        let size = v.world_size();
        // The world itself sits in the middle of the wide view: one copy each
        // side shows too.
        let left = v.world_to_screen(WorldPoint::new(0., 0.)).x;
        let offsets = v.copy_offsets(left, left + size);
        assert_eq!(offsets, vec![-size, 0., size]);
        // A small shape in view needs only itself.
        assert_eq!(v.copy_offsets(300., 310.), vec![0.]);
        assert!(v.copy_offsets(f64::NAN, 1.).is_empty());
    }
}
