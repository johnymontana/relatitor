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

/// Draws until the basemap the view wants has been built.
fn settle_basemap(map: &Entity<MapView>, cx: &mut VisualTestContext) {
    for _ in 0..50 {
        cx.run_until_parked();
        if map.read_with(cx, |m, _| m.basemap_ready()) {
            // One more frame paints it.
            map.update(cx, |_, cx| cx.notify());
            cx.run_until_parked();
            return;
        }
        map.update(cx, |_, cx| cx.notify());
    }
    panic!("the basemap never became ready");
}

#[gpui::test]
fn the_tier_follows_the_zoom(cx: &mut TestAppContext) {
    use relatitor_core::basemap::tiers::TierId;
    let (map, cx) = open(cx);
    settle_basemap(&map, cx);
    let tier = |cx: &mut VisualTestContext| {
        map.read_with(cx, |m, _| m.basemap_geometry().map(|g| (g.tier, g.zoom)))
    };
    assert_eq!(tier(cx).map(|t| t.0), Some(TierId::A));
    for (zoom, want) in [(3.5, TierId::B), (6.2, TierId::C), (2.9, TierId::A)] {
        map.update(cx, |m, cx| m.set_view(LonLat::new(10., 48.), zoom, cx));
        settle_basemap(&map, cx);
        let v = viewport(&map, cx);
        assert!(close(v.zoom(), zoom, 1e-9), "{}", v.zoom());
        assert_eq!(
            tier(cx),
            Some((want, zoom.floor() as i32)),
            "at zoom {zoom}"
        );
    }
}

#[gpui::test]
fn labels_never_overlap_each_other_or_the_data(cx: &mut TestAppContext) {
    let (map, cx) = open(cx);
    for (centre, zoom) in [
        (LonLat::new(0., 20.), 1.),
        (LonLat::new(10., 48.), 4.),
        (LonLat::new(-3.7, 40.4), 6.5),
    ] {
        map.update(cx, |m, cx| m.set_view(centre, zoom, cx));
        settle_basemap(&map, cx);
        let labels = map.read_with(cx, |m, _| m.painted_labels());
        assert!(!labels.is_empty(), "no labels at zoom {zoom}");
        let v = viewport(&map, cx);
        let occupied = map.read_with(cx, |m, _| occupied_rects(m.overlays(), &v));
        for (n, a) in labels.iter().enumerate() {
            assert!(
                a.rect[0] >= 0.
                    && a.rect[1] >= 0.
                    && a.rect[2] <= v.width()
                    && a.rect[3] <= v.height(),
                "{a:?} leaves the view"
            );
            for b in &labels[n + 1..] {
                assert!(
                    !relatitor_core::basemap::labels::overlaps(a.rect, b.rect, 0.),
                    "{a:?} overlaps {b:?}"
                );
            }
            for o in &occupied {
                assert!(
                    !relatitor_core::basemap::labels::overlaps(a.rect, *o, 0.),
                    "{a:?} covers a data point at {o:?}"
                );
            }
        }
    }
    // Country names at world view, none from tier C.
    map.update(cx, |m, cx| m.set_view(LonLat::new(0., 20.), 1., cx));
    settle_basemap(&map, cx);
    let labels = map.read_with(cx, |m, _| m.painted_labels());
    assert!(labels.iter().any(|l| l.country), "{labels:?}");
    map.update(cx, |m, cx| m.set_view(LonLat::new(-3.7, 40.4), 6.5, cx));
    settle_basemap(&map, cx);
    let labels = map.read_with(cx, |m, _| m.painted_labels());
    assert!(labels.iter().all(|l| !l.country), "{labels:?}");
}

#[gpui::test]
fn the_scale_bar_reads_round_distances(cx: &mut TestAppContext) {
    let (map, cx) = open(cx);
    for (units, lat, zoom, label) in [
        (ScaleUnits::Metric, 0., 2., "2,000 km"),
        (ScaleUnits::Metric, 40.4, 6., "100 km"),
        (ScaleUnits::Metric, 40.4, 8., "20 km"),
        (ScaleUnits::Imperial, 0., 2., "2,000 mi"),
        (ScaleUnits::Imperial, 40.4, 6., "100 mi"),
        (ScaleUnits::Imperial, 40.4, 8., "20 mi"),
    ] {
        map.update(cx, |m, cx| {
            m.scale_units = units;
            m.set_view(LonLat::new(-3.7, lat), zoom, cx);
        });
        cx.run_until_parked();
        assert_eq!(
            map.read_with(cx, |m, _| m.painted_scale()).as_deref(),
            Some(label),
            "at zoom {zoom}"
        );
    }
}

#[gpui::test]
fn culling_keeps_only_what_is_in_view(cx: &mut TestAppContext) {
    use relatitor_core::basemap::geometry::{LayerRole, frame};
    let (map, cx) = open(cx);
    // The smallest zoom: the whole world fills the view's height.
    map.update(cx, |m, cx| m.set_view(LonLat::new(0., 0.), 0., cx));
    settle_basemap(&map, cx);
    let world = viewport(&map, cx);
    let g = map.read_with(cx, |m, _| m.basemap_geometry()).unwrap();
    let f = frame(&g, &world);
    let built = g.layer(LayerRole::Land).unwrap().shapes.len();
    let shown = f.layer(LayerRole::Land).unwrap().shapes;
    assert!(shown >= built, "{shown} of {built} at {world:?}");
    map.update(cx, |m, cx| m.set_view(LonLat::new(10., 48.), 6., cx));
    settle_basemap(&map, cx);
    let europe = viewport(&map, cx);
    let g = map.read_with(cx, |m, _| m.basemap_geometry()).unwrap();
    let f = frame(&g, &europe);
    let land = f.layer(LayerRole::Land).unwrap().shapes;
    let all = g.layer(LayerRole::Land).unwrap().shapes.len();
    assert!(land > 3 && land * 4 < all, "{land} of {all}");
}

/// Issue #49: hovering and clicking a dot of a Dots layer tells the owner
/// which dot; a drag is not a click.
#[gpui::test]
fn hover_and_click_name_the_dot_under_the_pointer(cx: &mut TestAppContext) {
    use super::overlay::Dot;
    use std::cell::RefCell;
    use std::rc::Rc;
    let (map, cx) = open(cx);
    let dot = |at: LonLat, radius: f32| Dot {
        area: false,
        at,
        radius,
        faded: false,
        selected: false,
    };
    let small = LonLat::new(MADRID.lon + 0.15, MADRID.lat);
    map.update(cx, |map, cx| {
        map.set_overlays(
            vec![OverlayLayer::new(
                "places",
                // A large dot at Madrid with a small one beside it, on top.
                OverlayShape::Dots(vec![dot(MADRID, 14.), dot(small, 4.), dot(LISBON, 6.)]),
                OverlayColour::LabelSlot(0),
            )],
            cx,
        );
        map.fit(IBERIA, cx);
    });
    cx.run_until_parked();
    let events: Rc<RefCell<Vec<MapEvent>>> = Rc::default();
    let seen = events.clone();
    let _subscription = cx.update(|_, cx| {
        cx.subscribe(&map, move |_, event: &MapEvent, _| {
            seen.borrow_mut().push(event.clone())
        })
    });
    let v = viewport(&map, cx);
    let at_small = window_point(&map, v.lonlat_to_screen(small), cx);
    let at_lisbon = window_point(&map, v.lonlat_to_screen(LISBON), cx);
    let at_madrid_edge =
        window_point(&map, v.lonlat_to_screen(MADRID), cx) - point(px(10.), px(0.));
    let away = window_point(&map, v.lonlat_to_screen(LonLat::new(0., 37.)), cx);

    // Hover: the small dot inside the large one is on top.
    cx.simulate_mouse_move(at_small, None, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        map.read_with(cx, |m, _| m.hovered().cloned()),
        Some(("places".into(), 1))
    );
    cx.simulate_mouse_move(at_madrid_edge, None, Modifiers::none());
    cx.simulate_mouse_move(away, None, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        *events.borrow(),
        [
            MapEvent::Hover(Some(("places".into(), 1))),
            MapEvent::Hover(Some(("places".into(), 0))),
            MapEvent::Hover(None),
        ]
    );
    events.borrow_mut().clear();

    // Click: on Lisbon's dot, then on the sea.
    cx.simulate_click(at_lisbon, Modifiers::none());
    cx.run_until_parked();
    cx.simulate_click(away, Modifiers::none());
    cx.run_until_parked();
    let clicks: Vec<MapEvent> = events
        .borrow()
        .iter()
        .filter(|e| matches!(e, MapEvent::Click(_)))
        .cloned()
        .collect();
    assert_eq!(
        clicks,
        [
            MapEvent::Click(Some(("places".into(), 2))),
            MapEvent::Click(None)
        ]
    );
    events.borrow_mut().clear();

    // A drag that starts on a dot pans and is not a click.
    let before = viewport(&map, cx);
    cx.simulate_mouse_down(at_lisbon, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(
        at_lisbon + point(px(40.), px(0.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    cx.simulate_mouse_up(
        at_lisbon + point(px(40.), px(0.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    cx.run_until_parked();
    assert_ne!(viewport(&map, cx), before);
    assert!(
        !events
            .borrow()
            .iter()
            .any(|e| matches!(e, MapEvent::Click(_))),
        "{:?}",
        events.borrow()
    );
}

#[test]
fn the_graticule_closes_up_as_the_map_zooms_in() {
    assert_eq!(graticule_step(0.), 30.);
    assert_eq!(graticule_step(3.), 10.);
    assert_eq!(graticule_step(5.), 5.);
    assert_eq!(graticule_step(8.), 1.);
}

/// Issue #50: Escape cancels a drawing only in the map's own key context.
#[test]
fn escape_is_bound_only_in_the_map_context() {
    let bindings = key_bindings();
    assert_eq!(bindings.len(), 1);
    assert_eq!(
        bindings[0].predicate().expect("a context").to_string(),
        CONTEXT
    );
}

/// Issue #50: with the Box tool a drag draws instead of panning, a drag over
/// the antimeridian onto the next copy of the world gives a box that crosses
/// it, a click still clicks, and Escape drops a drawing under way.
#[gpui::test]
fn the_box_tool_draws_across_the_antimeridian(cx: &mut TestAppContext) {
    use std::cell::RefCell;

    let (map, cx) = open(cx);
    let events: Rc<RefCell<Vec<MapEvent>>> = Rc::default();
    let seen = events.clone();
    let _subscription = cx.update(|_, cx| {
        cx.subscribe(&map, move |_, event: &MapEvent, _| {
            seen.borrow_mut().push(event.clone())
        })
    });
    map.update(cx, |map, cx| {
        map.set_tool(MapTool::Box, cx);
        map.fit(GeoBox::new(140., -30., -140., 40.), cx);
    });
    cx.run_until_parked();
    let before = viewport(&map, cx);
    // 150° east, and 60° further east: 150° west, past the antimeridian.
    let start = before.lonlat_to_screen(LonLat::new(150., -20.));
    let end = ScreenPoint::new(
        start.x + before.world_size() / 6.,
        before.lonlat_to_screen(LonLat::new(-150., 30.)).y,
    );
    let from = window_point(&map, start, cx);
    let to = window_point(&map, end, cx);
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert!(map.read_with(cx, |m, _| m.is_drawing()));
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    // The map did not pan.
    assert_eq!(viewport(&map, cx).center(), before.center());
    let drawn = events.borrow().clone();
    let [MapEvent::AreaChanged(Shape::Box(b))] = drawn.as_slice() else {
        panic!("{drawn:?}");
    };
    assert!(b.crosses_antimeridian(), "{b:?}");
    assert!(
        close(b.west, 150., 0.5) && close(b.east, -150., 0.5),
        "{b:?}"
    );
    assert!(
        close(b.south, -20., 0.5) && close(b.north, 30., 0.5),
        "{b:?}"
    );
    assert_eq!(map.read_with(cx, |m, _| m.area()), Some(Shape::Box(*b)));
    events.borrow_mut().clear();

    // A click with the Box tool is still a click, and draws nothing.
    cx.simulate_click(from, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(*events.borrow(), [MapEvent::Click(None)]);
    events.borrow_mut().clear();

    // Escape mid-drag: the area goes back to the one set (none here).
    map.update(cx, |map, cx| map.set_area(None, cx));
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(*events.borrow(), [MapEvent::AreaCancelled]);
    assert_eq!(map.read_with(cx, |m, _| m.area()), None);
    assert!(!map.read_with(cx, |m, _| m.is_drawing()));
}

/// Issues #50 and #51 together: a line and a search area show at once; with
/// the Select tool hover and click name the line under the pointer, and with
/// the Box tool a press-drag that starts on a line draws a box instead of
/// panning or clicking the line.
#[gpui::test]
fn lines_and_the_search_tools_share_the_map(cx: &mut TestAppContext) {
    use super::overlay::ArcLine;
    use std::cell::RefCell;

    let (map, cx) = open(cx);
    let events: Rc<RefCell<Vec<MapEvent>>> = Rc::default();
    let seen = events.clone();
    let _subscription = cx.update(|_, cx| {
        cx.subscribe(&map, move |_, event: &MapEvent, _| {
            seen.borrow_mut().push(event.clone())
        })
    });
    // A search box in the south, clear of the line further north.
    let area = Shape::Box(GeoBox::new(-6., 36.5, -4., 37.5));
    map.update(cx, |map, cx| {
        map.set_overlays(
            vec![OverlayLayer::new(
                "lines",
                OverlayShape::Arcs(vec![ArcLine {
                    from: LISBON,
                    to: MADRID,
                    width: 6.,
                }]),
                OverlayColour::LabelSlot(0),
            )],
            cx,
        );
        map.set_area(Some(area.clone()), cx);
        map.fit(IBERIA, cx);
    });
    cx.run_until_parked();
    assert_eq!(map.read_with(cx, |m, _| m.area()), Some(area.clone()));
    let arcs = map.read_with(cx, |m, _| m.painted_arcs());
    let [(a, c, b)] = arcs.as_slice() else {
        panic!("{arcs:?}");
    };
    let mid = point(
        a.x * 0.25 + c.x * 0.5 + b.x * 0.25,
        a.y * 0.25 + c.y * 0.5 + b.y * 0.25,
    );

    // The Select tool: hover and click name the line.
    cx.simulate_mouse_move(mid, None, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        map.read_with(cx, |m, _| m.hovered().cloned()),
        Some(("lines".into(), 0))
    );
    cx.simulate_click(mid, Modifiers::none());
    cx.run_until_parked();
    let clicks: Vec<MapEvent> = events
        .borrow()
        .iter()
        .filter(|e| matches!(e, MapEvent::Click(_)))
        .cloned()
        .collect();
    assert_eq!(clicks, [MapEvent::Click(Some(("lines".into(), 0)))]);
    // A click on the line leaves the area as it was.
    assert_eq!(map.read_with(cx, |m, _| m.area()), Some(area));
    events.borrow_mut().clear();

    // The Box tool: a drag from the line draws a box; the map does not pan
    // and the line is not clicked.
    map.update(cx, |map, cx| map.set_tool(MapTool::Box, cx));
    let before = viewport(&map, cx);
    let to = mid + point(px(60.), px(40.));
    cx.simulate_mouse_down(mid, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert!(map.read_with(cx, |m, _| m.is_drawing()));
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(viewport(&map, cx).center(), before.center());
    let seen: Vec<MapEvent> = events
        .borrow()
        .iter()
        .filter(|e| !matches!(e, MapEvent::Hover(_)))
        .cloned()
        .collect();
    assert!(
        matches!(seen.as_slice(), [MapEvent::AreaChanged(Shape::Box(_))]),
        "{seen:?}"
    );
    // The line is still drawn with the new area.
    assert_eq!(map.read_with(cx, |m, _| m.overlays().len()), 1);
}

/// At world zoom both copies of the date line are visible. Each direction
/// has its own bend and each copy must anchor the tooltip where it was hit.
#[gpui::test]
fn hover_and_click_follow_both_copies_of_a_date_line_arc(cx: &mut TestAppContext) {
    use super::overlay::ArcLine;

    let (map, cx) = open(cx);
    let mut events = cx.events::<MapEvent, _>(&map);
    let a = LonLat::new(179., -40.);
    let b = LonLat::new(-179., 40.);
    map.update(cx, |map, cx| {
        map.set_view(LonLat::new(0., 0.), 1., cx);
        map.set_overlays(
            vec![OverlayLayer::new(
                "lines",
                OverlayShape::Arcs(vec![
                    ArcLine {
                        from: a,
                        to: b,
                        width: 2.,
                    },
                    ArcLine {
                        from: b,
                        to: a,
                        width: 2.,
                    },
                ]),
                OverlayColour::LabelSlot(0),
            )],
            cx,
        );
    });
    cx.run_until_parked();

    let v = viewport(&map, cx);
    let middle = v.width() / 2.;
    let y = v.height() / 2.;
    let bend = (v.lonlat_to_screen(a).y - v.lonlat_to_screen(b).y) * 0.1;
    for (arc, offset) in [(0, bend), (1, -bend)] {
        let target = Some(("lines".into(), arc));
        for seam in [middle - v.world_size() / 2., middle + v.world_size() / 2.] {
            let x = seam + offset;
            let at = window_point(&map, ScreenPoint::new(x, y), cx);
            cx.simulate_mouse_move(at, None, Modifiers::none());
            cx.run_until_parked();
            assert_eq!(events.try_recv(), Ok(MapEvent::Hover(target.clone())));
            let anchor = map.read_with(cx, |m, _| m.hover_anchor()).unwrap();
            assert!(close(anchor.x, x, 0.01), "{anchor:?} near {x}");
            cx.simulate_click(at, Modifiers::none());
            cx.run_until_parked();
            assert_eq!(events.try_recv(), Ok(MapEvent::Click(target.clone())));
        }
    }
    // Nothing crosses Greenwich.
    let centre = window_point(&map, ScreenPoint::new(middle, y), cx);
    cx.simulate_mouse_move(centre, None, Modifiers::none());
    cx.simulate_click(centre, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(events.try_recv(), Ok(MapEvent::Hover(None)));
    assert_eq!(events.try_recv(), Ok(MapEvent::Click(None)));
}

#[test]
fn the_label_halo_goes_round_at_its_radius() {
    let radius = 1.2_f32;
    let offsets = basemap::halo_offsets(radius);
    for (n, o) in offsets.iter().enumerate() {
        let (x, y) = (f32::from(o.x), f32::from(o.y));
        assert!(
            ((x * x + y * y).sqrt() - radius).abs() < 1e-3,
            "offset {n} at {o:?} is not {radius} away"
        );
        for p in &offsets[n + 1..] {
            assert!(
                (f32::from(p.x) - x).abs() > 1e-3 || (f32::from(p.y) - y).abs() > 1e-3,
                "{o:?} is repeated"
            );
        }
    }
    // Every direction is covered: the copies balance about the origin.
    let (sx, sy) = offsets.iter().fold((0., 0.), |(sx, sy), o| {
        (sx + f32::from(o.x), sy + f32::from(o.y))
    });
    assert!(sx.abs() < 1e-3 && sy.abs() < 1e-3, "{sx}, {sy}");
}

#[gpui::test]
fn the_halo_colour_does_not_move_the_labels(cx: &mut TestAppContext) {
    let (map, cx) = open(cx);
    for (centre, zoom) in [(LonLat::new(0., 20.), 1.), (LonLat::new(-3.7, 40.4), 6.5)] {
        map.update(cx, |m, cx| m.set_view(centre, zoom, cx));
        cx.update(|_, cx| theme::set_choice_unsaved(ThemeChoice::Dark, cx));
        settle_basemap(&map, cx);
        let dark = map.read_with(cx, |m, _| m.painted_labels());
        assert!(!dark.is_empty(), "no labels at zoom {zoom}");
        cx.update(|_, cx| theme::set_choice_unsaved(ThemeChoice::Light, cx));
        map.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        let light = map.read_with(cx, |m, _| m.painted_labels());
        assert_eq!(
            dark, light,
            "the labels moved with the theme at zoom {zoom}"
        );
    }
}
