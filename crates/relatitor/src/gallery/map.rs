//! The gallery's map element section (issues #48 and #333): the element over
//! the real Natural Earth basemap, with sample overlays, buttons for the views
//! the design brief draws (the world, a continent, a country, a metro area)
//! and a readout of the zoom, the centre and the tier drawn.
//!
//! With `RELATITOR_GALLERY_MEASURE` set the section runs a
//! scripted pan and zoom as soon as it is drawn: a pan across the world at
//! the smallest zoom, a pan over Europe at zoom 6, and a zoom from the world
//! to zoom 8. It changes the viewport once a frame and prints one line per
//! phase, `MAP frame_ms zoom=<z> p50=.. p95=.. max=.. frames=..`. Each phase
//! waits, unmeasured, until the tier and zoom it starts on have been built.
//! Unlike the lists' measure, this one also runs in a release build, since
//! frame times of an unoptimized build say little about drawing paths.
//!
//! With `RELATITOR_GALLERY_MAP_VIEW` set to `world`, `europe`, `portugal` or
//! `bay-area` (debug builds only) the section starts on that view instead of
//! Iberia, for captures of the window.

use std::time::{Duration, Instant};

use gpui::{AnyElement, Context, Entity, Subscription, Window, div, prelude::*, px};
use relatitor_core::basemap::projection::{GeoBox, LonLat};
use relatitor_core::basemap::tiers::tier_for_zoom;

use crate::theme::ActiveTheme;
use crate::typography::{CAPTION, MONO, SMALL};
use crate::ui::button::Button;
use crate::ui::map::MapView;
use crate::ui::map::overlay::{OverlayColour, OverlayLayer, OverlayShape};

use super::Gallery;
use super::lists::FrameStats;

/// The element's size in the gallery.
pub const MAP_SIZE: (f32, f32) = (640., 360.);

/// Spain and Portugal, where the sample overlays are.
pub const IBERIA: GeoBox = GeoBox::new(-10., 35.8, 4.4, 44.);
/// Europe, a continent.
pub const EUROPE: GeoBox = GeoBox::new(-25., 34., 45., 71.);
/// Portugal, a country.
pub const PORTUGAL: GeoBox = GeoBox::new(-9.6, 36.9, -6.1, 42.2);
/// The San Francisco Bay Area, a metro area with counties and roads.
pub const BAY_AREA: GeoBox = GeoBox::new(-122.75, 37.2, -121.75, 38.05);

/// The views the buttons and `RELATITOR_GALLERY_MAP_VIEW` show: the name
/// the variable takes, the button's id, its label and the box it fits.
pub const VIEWS: [(&str, &str, &str, GeoBox); 5] = [
    ("world", "map-fit-world", "World", GeoBox::WORLD),
    ("europe", "map-fit-europe", "Europe", EUROPE),
    ("iberia", "map-fit-iberia", "Iberia", IBERIA),
    ("portugal", "map-fit-portugal", "Portugal", PORTUGAL),
    ("bay-area", "map-fit-bay-area", "Bay Area", BAY_AREA),
];

/// How many frames each pan phase moves for.
const PAN_FRAMES: usize = 180;
/// How many frames the zoom phase takes from the world to zoom 8.
const ZOOM_FRAMES: usize = 240;
/// The longest a phase waits for its starting tier, unmeasured.
const SETTLE_FOR: Duration = Duration::from_secs(20);

/// One phase of the scripted pan and zoom.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Phase {
    /// Pan east across the whole world at the smallest zoom.
    WorldPan,
    /// Pan east over Europe at zoom 6.
    EuropePan,
    /// Zoom from the smallest zoom to 8 over Europe.
    Zoom,
}

impl Phase {
    fn frames(self) -> usize {
        match self {
            Phase::WorldPan | Phase::EuropePan => PAN_FRAMES,
            Phase::Zoom => ZOOM_FRAMES,
        }
    }

    /// The label of the phase's zoom in the printed line.
    fn zoom_label(self) -> &'static str {
        match self {
            Phase::WorldPan => "world",
            Phase::EuropePan => "6",
            Phase::Zoom => "0-8",
        }
    }

    /// The view at frame `i` of the phase: a centre and a zoom (a zoom below
    /// the view's smallest is raised to it).
    fn view(self, i: usize) -> (LonLat, f64) {
        let t = i as f64 / self.frames() as f64;
        match self {
            Phase::WorldPan => (LonLat::new(-180. + 360. * t, 0.), 0.),
            Phase::EuropePan => (LonLat::new(-5. + 25. * t, 47.), 6.),
            Phase::Zoom => (LonLat::new(10., 48.), 8. * t),
        }
    }

    fn next(self) -> Option<Phase> {
        match self {
            Phase::WorldPan => Some(Phase::EuropePan),
            Phase::EuropePan => Some(Phase::Zoom),
            Phase::Zoom => None,
        }
    }
}

/// The scripted pan and zoom while it runs.
struct Measuring {
    phase: Phase,
    /// The frame of the phase; 0 while it waits for its tier.
    frame: usize,
    settling_since: Instant,
    last_frame: Instant,
    intervals: Vec<f32>,
}

impl Measuring {
    fn start(phase: Phase) -> Self {
        let now = Instant::now();
        Self {
            phase,
            frame: 0,
            settling_since: now,
            last_frame: now,
            intervals: Vec::new(),
        }
    }
}

/// The map and the subscription that redraws the readout when it changes.
pub struct MapDemo {
    pub map: Entity<MapView>,
    measuring: Option<Measuring>,
    /// The printed result of each finished phase.
    results: Vec<String>,
    _changes: Subscription,
}

/// Whether the environment asks for the scripted pan and zoom, in any build.
fn measure_on_open() -> bool {
    std::env::var_os("RELATITOR_GALLERY_MEASURE").is_some()
}

/// The view the environment asks the section to start on.
fn start_view() -> GeoBox {
    let asked = if cfg!(debug_assertions) {
        std::env::var("RELATITOR_GALLERY_MAP_VIEW").ok()
    } else {
        None
    };
    asked
        .and_then(|name| VIEWS.iter().find(|view| view.0 == name.trim()))
        .map_or(IBERIA, |view| view.3)
}

impl MapDemo {
    pub fn new(cx: &mut Context<Gallery>) -> Self {
        let map = cx.new(|cx| {
            let mut map = MapView::new(cx);
            map.set_overlays(sample_overlays(), cx);
            // Start on the sample overlays; World shows the whole map.
            map.fit(start_view(), cx);
            map
        });
        let changes = cx.observe(&map, |_, _, cx| cx.notify());
        Self {
            map,
            measuring: measure_on_open().then(|| Measuring::start(Phase::WorldPan)),
            results: Vec::new(),
            _changes: changes,
        }
    }

    /// Called once a frame while measuring: waits for the phase's tier, then
    /// records the time since the last frame and moves the view on.
    fn measure_frame(&mut self, window: &mut Window, cx: &mut Context<Gallery>) {
        let Some(m) = self.measuring.as_mut() else {
            return;
        };
        let now = Instant::now();
        if m.frame == 0 {
            let (centre, zoom) = m.phase.view(0);
            self.map
                .update(cx, |map, cx| map.set_view(centre, zoom, cx));
            let ready = self.map.read(cx).basemap_ready();
            if !ready && now.duration_since(m.settling_since) < SETTLE_FOR {
                window.request_animation_frame();
                return;
            }
            m.frame = 1;
            m.last_frame = now;
            window.request_animation_frame();
            return;
        }
        m.intervals
            .push(now.duration_since(m.last_frame).as_secs_f32() * 1000.);
        m.last_frame = now;
        if m.frame >= m.phase.frames() {
            if let Some(stats) = FrameStats::from_intervals(&m.intervals) {
                let line = format!(
                    "MAP frame_ms zoom={} p50={:.1} p95={:.1} max={:.1} frames={}",
                    m.phase.zoom_label(),
                    stats.p50,
                    stats.p95,
                    stats.max,
                    stats.frames
                );
                println!("{line}");
                self.results.push(line);
            }
            self.measuring = m.phase.next().map(Measuring::start);
            window.request_animation_frame();
            return;
        }
        let (centre, zoom) = m.phase.view(m.frame);
        m.frame += 1;
        self.map
            .update(cx, |map, cx| map.set_view(centre, zoom, cx));
        window.request_animation_frame();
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

/// The section: the element, the view buttons and the readout.
pub fn map(gallery: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) -> AnyElement {
    gallery.map.measure_frame(window, cx);
    let theme = cx.theme().clone();
    let map = gallery.map.map.clone();
    let (viewport, drawn) = {
        let m = map.read(cx);
        (
            *m.viewport(),
            m.basemap_geometry().map(|g| (g.tier, g.zoom)),
        )
    };
    let centre = viewport.center_lonlat();
    let tier = match drawn {
        Some((tier, zoom)) => format!("tier {} at zoom {zoom}", tier.letter()),
        None => format!("loading tier {}", tier_for_zoom(viewport.zoom()).letter()),
    };
    let readout = format!(
        "zoom {:.2} · centre {:.2}°, {:.2}° · {tier}",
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
    let results = gallery.map.results.clone();
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(div().text_color(theme.muted).child(CAPTION.text(
            "Drag to pan, scroll or pinch to zoom. The basemap is Natural \
             Earth 1:10m, drawn from the tiers shipped in the app.",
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
            div().flex().items_center().gap_2().children(
                VIEWS
                    .iter()
                    .map(|&(_, id, label, bbox)| fit(id, label, bbox)),
            ),
        )
        .child(
            SMALL
                .apply(div())
                .font_family(MONO.face.family())
                .text_color(theme.muted)
                .child(readout),
        )
        .children(results.into_iter().map(|line| {
            SMALL
                .apply(div())
                .font_family(MONO.face.family())
                .text_color(theme.muted)
                .child(line)
        }))
        .into_any_element()
}
