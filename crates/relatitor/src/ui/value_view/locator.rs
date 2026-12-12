//! The point locator: a dot on a tiny world outline (issue #26).
//!
//! The outline is the core's 2-degree land mask (`relatitor_core::geo`),
//! derived from Natural Earth. Each run of land in a row is painted as one
//! rectangle, so the full picture is a few hundred quads and the thumbnail a
//! few dozen. Colours are role tokens (ADR-0016): land in `--line-strong` on
//! `--raised`, the dot in the accent with a ring of the ground colour. The
//! basemap roles `--m-land` and `--m-sea` were tried and are too close in the
//! dark theme for a picture this small. The full basemap is M2's
//! (`docs/design/basemap.md`).

use std::sync::OnceLock;

use gpui::{
    AnyElement, BorderStyle, Bounds, Pixels, Size, canvas, fill, point, prelude::*, px, quad, size,
};
use relatitor_core::geo::{self, LandMask};
use relatitor_core::result::Point;

use crate::theme::Theme;

/// The inspector's locator: one pixel per 2-degree cell.
pub const LOCATOR_SIZE: (f32, f32) = (180., 90.);
/// A table cell's thumbnail, drawn from a mask five times coarser.
pub const THUMBNAIL_SIZE: (f32, f32) = (36., 18.);

/// The mask to draw at `width` pixels: the full one, or a coarse one when a cell
/// would be smaller than a pixel.
fn mask_for(width: f32) -> &'static LandMask {
    static THUMBNAIL: OnceLock<LandMask> = OnceLock::new();
    let full = geo::land_mask();
    if width >= full.width() as f32 {
        full
    } else {
        THUMBNAIL.get_or_init(|| full.coarse(5))
    }
}

/// A world outline `size` pixels wide and high with a dot where `point` is. A
/// point that is not geographic draws the outline alone.
pub fn locator(at: &Point, (width, height): (f32, f32), theme: &Theme) -> AnyElement {
    let place = geo::locate(at);
    let sea = theme.raised;
    let land = theme.line_strong;
    let dot = theme.accent;
    let ring = theme.ground;
    let line = theme.line_strong;
    let small = width < 100.;
    canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, (), window, _| {
            let mask = mask_for(bounds.size.width / px(1.));
            let cell = Size {
                width: bounds.size.width / mask.width() as f32,
                height: bounds.size.height / mask.height() as f32,
            };
            window.paint_quad(quad(
                bounds,
                px(2.),
                sea,
                px(if small { 0. } else { 1. }),
                line,
                BorderStyle::Solid,
            ));
            for row in 0..mask.height() {
                for (start, len) in mask.runs(row) {
                    let origin =
                        bounds.origin + point(cell.width * start as f32, cell.height * row as f32);
                    window.paint_quad(fill(
                        Bounds::new(origin, size(cell.width * len as f32, cell.height)),
                        land,
                    ));
                }
            }
            if let Some((x, y)) = place {
                let radius = px(if small { 2.5 } else { 4. });
                let centre = bounds.origin + point(bounds.size.width * x, bounds.size.height * y);
                let corner = centre - point(radius, radius);
                window.paint_quad(quad(
                    Bounds::new(corner, size(radius * 2., radius * 2.)),
                    radius,
                    dot,
                    px(if small { 1. } else { 1.5 }),
                    ring,
                    BorderStyle::Solid,
                ));
            }
        },
    )
    .w(px(width))
    .h(px(height))
    .flex_none()
    .into_any_element()
}
