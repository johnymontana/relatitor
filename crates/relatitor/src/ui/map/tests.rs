//! The map element driven headless through GPUI's test platform: scroll,
//! drag, pinch and the buttons, and the overlays following their map
//! coordinates.

use gpui::{
    Modifiers, MouseButton, PinchEvent, ScrollDelta, ScrollEvent, TestAppContext, TouchPhase,
    VisualTestContext, size,
};
use relatitor_core::basemap::viewport::MAX_ZOOM;
use relatitor_core::settings::ThemeChoice;

use super::overlay::{OverlayColour, OverlayLayer, OverlayShape};
use super::*;
use crate::theme;

const MADRID: LonLat = LonLat::new(-3.70, 40.42);
const LISBON: LonLat = LonLat::new(-9.14, 38.72);
const IBERIA: GeoBox = GeoBox::new(-10., 36., 4., 44.);

fn open(cx: &mut TestAppContext) -> (Entity<MapView>, &mut VisualTestContext) {
    cx.update(|cx| {
        theme::init_for_tests(ThemeChoice::Dark, cx);
        crate::ui::init(cx);
    });
    let (map, cx) = cx.add_window_view(|_, cx| MapView::new(cx));
    cx.simulate_resize(size(px(800.), px(500.)));
    cx.run_until_parked();
    map.update(cx, |map, cx| {
        map.set_overlays(
            vec![OverlayLayer::new(
                "cities",
                OverlayShape::Points(vec![MADRID, LISBON]),
                OverlayColour::LabelSlot(0),
            )],
            cx,
        )
    });
    cx.run_until_parked();
    (map, cx)
}

fn viewport(map: &Entity<MapView>, cx: &mut VisualTestContext) -> Viewport {
    map.read_with(cx, |map, _| *map.viewport())
}

fn origin(map: &Entity<MapView>, cx: &mut VisualTestContext) -> Point<Pixels> {
    map.read_with(cx, |map, _| {
        map.bounds().expect("the map is painted").origin
    })
}

fn window_point(
    map: &Entity<MapView>,
    s: ScreenPoint,
    cx: &mut VisualTestContext,
) -> Point<Pixels> {
    origin(map, cx) + point(px(s.x as f32), px(s.y as f32))
}

/// The point markers are painted where the viewport puts their positions.
fn assert_points_follow(map: &Entity<MapView>, cx: &mut VisualTestContext) {
    let v = viewport(map, cx);
    let painted = map.read_with(cx, |map, _| map.painted_points());
    assert_eq!(painted.len(), 2);
    for (p, at) in [MADRID, LISBON].into_iter().zip(painted) {
        let expected = window_point(map, v.lonlat_to_screen(p), cx);
        assert!(
            (at.x - expected.x).abs() < px(0.01) && (at.y - expected.y).abs() < px(0.01),
            "{p:?} painted at {at:?}, expected {expected:?}"
        );
    }
}

fn close(a: f64, b: f64, eps: f64) -> bool {
    (a - b).abs() <= eps
}

#[gpui::test]
fn the_map_takes_its_size_from_layout_and_shows_the_world(cx: &mut TestAppContext) {
    let (map, cx) = open(cx);
    let v = viewport(&map, cx);
    let bounds = map.read_with(cx, |m, _| m.bounds().unwrap());
    assert!(close(
        v.width(),
        f64::from(bounds.size.width / px(1.)),
        1e-6
    ));
    assert!(close(
        v.height(),
        f64::from(bounds.size.height / px(1.)),
        1e-6
    ));
    // The world fills the view's height: the test window was resized after
    // the first layout, and a resize keeps the zoom unless it must rise.
    assert!(v.zoom() >= v.min_zoom() - 1e-12);
    assert!(v.world_size() >= v.height() - 1e-9);
    assert_points_follow(&map, cx);
}

#[gpui::test]
fn scrolling_zooms_about_the_pointer(cx: &mut TestAppContext) {
    let (map, cx) = open(cx);
    map.update(cx, |map, cx| map.fit(IBERIA, cx));
    cx.run_until_parked();
    let at = ScreenPoint::new(250., 180.);
    let before = viewport(&map, cx);
    let under = before.screen_to_lonlat(at);
    let position = window_point(&map, at, cx);
    cx.simulate_event(ScrollEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(0.), px(60.))),
        ..Default::default()
    });
    cx.run_until_parked();
    let after = viewport(&map, cx);
    assert!(
        close(after.zoom(), before.zoom() + 0.6, 1e-9),
        "{}",
        after.zoom()
    );
    let still = after.lonlat_to_screen(under);
    assert!(
        close(still.x, at.x, 1e-6) && close(still.y, at.y, 1e-6),
        "{still:?}"
    );
    assert_points_follow(&map, cx);
    // Scrolling the other way zooms out, and a wheel's lines count too.
    cx.simulate_event(ScrollEvent {
        position,
        delta: ScrollDelta::Lines(point(0., -2.)),
        ..Default::default()
    });
    cx.run_until_parked();
    assert!(viewport(&map, cx).zoom() < after.zoom());
    assert_points_follow(&map, cx);
}

#[gpui::test]
fn a_pinch_zooms_about_its_centre(cx: &mut TestAppContext) {
    let (map, cx) = open(cx);
    map.update(cx, |map, cx| map.fit(IBERIA, cx));
    cx.run_until_parked();
    let at = ScreenPoint::new(400., 300.);
    let before = viewport(&map, cx);
    let under = before.screen_to_lonlat(at);
    let position = window_point(&map, at, cx);
    cx.simulate_event(PinchEvent {
        position,
        delta: 1.0,
        modifiers: Modifiers::none(),
        phase: TouchPhase::Moved,
    });
    cx.run_until_parked();
    let after = viewport(&map, cx);
    assert!(close(after.zoom(), before.zoom() + 1., 1e-9));
    let still = after.lonlat_to_screen(under);
    assert!(close(still.x, at.x, 1e-6) && close(still.y, at.y, 1e-6));
}

#[gpui::test]
fn dragging_pans_the_map(cx: &mut TestAppContext) {
    let (map, cx) = open(cx);
    map.update(cx, |map, cx| map.fit(IBERIA, cx));
    cx.run_until_parked();
    let before = viewport(&map, cx);
    let madrid_before = before.lonlat_to_screen(MADRID);
    let start = window_point(&map, ScreenPoint::new(300., 250.), cx);
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(
        start + point(px(20.), px(10.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    cx.simulate_mouse_move(
        start + point(px(50.), px(-30.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    cx.simulate_mouse_up(
        start + point(px(50.), px(-30.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    cx.run_until_parked();
    let after = viewport(&map, cx);
    let madrid_after = after.lonlat_to_screen(MADRID);
    assert!(
        close(madrid_after.x, madrid_before.x + 50., 1e-6),
        "{madrid_after:?}"
    );
    assert!(
        close(madrid_after.y, madrid_before.y - 30., 1e-6),
        "{madrid_after:?}"
    );
    assert_eq!(after.zoom(), before.zoom());
    assert_points_follow(&map, cx);
    // With the button up, moving the pointer no longer pans.
    cx.simulate_mouse_move(start, None, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(viewport(&map, cx), after);
}

fn click(selector: &'static str, cx: &mut VisualTestContext) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(bounds.center(), Modifiers::none());
    cx.run_until_parked();
}

#[gpui::test]
fn the_buttons_zoom_and_fit(cx: &mut TestAppContext) {
    let (map, cx) = open(cx);
    let start = viewport(&map, cx);
    click("map-zoom-in", cx);
    let zoomed = viewport(&map, cx);
    assert!(close(zoomed.zoom(), start.zoom() + 1., 1e-9));
    assert_eq!(zoomed.center(), start.center());
    assert_points_follow(&map, cx);
    click("map-zoom-out", cx);
    assert!(close(viewport(&map, cx).zoom(), start.zoom(), 1e-9));
    // A click on a button does not drag the map.
    assert_eq!(viewport(&map, cx).center(), start.center());
    // Fit shows the overlays: Madrid and Lisbon, close together, zoom in.
    click("map-fit", cx);
    let fitted = viewport(&map, cx);
    assert!(fitted.zoom() > 5., "{}", fitted.zoom());
    for p in [MADRID, LISBON] {
        let s = fitted.lonlat_to_screen(p);
        assert!(
            s.x >= FIT_PADDING - 1e-6
                && s.x <= fitted.width() - FIT_PADDING + 1e-6
                && s.y >= FIT_PADDING - 1e-6
                && s.y <= fitted.height() - FIT_PADDING + 1e-6,
            "{p:?} at {s:?}"
        );
    }
    assert_points_follow(&map, cx);
    // A fit box set by the owner wins over the overlays.
    map.update(cx, |map, _| map.set_fit_box(Some(GeoBox::WORLD)));
    click("map-fit", cx);
    let v = viewport(&map, cx);
    assert!(close(v.zoom(), v.min_zoom(), 1e-12));
}

#[gpui::test]
fn zoom_stops_at_the_largest(cx: &mut TestAppContext) {
    let (map, cx) = open(cx);
    for _ in 0..12 {
        click("map-zoom-in", cx);
    }
    assert_eq!(viewport(&map, cx).zoom(), MAX_ZOOM);
}

#[gpui::test]
fn resizing_keeps_the_centre_and_the_overlays_on_their_places(cx: &mut TestAppContext) {
    let (map, cx) = open(cx);
    map.update(cx, |map, cx| map.fit(IBERIA, cx));
    cx.run_until_parked();
    let before = viewport(&map, cx);
    cx.simulate_resize(size(px(1000.), px(700.)));
    cx.run_until_parked();
    let after = viewport(&map, cx);
    assert_eq!(after.center(), before.center());
    assert!(close(after.width(), 1000., 1e-6), "{}", after.width());
    assert!(close(after.height(), 700., 1e-6), "{}", after.height());
    assert_points_follow(&map, cx);
}

#[gpui::test]
fn a_fit_before_layout_waits_for_the_size(cx: &mut TestAppContext) {
    cx.update(|cx| {
        theme::init_for_tests(ThemeChoice::Light, cx);
        crate::ui::init(cx);
    });
    let (map, cx) = cx.add_window_view(|_, cx| {
        let mut map = MapView::new(cx);
        map.fit(IBERIA, cx);
        map
    });
    cx.run_until_parked();
    let v = viewport(&map, cx);
    for corner in [LonLat::new(-10., 44.), LonLat::new(4., 36.)] {
        let s = v.lonlat_to_screen(corner);
        assert!(s.x >= FIT_PADDING - 1e-6 && s.x <= v.width() - FIT_PADDING + 1e-6);
        assert!(s.y >= FIT_PADDING - 1e-6 && s.y <= v.height() - FIT_PADDING + 1e-6);
    }
}

#[test]
fn the_graticule_closes_up_as_the_map_zooms_in() {
    assert_eq!(graticule_step(0.), 30.);
    assert_eq!(graticule_step(3.), 10.);
    assert_eq!(graticule_step(5.), 5.);
    assert_eq!(graticule_step(8.), 1.);
}
