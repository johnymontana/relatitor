//! The gallery's map element section (issue #48): the element with sample
//! overlays, Fit buttons and a readout of the zoom and the centre.
//!
//! There is no basemap data yet (issue #333), so the land under the overlays is
//! a stand-in: the M1 2-degree land mask (`relatitor_core::geo`), each run of
//! land in a row painted as one rectangle in `--m-land`. It is drawn only here.

use std::rc::Rc;

use gpui::{
    AnyElement, Bounds, Context, Entity, Pixels, Subscription, Window, div, fill, point,
    prelude::*, px, size,
};
use relatitor_core::basemap::projection::{GeoBox, LonLat, WorldPoint, project};
use relatitor_core::basemap::viewport::Viewport;
use relatitor_core::geo;

use crate::theme::{ActiveTheme, Theme};
use crate::typography::{CAPTION, MONO, SMALL};
use crate::ui::button::Button;
use crate::ui::map::overlay::{OverlayColour, OverlayLayer, OverlayShape};
use crate::ui::map::{BackdropPainter, MapView};

use super::Gallery;

/// The element's size in the gallery.
pub const MAP_SIZE: (f32, f32) = (640., 360.);

/// Spain and Portugal, for the Iberia button.
pub const IBERIA: GeoBox = GeoBox::new(-10., 35.8, 4.4, 44.);

/// The map and the subscription that redraws the readout when it changes.
pub struct MapDemo {
    pub map: Entity<MapView>,
    _changes: Subscription,
}

impl MapDemo {
    pub fn new(cx: &mut Context<Gallery>) -> Self {
        let map = cx.new(|cx| {
            let mut map = MapView::new(cx);
            map.set_overlays(sample_overlays(), cx);
            map.set_backdrop(Some(land_mask_backdrop()), cx);
            // Start on the sample overlays; World shows the whole map.
            map.fit(IBERIA, cx);
            map
        });
        let changes = cx.observe(&map, |_, _, cx| cx.notify());
        Self {
            map,
            _changes: changes,
        }
    }
}

/// A few cities in label slots, a line, an area, a search box and a search
/// circle.
pub fn sample_overlays() -> Vec<OverlayLayer> {
    vec![
        OverlayLayer::new(
            "area",
            OverlayShape::Area(vec![vec![
                LonLat::new(-9.5, 42.1),
                LonLat::new(-6.2, 42.0),
                LonLat::new(-6.9, 37.2),
                LonLat::new(-8.9, 37.0),
                LonLat::new(-9.4, 39.4),
            ]]),
            OverlayColour::Muted,
        ),
        OverlayLayer::new(
            "search-box",
            OverlayShape::SearchBox(GeoBox::new(-1.2, 38.0, 3.4, 42.9)),
            OverlayColour::Selection,
        ),
        OverlayLayer::new(
            "search-circle",
            OverlayShape::SearchCircle {
                centre: LonLat::new(-3.70, 40.42),
                metres: 120_000.,
            },
            OverlayColour::Selection,
        ),
        OverlayLayer::new(
            "route",
            OverlayShape::Line(vec![
                LonLat::new(-9.14, 38.72),
                LonLat::new(-3.70, 40.42),
                LonLat::new(-0.88, 41.65),
                LonLat::new(2.17, 41.39),
            ]),
            OverlayColour::LabelSlot(1),
        ),
        OverlayLayer::new(
            "capitals",
            OverlayShape::Points(vec![
                LonLat::new(-3.70, 40.42),
                LonLat::new(-9.14, 38.72),
                LonLat::new(2.35, 48.86),
                LonLat::new(-0.13, 51.51),
            ]),
            OverlayColour::LabelSlot(0),
        ),
        OverlayLayer::new(
            "ports",
            OverlayShape::Points(vec![
                LonLat::new(2.17, 41.39),
                LonLat::new(-5.35, 36.14),
                LonLat::new(-8.61, 41.15),
            ]),
            OverlayColour::LabelSlot(3),
        ),
        OverlayLayer::new(
            "far",
            OverlayShape::Points(vec![
                LonLat::new(-74.0, 40.71),
                LonLat::new(139.69, 35.69),
                LonLat::new(178.44, -18.14),
            ]),
            OverlayColour::LabelSlot(2),
        ),
    ]
}

/// The stand-in land: the 2-degree mask's runs, projected row by row.
fn land_mask_backdrop() -> BackdropPainter {
    Rc::new(paint_land_mask)
}

fn paint_land_mask(
    viewport: &Viewport,
    bounds: Bounds<Pixels>,
    theme: &Theme,
    window: &mut Window,
) {
    let mask = geo::land_mask();
    let cell = 360. / mask.width() as f64;
    let rows = 180. / mask.height() as f64;
    let world_left = viewport.world_to_screen(WorldPoint::new(0., 0.)).x;
    let offsets = viewport.copy_offsets(world_left, world_left + viewport.world_size());
    for row in 0..mask.height() {
        let north = 90. - row as f64 * rows;
        let top = viewport.world_to_screen(project(LonLat::new(0., north))).y;
        let bottom = viewport
            .world_to_screen(project(LonLat::new(0., north - rows)))
            .y;
        if bottom <= 0. || top >= viewport.height() || bottom - top < 0.01 {
            continue;
        }
        for (start, len) in mask.runs(row) {
            let west = -180. + start as f64 * cell;
            let left = viewport.world_to_screen(project(LonLat::new(west, 0.))).x;
            let right = viewport
                .world_to_screen(project(LonLat::new(west + len as f64 * cell, 0.)))
                .x;
            for offset in &offsets {
                let (l, r) = (left + offset, right + offset);
                if r <= 0. || l >= viewport.width() {
                    continue;
                }
                window.paint_quad(fill(
                    Bounds::new(
                        bounds.origin + point(px(l as f32), px(top as f32)),
                        size(px((r - l) as f32), px((bottom - top) as f32)),
                    ),
                    theme.m_land,
                ));
            }
        }
    }
}

/// The section: the element, the Fit buttons and the readout.
pub fn map(gallery: &mut Gallery, _: &mut Window, cx: &mut Context<Gallery>) -> AnyElement {
    let theme = cx.theme().clone();
    let map = gallery.map.map.clone();
    let viewport = *map.read(cx).viewport();
    let centre = viewport.center_lonlat();
    let readout = format!(
        "zoom {:.2} · centre {:.2}°, {:.2}°",
        viewport.zoom(),
        centre.lat,
        centre.lon
    );
    let fit = |id: &'static str, label: &'static str, bbox: GeoBox| {
        let map = map.clone();
        div()
            .debug_selector(move || id.to_owned())
            .child(Button::new(id, label).on_click(move |_, _, cx| {
                map.update(cx, |map, cx| map.fit(bbox, cx));
            }))
    };
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(div().text_color(theme.muted).child(CAPTION.text(
            "Drag to pan, scroll or pinch to zoom. The land is the 2-degree \
                     locator mask, a stand-in drawn only here: the basemap layers \
                     arrive with issue #333.",
        )))
        .child(
            div()
                .w(px(MAP_SIZE.0))
                .h(px(MAP_SIZE.1))
                .flex_none()
                .rounded(px(4.))
                .overflow_hidden()
                .border_1()
                .border_color(theme.line_strong)
                .child(map.clone()),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(fit("map-fit-world", "World", GeoBox::WORLD))
                .child(fit("map-fit-iberia", "Iberia", IBERIA))
                .child(
                    SMALL
                        .apply(div())
                        .font_family(MONO.face.family())
                        .text_color(theme.muted)
                        .child(readout),
                ),
        )
        .into_any_element()
}
