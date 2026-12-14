//! The Map lens, headless (issue #49). No graph surface is made
//! (`SurfacePolicy::Never`), so these run on every platform in CI.
//!
//! The fixture tests open copies of `typed` and `lens` from `fixtures/out` in
//! a temporary folder. A missing fixture skips with a message unless
//! `RELATITOR_REQUIRE_FIXTURES=1`, as in CI.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, point, px, size};
use relatitor_core::explore::filter::PlaceWeight;
use relatitor_core::explore::map::Place;
use relatitor_core::settings::{Lens, ThemeChoice};
use relatitor_core::shell::{
    DatabaseId, DatabaseRef, DatabaseTab, OpenState, Selected, ShellLayout,
};

use super::bar::{basemap_words, count_words};
use super::side_panel::in_view_words;
use super::{Loaded, PLACES_LAYER, dots};
use crate::query_runner::POLL_INTERVAL;
use crate::shell::tabs::query::views::table::TableSelection;
use crate::shell::{Shell, SurfacePolicy, key_bindings};
use crate::theme;
use crate::ui;
use crate::ui::map::overlay::{OverlayColour, OverlayShape};

const PATIENCE: Duration = Duration::from_secs(60);

fn open_shell(
    choice: ThemeChoice,
    cx: &mut TestAppContext,
) -> (Entity<Shell>, &mut VisualTestContext) {
    cx.update(|cx| {
        theme::init_for_tests(choice, cx);
        ui::init(cx);
        cx.bind_keys(key_bindings());
    });
    let (shell, cx) = cx.add_window_view(|window, cx| {
        Shell::new(
            ShellLayout::default(),
            None,
            SurfacePolicy::Never,
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1600.), px(900.)));
    cx.run_until_parked();
    (shell, cx)
}

fn fixture(name: &str) -> Option<PathBuf> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("the app crate is two folders below the repository root")
        .join("fixtures")
        .join("out")
        .join(name);
    if path.exists() {
        return Some(path);
    }
    let reason = format!("fixture `{name}` has not been built; run scripts/build-fixtures.sh");
    if std::env::var("RELATITOR_REQUIRE_FIXTURES").is_ok_and(|v| v == "1") {
        panic!("{reason} (RELATITOR_REQUIRE_FIXTURES=1)");
    }
    eprintln!("SKIPPED: {reason}");
    None
}

fn copy_store(from: &Path, to: &Path) {
    if from.is_file() {
        std::fs::copy(from, to).expect("the file copies");
        return;
    }
    std::fs::create_dir_all(to).expect("the folder is made");
    for entry in std::fs::read_dir(from).expect("a readable folder") {
        let entry = entry.expect("a folder entry");
        copy_store(&entry.path(), &to.join(entry.file_name()));
    }
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn copy_of(name: &str) -> Option<(Scratch, PathBuf)> {
    let from = fixture(name)?;
    static COPIES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "relatitor-map-{name}-{}-{}-{}",
        std::process::id(),
        COPIES.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    std::fs::create_dir_all(&dir).expect("a temporary folder");
    let to = dir.join(name);
    copy_store(&from, &to);
    Some((Scratch(dir), to))
}

fn drawn(selector: &'static str, cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn settle(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    what: &str,
    done: impl Fn(&Shell, &gpui::App) -> bool,
) {
    let started = Instant::now();
    loop {
        cx.executor().advance_clock(POLL_INTERVAL);
        shell.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        if cx.update(|_, cx| done(shell.read(cx), cx)) {
            return;
        }
        if started.elapsed() > PATIENCE {
            panic!("{what} did not happen");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Opens `path` on the Explore tab's Map lens and waits for its places.
fn open_map(shell: &Entity<Shell>, path: &Path, cx: &mut VisualTestContext) -> DatabaseId {
    let id = shell.update(cx, |s, cx| {
        let id = s.open_database(DatabaseRef::from_path(path), cx);
        s.select_tab(DatabaseTab::Explore, cx);
        id
    });
    settle(shell, cx, "the open", |s, _| {
        s.workspace()
            .get(id)
            .is_some_and(|db| db.state() != &OpenState::Opening)
    });
    settle(shell, cx, "the type profile", |s, _| {
        s.explore_profile_settled(id)
    });
    assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Map, cx)));
    settle(shell, cx, "the places", |s, cx| s.map_settled(id, cx));
    // One more frame draws the dots.
    settle(shell, cx, "the dots", |s, cx| {
        s.map_view(id)
            .is_some_and(|map| !map.read(cx).overlays().is_empty())
    });
    id
}

fn places(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> Vec<Place> {
    shell.read_with(cx, |s, _| s.map_places(id))
}

fn selection(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> Option<Selected> {
    shell.read_with(cx, |s, _| {
        s.workspace().get(id).and_then(|db| db.selection().cloned())
    })
}

/// The window position of place `at`'s dot.
fn dot_position(
    shell: &Entity<Shell>,
    id: DatabaseId,
    at: usize,
    cx: &mut VisualTestContext,
) -> gpui::Point<gpui::Pixels> {
    let place = places(shell, id, cx)[at].clone();
    let map = shell.read_with(cx, |s, _| s.map_view(id)).expect("a map");
    map.read_with(cx, |map, _| {
        let bounds = map.bounds().expect("the map is painted");
        let s = map.viewport().lonlat_to_screen(place.at);
        bounds.origin + point(px(s.x as f32), px(s.y as f32))
    })
}

#[test]
fn the_words_of_the_bar_and_panel() {
    assert_eq!(
        basemap_words(4.25, false),
        "Zoom 4.2 · Shading later · Lines off"
    );
    assert_eq!(
        basemap_words(6., true),
        "Zoom 6.0 · Shading later · Lines on"
    );
    assert_eq!(in_view_words(1, false), "1 place in view");
    assert_eq!(in_view_words(1_200, false), "1,200 places in view");
    let place = |id: &str, weight: f64, in_filter: bool| Place {
        id: id.into(),
        caption: id.into(),
        at: relatitor_core::basemap::projection::LonLat::new(0., 0.),
        weight,
        in_filter,
    };
    let points = |n: usize, total: u64| relatitor_core::explore::map::MapPoints {
        places: (0..n).map(|i| place(&i.to_string(), 1., true)).collect(),
        mappable_total: total,
        not_mappable: 0,
        statement: relatitor_core::explore::filter::compile(
            &relatitor_core::explore::filter::Filter::label("City"),
            &relatitor_core::explore::filter::Output::Nodes { limit: 1 },
        )
        .unwrap(),
    };
    assert_eq!(count_words(&points(11, 11), false), "11 places");
    assert_eq!(count_words(&points(1, 1), false), "1 place");
    assert_eq!(
        count_words(&points(5, 11), false),
        "5 of 11 places, the heaviest first"
    );
    let mut capped = points(5, 11);
    for place in &mut capped.places {
        place.in_filter = false;
    }
    assert_eq!(
        count_words(&capped, true),
        "The map draws 5 of 11 places, the heaviest first · 0 in the area"
    );
    assert_eq!(in_view_words(0, true), "0 places in the area and in view");
    // Dots: sized by weight, faded outside the filter, the selected marked.
    let drawn = dots(
        &[
            place("a", 4., true),
            place("b", 1., false),
            place("c", 0., true),
        ],
        Some("b"),
    );
    assert_eq!(drawn[0].radius, relatitor_core::explore::map::MAX_DOT);
    assert!(drawn[1].radius < drawn[0].radius && drawn[2].radius < drawn[1].radius);
    assert_eq!(
        drawn
            .iter()
            .map(|d| (d.faded, d.selected))
            .collect::<Vec<_>>(),
        [(false, false), (true, true), (false, false)]
    );
}

/// Acceptance: the `typed` places are drawn, eight dots in the label's
/// colour, with the bar, the legend and the side panel; a click on a dot
/// selects its node and its dot gets the selection ring.
#[gpui::test]
fn typed_places_are_drawn_and_a_click_selects(cx: &mut TestAppContext) {
    let Some((_dir, path)) = copy_of("typed") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, cx);
    let id = open_map(&shell, &path, cx);
    let found = places(&shell, id, cx);
    assert_eq!(found.len(), 8);
    // The shared filter took the label of the first point property.
    assert_eq!(
        shell.read_with(cx, |s, _| s
            .explore_frame(id)
            .unwrap()
            .filter
            .clone()
            .map(|f| f.label)),
        Some("Place".into())
    );
    let map = shell.read_with(cx, |s, _| s.map_view(id)).unwrap();
    let layers = map.read_with(cx, |m, _| m.overlays().to_vec());
    assert_eq!(layers.len(), 1);
    assert_eq!(layers[0].id.as_ref(), PLACES_LAYER);
    assert!(matches!(layers[0].colour, OverlayColour::LabelSlot(slot) if slot < 8));
    let OverlayShape::Dots(drawn_dots) = &layers[0].shape else {
        panic!("not dots: {:?}", layers[0].shape);
    };
    assert_eq!(drawn_dots.len(), 8);
    assert!(drawn_dots.iter().all(|d| !d.faded && !d.selected));
    for selector in [
        "explore-map-bar",
        "explore-map-property-pill",
        "explore-map-weight-pill",
        "explore-map-count",
        "explore-map-legend",
        "explore-map-basemap",
        "explore-map-side",
        "explore-map-statement",
        "explore-map-in-view",
        "explore-map-top",
    ] {
        assert!(drawn(selector, cx), "{selector}");
    }
    assert!(!drawn("explore-map-not-mappable", cx));

    // Click the dot of the third place.
    let at = dot_position(&shell, id, 2, cx);
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        selection(&shell, id, cx),
        Some(Selected::Node(found[2].id.clone()))
    );
    settle(&shell, cx, "the selection ring", |s, cx| {
        s.map_view(id).is_some_and(|map| {
            map.read(cx).overlays().iter().any(|layer| {
                matches!(&layer.shape, OverlayShape::Dots(d) if d.iter().filter(|d| d.selected).count() == 1 && d[2].selected)
            })
        })
    });
    // Hovering shows the tooltip.
    let at = dot_position(&shell, id, 0, cx);
    cx.simulate_mouse_move(at, None, Modifiers::none());
    cx.run_until_parked();
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(drawn("explore-map-tooltip", cx));

    // The map orders places by weight and the table by id (#416).
    assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Table, cx)));
    settle(&shell, cx, "the Place page", |s, cx| {
        s.explore_lens_settled(id, cx)
    });
    let highlighted = shell.read_with(cx, |s, cx| {
        let table = s
            .explore
            .get(id)
            .and_then(|tab| tab.table.table())
            .expect("the Place table")
            .read(cx);
        let TableSelection::Rows { rows, .. } = table.selection() else {
            panic!("the clicked place should have a highlighted row");
        };
        assert_eq!(rows.len(), 1);
        table
            .node_id_at(*rows.first().unwrap())
            .expect("a Place node")
    });
    assert_eq!(highlighted, found[2].id);
    assert_eq!(selection(&shell, id, cx), Some(Selected::Node(highlighted)));
}

/// The `lens` fixture: Gridtown's Cartesian point is named as not on the map;
/// a filter with a condition fades the dots outside it; a top place selects.
#[gpui::test]
fn lens_cities_fade_outside_the_filter(cx: &mut TestAppContext) {
    let Some((_dir, path)) = copy_of("lens") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, cx);
    let id = open_map(&shell, &path, cx);
    assert_eq!(places(&shell, id, cx).len(), 11);
    assert!(drawn("explore-map-not-mappable", cx));
    match shell.read_with(cx, |s, _| s.map_loaded(id)) {
        Some(Loaded::Points(points)) => {
            assert_eq!(points.not_mappable, 1);
            assert_eq!(points.mappable_total, 11);
        }
        other => panic!("{other:?}"),
    }
    shell
        .update(cx, |s, cx| s.set_explore_text(id, "name", "lisbon", cx))
        .expect("a label is chosen");
    settle(&shell, cx, "the filtered places", |s, cx| {
        s.map_settled(id, cx) && s.map_places(id).iter().filter(|p| !p.in_filter).count() == 10
    });
    settle(&shell, cx, "the faded dots", |s, cx| {
        s.map_view(id).is_some_and(|map| {
            map.read(cx).overlays().iter().any(|layer| {
                matches!(&layer.shape, OverlayShape::Dots(d) if d.iter().filter(|d| d.faded).count() == 10)
            })
        })
    });
    let found = places(&shell, id, cx);
    let lisbon = found.iter().position(|p| p.in_filter).unwrap();
    assert_eq!(found[lisbon].caption, "Lisbon");
    // The side panel lists only the places in the filter.
    assert!(drawn("explore-map-top", cx));
    shell.update(cx, |s, cx| s.select_map_place(id, lisbon, cx));
    assert_eq!(
        selection(&shell, id, cx),
        Some(Selected::Node(found[lisbon].id.clone()))
    );
}

/// #417. Compare the whole compiled statement, then click Open in Query
/// and check what the Query tab actually ran.
fn check_places_query(
    shell: &Entity<Shell>,
    id: DatabaseId,
    count: usize,
    cx: &mut VisualTestContext,
) {
    use relatitor_core::shell::ResultSlot;

    settle(shell, cx, "the current places", |s, cx| {
        s.map_area_settled(id, cx)
    });
    let Some(Loaded::Points(points)) = shell.read_with(cx, |s, _| s.map_loaded(id)) else {
        panic!("no places");
    };
    let shown = shell
        .update(cx, |s, cx| s.open_show_cypher(id, cx))
        .expect("a label is chosen")
        .expect("the places statement compiles");
    assert_eq!(shown, points.statement);
    cx.run_until_parked();
    assert!(drawn("explore-cypher-statement", cx));
    assert!(drawn("explore-cypher-params", cx));
    // A box's coordinates can push the buttons below the fold.
    let panel = cx.debug_bounds("explore-cypher-popover").unwrap();
    cx.simulate_event(gpui::ScrollEvent {
        position: panel.center(),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), -panel.size.height)),
        ..Default::default()
    });
    cx.run_until_parked();
    let button = cx.debug_bounds("explore-cypher-open-in-query").unwrap();
    cx.simulate_click(button.center(), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        shell.read_with(cx, |s, _| s.route().tab()),
        DatabaseTab::Query
    );
    settle(shell, cx, "the Query run", |s, cx| {
        !s.query.get(id).unwrap().is_busy(cx)
    });
    shell.read_with(cx, |s, _| match s.workspace().get(id).unwrap().result() {
        ResultSlot::Ready(result) => {
            assert_eq!(result.request.statement, shown.statement);
            assert_eq!(result.request.params, shown.params);
            assert_eq!(result.output.rows().expect("rows").rows.len(), count);
        }
        other => panic!("the run did not complete: {other:?}"),
    });
}

/// Show all eleven WGS-84 cities, then only Lisbon, for each size choice.
fn check_city_queries(theme: ThemeChoice, weight: PlaceWeight, cx: &mut TestAppContext) {
    let Some((_dir, path)) = copy_of("lens") else {
        return;
    };
    let (shell, cx) = open_shell(theme, cx);
    let id = open_map(&shell, &path, cx);
    shell.update(cx, |s, cx| s.set_map_weight(id, weight, cx));
    check_places_query(&shell, id, 11, cx);
    shell.update(cx, |s, cx| {
        s.select_tab(DatabaseTab::Explore, cx);
        s.set_explore_text(id, "name", "lisbon", cx).unwrap();
    });
    check_places_query(&shell, id, 1, cx);
}

#[gpui::test]
fn show_cypher_runs_the_places_by_degree(cx: &mut TestAppContext) {
    check_city_queries(ThemeChoice::Dark, PlaceWeight::Degree, cx);
}

#[gpui::test]
fn show_cypher_runs_the_places_by_property(cx: &mut TestAppContext) {
    check_city_queries(ThemeChoice::Light, PlaceWeight::Property("id".into()), cx);
}

/// The window position of `at` on the map of `id`.
fn map_point(
    shell: &Entity<Shell>,
    id: DatabaseId,
    at: relatitor_core::basemap::projection::LonLat,
    cx: &mut VisualTestContext,
) -> gpui::Point<gpui::Pixels> {
    let map = shell.read_with(cx, |s, _| s.map_view(id)).expect("a map");
    map.read_with(cx, |map, _| {
        let bounds = map.bounds().expect("the map is painted");
        let s = map.viewport().lonlat_to_screen(at);
        bounds.origin + point(px(s.x as f32), px(s.y as f32))
    })
}

/// A press at `from`, a move to `to` with the button held, and the release.
fn drag(
    from: gpui::Point<gpui::Pixels>,
    to: gpui::Point<gpui::Pixels>,
    cx: &mut VisualTestContext,
) {
    cx.simulate_mouse_down(from, gpui::MouseButton::Left, Modifiers::none());
    let middle = from + (to - from) / 2.;
    cx.simulate_mouse_move(middle, gpui::MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, gpui::MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, gpui::MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
}

fn frame_area(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> Option<relatitor_core::explore::filter::AreaFilter> {
    shell.read_with(cx, |s, _| {
        s.explore_frame(id)
            .and_then(|f| f.filter.as_ref())
            .and_then(|f| f.area.clone())
    })
}

fn in_filter_names(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> Vec<String> {
    let mut names: Vec<String> = places(shell, id, cx)
        .into_iter()
        .filter(|p| p.in_filter)
        .map(|p| p.caption)
        .collect();
    names.sort();
    names
}

fn filter_param(
    filter: &relatitor_core::explore::filter::Filter,
    name: &str,
) -> Option<relatitor_core::result::Value> {
    relatitor_core::explore::filter::compile(
        filter,
        &relatitor_core::explore::filter::Output::Count,
    )
    .ok()
    .and_then(|c| c.params.get(name).cloned())
}

/// Zoom in on one match. The bar still counts all eight dots and every
/// match in the search area, while the panel counts just the visible match.
fn check_area_counts(
    shell: &Entity<Shell>,
    id: DatabaseId,
    centre: relatitor_core::basemap::projection::LonLat,
    matches: usize,
    cx: &mut VisualTestContext,
) {
    let map = shell.read_with(cx, |s, _| s.map_view(id)).unwrap();
    map.update(cx, |m, cx| m.set_view(centre, 5., cx));
    cx.run_until_parked();
    for selector in [
        "explore-map-count",
        "explore-map-in-area",
        "explore-map-in-view",
    ] {
        assert!(drawn(selector, cx), "{selector}");
    }
    assert_eq!(
        shell.read_with(cx, |s, _| s.map_summary(id)).unwrap(),
        format!("Place.location: The map draws 8 places · {matches} in the area")
    );
    let view = map.read_with(cx, |m, _| m.viewport().visible_box());
    let visible = relatitor_core::explore::map::count_in(&places(shell, id, cx), &view);
    assert_eq!(
        in_view_words(visible, true),
        "1 place in the area and in view"
    );
}

/// Issue #50: a box dragged with the Box tool becomes the shared filter's
/// area; dots inside stay full and the rest fade; Escape mid-drag cancels; a
/// corner handle resizes it; the Graph lens's query carries the same area;
/// the statement shown runs unchanged in the Query tab with the same count;
/// Clear area removes it.
#[gpui::test]
fn a_box_drawn_on_the_map_filters_every_lens(cx: &mut TestAppContext) {
    use relatitor_core::basemap::projection::LonLat;
    use relatitor_core::explore::area::{Handle, Shape, handles};
    use relatitor_core::explore::filter::AreaFilter;

    use crate::ui::map::MapTool;

    let Some((_dir, path)) = copy_of("typed") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, cx);
    let id = open_map(&shell, &path, cx);
    assert_eq!(
        shell.read_with(cx, |s, cx| s.map_tool(id, cx)),
        Some(MapTool::Select)
    );
    for selector in ["explore-map-tools", "explore-map-clear-area"] {
        assert!(drawn(selector, cx), "{selector}");
    }
    shell.update(cx, |s, cx| s.set_map_tool(id, MapTool::Box, cx));
    cx.run_until_parked();

    // Draw from the north-west corner to the south-east corner.
    let nw = map_point(&shell, id, LonLat::new(-30., 70.), cx);
    let se = map_point(&shell, id, LonLat::new(40., 30.), cx);
    drag(nw, se, cx);
    let Some(AreaFilter::Box {
        property,
        west,
        south,
        east,
        north,
    }) = frame_area(&shell, id, cx)
    else {
        panic!("no box: {:?}", frame_area(&shell, id, cx));
    };
    assert_eq!(property, "location");
    for (got, want) in [(west, -30.), (south, 30.), (east, 40.), (north, 70.)] {
        assert!((got - want).abs() < 1., "{got} is not near {want}");
    }
    settle(&shell, cx, "the places in the box", |s, cx| {
        s.map_area_settled(id, cx)
    });
    assert_eq!(in_filter_names(&shell, id, cx), ["Lisbon", "Reykjavik"]);
    settle(&shell, cx, "the faded dots", |s, cx| {
        s.map_view(id).is_some_and(|map| {
            map.read(cx).overlays().iter().any(|layer| {
                matches!(&layer.shape, OverlayShape::Dots(d) if d.iter().filter(|d| d.faded).count() == 6)
            })
        })
    });
    let map = shell.read_with(cx, |s, _| s.map_view(id)).unwrap();
    let shown = map.read_with(cx, |m, _| m.area());
    assert!(matches!(shown, Some(Shape::Box(_))), "{shown:?}");
    for selector in [
        "explore-map-area",
        "explore-map-in-area",
        "explore-map-engine",
    ] {
        assert!(drawn(selector, cx), "{selector}");
    }

    // Escape mid-drag drops the drawing and keeps the box.
    shell.update(cx, |s, cx| s.set_map_tool(id, MapTool::Circle, cx));
    cx.run_until_parked();
    let centre = map_point(&shell, id, LonLat::new(100., 0.), cx);
    let edge = map_point(&shell, id, LonLat::new(120., 0.), cx);
    cx.simulate_mouse_down(centre, gpui::MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(edge, gpui::MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert!(map.read_with(cx, |m, _| m.is_drawing()));
    assert!(matches!(
        map.read_with(cx, |m, _| m.area()),
        Some(Shape::Circle { .. })
    ));
    cx.simulate_keystrokes("escape");
    cx.simulate_mouse_up(edge, gpui::MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert!(!map.read_with(cx, |m, _| m.is_drawing()));
    assert!(matches!(
        frame_area(&shell, id, cx),
        Some(AreaFilter::Box { .. })
    ));
    assert!(matches!(
        map.read_with(cx, |m, _| m.area()),
        Some(Shape::Box(_))
    ));

    // Drag the south-east corner handle, with the Select tool, to 80, -10.
    shell.update(cx, |s, cx| s.set_map_tool(id, MapTool::Select, cx));
    cx.run_until_parked();
    let corner = map.read_with(cx, |m, _| {
        let shape = m.area().expect("an area");
        let bounds = m.bounds().expect("painted");
        let (_, at) = handles(&shape, m.viewport())
            .into_iter()
            .find(|(h, _)| *h == Handle::Corner(2))
            .expect("a south-east corner");
        bounds.origin + point(px(at.x as f32), px(at.y as f32))
    });
    let target = map_point(&shell, id, LonLat::new(80., -10.), cx);
    drag(corner, target, cx);
    let Some(AreaFilter::Box {
        west,
        south,
        east,
        north,
        ..
    }) = frame_area(&shell, id, cx)
    else {
        panic!("no box");
    };
    for (got, want) in [(west, -30.), (south, -10.), (east, 80.), (north, 70.)] {
        assert!((got - want).abs() < 1., "{got} is not near {want}");
    }
    settle(&shell, cx, "the places in the larger box", |s, cx| {
        s.map_area_settled(id, cx)
    });
    assert_eq!(
        in_filter_names(&shell, id, cx),
        ["Lisbon", "Mumbai", "Nairobi", "Reykjavik"]
    );

    check_area_counts(&shell, id, LonLat::new(-9.14, 38.72), 4, cx);

    // The area is the shared filter's: the Graph lens's query carries it.
    let filter = shell
        .read_with(cx, |s, _| s.explore_frame(id).unwrap().filter.clone())
        .unwrap();
    let graph = relatitor_core::explore::graph::graph_query(&filter).unwrap();
    assert!(graph.rows.statement.contains("point.withinBBox"));
    assert_eq!(
        graph.rows.params.get("east"),
        filter_param(&filter, "east").as_ref()
    );

    // The statement shown runs unchanged in the Query tab, with the same count.
    check_places_query(&shell, id, 4, cx);

    // Clear area removes it from the filter, and the map stops drawing it.
    shell.update(cx, |s, cx| {
        s.select_tab(relatitor_core::shell::DatabaseTab::Explore, cx);
        s.clear_map_area(id, cx);
    });
    assert_eq!(frame_area(&shell, id, cx), None);
    settle(&shell, cx, "the map without an area", |s, cx| {
        s.map_view(id).is_some_and(|m| m.read(cx).area().is_none()) && s.map_area_settled(id, cx)
    });
    assert_eq!(in_filter_names(&shell, id, cx).len(), 8);
}

/// Issue #50: a circle dragged from its centre becomes a radius in metres,
/// and a box across the antimeridian keeps the places on both sides of it.
#[gpui::test]
fn a_circle_and_a_box_across_the_antimeridian(cx: &mut TestAppContext) {
    use relatitor_core::basemap::projection::{GeoBox, LonLat, distance_m};
    use relatitor_core::explore::area::Shape;
    use relatitor_core::explore::filter::AreaFilter;

    use crate::ui::map::MapTool;

    let Some((_dir, path)) = copy_of("typed") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, cx);
    let id = open_map(&shell, &path, cx);
    shell.update(cx, |s, cx| s.set_map_tool(id, MapTool::Circle, cx));
    cx.run_until_parked();
    let lisbon = LonLat::new(-9.14, 38.72);
    let centre = map_point(&shell, id, lisbon, cx);
    let edge = map_point(&shell, id, LonLat::new(-9.14, 62.), cx);
    drag(centre, edge, cx);
    let Some(AreaFilter::Radius { metres, .. }) = frame_area(&shell, id, cx) else {
        panic!("no circle: {:?}", frame_area(&shell, id, cx));
    };
    let want = distance_m(lisbon, LonLat::new(-9.14, 62.));
    assert!(
        (metres - want).abs() < want * 0.05,
        "{metres} is not near {want}"
    );
    settle(&shell, cx, "the places in the circle", |s, cx| {
        s.map_area_settled(id, cx)
    });
    assert_eq!(in_filter_names(&shell, id, cx), ["Lisbon"]);

    // A box across the antimeridian, through the path a finished drag takes.
    shell
        .update(cx, |s, cx| {
            s.map_area_changed(id, Shape::Box(GeoBox::new(130., -40., -70., 50.)), cx)
        })
        .expect("the box is set");
    settle(&shell, cx, "the places across the antimeridian", |s, cx| {
        s.map_area_settled(id, cx)
    });
    assert_eq!(
        in_filter_names(&shell, id, cx),
        ["Sydney", "Tokyo", "Toronto"]
    );
    let words = shell.read_with(cx, |s, _| s.map_area_summary(id)).unwrap();
    assert!(words.starts_with("3 places, "), "{words}");
    check_area_counts(&shell, id, LonLat::new(139.65, 35.68), 3, cx);

    // The actions, as the palette sends them: Draw box sets the tool, Clear
    // area removes the area.
    cx.dispatch_action(super::MapDrawBox);
    cx.run_until_parked();
    assert_eq!(
        shell.read_with(cx, |s, cx| s.map_tool(id, cx)),
        Some(MapTool::Box)
    );
    cx.dispatch_action(super::MapClearArea);
    cx.run_until_parked();
    assert_eq!(frame_area(&shell, id, cx), None);
}

/// Opens the `lens` Map lens and waits until its Lines picker has read the
/// schema.
fn open_lines(shell: &Entity<Shell>, path: &Path, cx: &mut VisualTestContext) -> DatabaseId {
    let id = open_map(shell, path, cx);
    settle(shell, cx, "the schema's paths", |s, _| {
        s.map_line_paths_read(id)
    });
    id
}

/// Picks the path whose words are `words` and waits for its lines.
fn pick_lines(shell: &Entity<Shell>, id: DatabaseId, words: &str, cx: &mut VisualTestContext) {
    let paths = shell
        .read_with(cx, |s, _| s.map_line_paths(id))
        .expect("the paths are read");
    let at = paths
        .iter()
        .position(|p| p.words() == words)
        .unwrap_or_else(|| panic!("no {words}"));
    shell.update(cx, |s, cx| {
        s.choose_map_lines(id, at, cx).expect("a path");
    });
    settle(shell, cx, "the lines", |s, cx| s.map_lines_settled(id, cx));
}

/// The arcs painted last: start, control point and end, in window pixels.
fn painted_arcs(
    shell: &Entity<Shell>,
    id: DatabaseId,
    n: usize,
    cx: &mut VisualTestContext,
) -> Vec<crate::ui::map::ArcControl> {
    let map = shell.read_with(cx, |s, _| s.map_view(id)).expect("a map");
    settle(shell, cx, "the arcs painted", |_, cx| {
        map.read(cx).painted_arcs().len() == n
    });
    map.read_with(cx, |m, _| m.painted_arcs())
}

/// The cross product of the chord from `a` to `b` and the line from `a` to
/// `c`: with y down, positive when `c` is right of the way from `a` to `b`.
fn cross(
    a: gpui::Point<gpui::Pixels>,
    b: gpui::Point<gpui::Pixels>,
    c: gpui::Point<gpui::Pixels>,
) -> f32 {
    let (dx, dy) = (f32::from(b.x - a.x), f32::from(b.y - a.y));
    dx * f32::from(c.y - a.y) - dy * f32::from(c.x - a.x)
}

/// Acceptance (issue #51): on the `lens` fixture the ROAD path draws one line
/// per pair of cities a road joins, with the right ends; every line bends to
/// the right of its direction, so the reverse path bends the other way; the
/// picker offers only paths the schema has; hover on a line names both
/// places and the count, and a click lists the paths behind it.
#[gpui::test]
fn lens_road_lines_join_the_cities_and_bend_one_way(cx: &mut TestAppContext) {
    let Some((_dir, path)) = copy_of("lens") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, cx);
    let id = open_lines(&shell, &path, cx);
    // The picker: only the schema's patterns, City -ROAD-> City and
    // Record -ABOUT-> City, in either direction; never Member or Hub.
    let offered = shell
        .read_with(cx, |s, _| s.map_line_paths(id))
        .expect("the paths are read");
    assert_eq!(offered[0].words(), "City -ROAD-> City");
    assert!(offered.len() <= relatitor_core::explore::lines::MAX_CANDIDATES);
    let known = [("City", "ROAD", "City"), ("Record", "ABOUT", "City")];
    for candidate in &offered {
        assert_eq!(candidate.to(), "City", "{}", candidate.words());
        let mut at = candidate.from.clone();
        for step in &candidate.steps {
            let (from, to) = if step.forward {
                (at.as_str(), step.to.as_str())
            } else {
                (step.to.as_str(), at.as_str())
            };
            assert!(
                known.contains(&(from, step.rel_type.as_str(), to)),
                "{} is not in the schema",
                candidate.words()
            );
            at = step.to.clone();
        }
    }
    assert!(drawn("explore-map-lines-pill", cx));

    pick_lines(&shell, id, "City -ROAD-> City", cx);
    let pairs = shell.read_with(cx, |s, _| s.map_line_pairs(id));
    // Fourteen roads; Madrid to Gridtown ends on a Cartesian point.
    assert_eq!(pairs.len(), 13);
    let found = places(&shell, id, cx);
    let at = |id: &str| found.iter().find(|p| p.id == id).map(|p| p.at);
    let map = shell.read_with(cx, |s, _| s.map_view(id)).unwrap();
    settle(&shell, cx, "the lines layer", |_, cx| {
        map.read(cx)
            .overlays()
            .iter()
            .any(|l| l.id.as_ref() == super::lines::LINES_LAYER)
    });
    let layers = map.read_with(cx, |m, _| m.overlays().to_vec());
    let ids: Vec<&str> = layers.iter().map(|l| l.id.as_ref()).collect();
    // The lines under the dots, the ends' markers over them.
    assert_eq!(
        ids,
        [
            super::lines::LINES_LAYER,
            PLACES_LAYER,
            super::lines::LINE_STARTS_LAYER,
            super::lines::LINE_ENDS_LAYER
        ]
    );
    assert_eq!(layers[0].colour, OverlayColour::LabelSlot(0));
    assert_eq!(layers[2].colour, OverlayColour::LabelSlot(0));
    assert_eq!(layers[3].colour, OverlayColour::LabelSlot(1));
    let OverlayShape::Arcs(arcs) = &layers[0].shape else {
        panic!("not arcs: {:?}", layers[0].shape);
    };
    assert_eq!(arcs.len(), 13);
    for (arc, pair) in arcs.iter().zip(&pairs) {
        assert_eq!(Some(arc.from), at(&pair.from_id));
        assert_eq!(Some(arc.to), at(&pair.to_id));
        // One road each, so every line is the widest.
        assert_eq!(arc.width, relatitor_core::explore::lines::MAX_LINE);
    }
    assert!(drawn("explore-map-lines", cx));
    assert!(drawn("explore-map-lines-count", cx));

    // Direction from the bend: every control point is right of its chord.
    let forward = painted_arcs(&shell, id, 13, cx);
    for (from, control, to) in &forward {
        assert!(
            cross(*from, *to, *control) > 0.,
            "{from:?} {control:?} {to:?}"
        );
    }

    // Hover on a line: a point on one curve away from every dot.
    let (line, mid) = forward
        .iter()
        .enumerate()
        .find_map(|(i, (a, c, b))| {
            let mid = point(
                a.x * 0.25 + c.x * 0.5 + b.x * 0.25,
                a.y * 0.25 + c.y * 0.5 + b.y * 0.25,
            );
            let over = map.read_with(cx, |m, _| m.dot_at(mid));
            (over == Some((super::lines::LINES_LAYER.into(), i))).then_some((i, mid))
        })
        .expect("a line with its middle clear of the dots");
    cx.simulate_mouse_move(mid, None, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        map.read_with(cx, |m, _| m.hovered().cloned()),
        Some((super::lines::LINES_LAYER.into(), line))
    );
    assert_eq!(
        shell.read_with(cx, |s, _| s.map_line_hovered(id)),
        Some(line)
    );
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(drawn("explore-map-line-tooltip", cx));

    // A click lists the path behind the line: one road.
    cx.simulate_click(mid, Modifiers::none());
    settle(&shell, cx, "the paths behind the line", |s, _| {
        matches!(s.map_line_path_list(id), Some(Ok(_)))
    });
    let listed = shell
        .read_with(cx, |s, _| s.map_line_path_list(id))
        .unwrap()
        .unwrap();
    assert_eq!(listed.len(), 1);
    assert!(listed[0].contains(" -ROAD-> "), "{listed:?}");
    assert!(drawn("explore-map-line-paths", cx));

    // The reverse path: the same pairs, each the other way round, so each
    // line bends to the other side of the same chord.
    pick_lines(&shell, id, "City <-ROAD- City", cx);
    assert_eq!(shell.read_with(cx, |s, _| s.map_line_pairs(id)).len(), 13);
    settle(&shell, cx, "the reversed arcs", |_, cx| {
        let now = map.read(cx).painted_arcs();
        now.len() == 13 && now != forward
    });
    let back = map.read_with(cx, |m, _| m.painted_arcs());
    for (from, control, to) in &forward {
        let reversed = back
            .iter()
            .find(|(f, _, t)| f == to && t == from)
            .expect("the same pair, reversed");
        // Seen along the forward chord, the reversed line bends left.
        assert!(cross(*from, *to, reversed.1) < 0.);
        assert!(cross(*from, *to, *control) > 0.);
    }

    // No lines: the layers go.
    shell.update(cx, |s, cx| s.set_map_lines(id, None, cx));
    settle(&shell, cx, "the lines cleared", |_, cx| {
        map.read(cx).overlays().len() == 1
    });
}

/// The path through Record on the `lens` fixture, in the light theme: each
/// record is about one city, so it pairs no two places; the panel says so.
#[gpui::test]
fn lens_lines_through_records_pair_nothing(cx: &mut TestAppContext) {
    let Some((_dir, path)) = copy_of("lens") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, cx);
    let id = open_lines(&shell, &path, cx);
    pick_lines(&shell, id, "City <-ABOUT- Record -ABOUT-> City", cx);
    assert!(shell.read_with(cx, |s, _| s.map_line_pairs(id)).is_empty());
    assert_eq!(
        shell
            .read_with(cx, |s, _| s.map_lines_summary(id))
            .as_deref(),
        Some("City <-ABOUT- Record -ABOUT-> City: 0 pairs")
    );
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(drawn("explore-map-lines-count", cx));
    let map = shell.read_with(cx, |s, _| s.map_view(id)).unwrap();
    assert_eq!(map.read_with(cx, |m, _| m.overlays().len()), 1);
    // The picker opens over the map.
    shell.update(cx, |s, cx| {
        s.toggle_map_popover(id, super::MapPopover::Lines, cx)
    });
    cx.run_until_parked();
    assert!(drawn("explore-map-lines-list", cx));
}

/// #415. Drag in reverse, edit the same range from Time, then clear it.
fn check_brush(choice: ThemeChoice, cx: &mut TestAppContext) {
    use relatitor_core::explore::frame::{ChipKind, chips};
    use relatitor_core::result::Date;
    let Some((_dir, path)) = copy_of("typed") else {
        return;
    };
    let (shell, cx) = open_shell(choice, cx);
    let id = open_map(&shell, &path, cx);
    settle(&shell, cx, "schema", |s, _| s.map_line_paths_read(id));
    let click = |key: &'static str, cx: &mut VisualTestContext| {
        let at = cx
            .debug_bounds(key)
            .unwrap_or_else(|| panic!("missing {key}"))
            .center();
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
    };
    click("map-date-picker", cx);
    // Only on and startsAt are real dates. reported and year are inferred.
    assert!(drawn("map-date-path-1", cx));
    assert!(!drawn("map-date-path-2", cx));
    click("map-date-path-0", cx);
    settle(&shell, cx, "brush counts", |s, _| {
        s.time_lens(id).unwrap().state.months().is_some()
    });
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(drawn("map-brush-2024-08", cx));
    let mar = cx.debug_bounds("map-brush-2024-03").unwrap().center();
    let jan = cx.debug_bounds("map-brush-2024-01").unwrap().center();
    drag(mar, jan, cx);
    settle(&shell, cx, "five faded dots", |s, cx| {
        s.map_view(id).unwrap().read(cx).overlays().iter().any(|layer| {
            matches!(&layer.shape, OverlayShape::Dots(d) if d.len() == 8 && d.iter().filter(|d| d.faded).count() == 5)
        })
    });
    assert_eq!(
        in_filter_names(&shell, id, cx),
        ["Lisbon", "Nairobi", "Tokyo"]
    );
    assert!(drawn("map-selected-2024-02", cx));
    assert!(!drawn("map-selected-2024-04", cx));
    let date = |month, day| Date {
        year: 2024,
        month,
        day,
    };
    shell.read_with(cx, |s, _| {
        let f = s.explore_frame(id).unwrap().filter.as_ref().unwrap();
        assert_eq!(f.label, "Place");
        assert_eq!(
            chips(f)
                .iter()
                .find(|c| c.kind == ChipKind::Dates)
                .unwrap()
                .text,
            "Event.on from 2024-01-01 to 2024-04-01"
        );
        let path = f.date_path.as_ref().unwrap();
        assert_eq!(path.point_property, "location");
        assert_eq!(path.step.as_ref().unwrap().rel_type, "HELD_IN");
        assert_eq!(s.time_lens(id).unwrap().state.months().unwrap().len(), 20);
    });
    assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Time, cx)));
    settle(&shell, cx, "the brushed year", |s, cx| {
        s.time_lens(id)
            .unwrap()
            .state
            .days()
            .is_some_and(|d| d.year == 2024 && d.total() == 8)
            && !s.explore_dates(id).unwrap().is_busy(cx)
    });
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(drawn("time-selected-2024-03-31", cx));
    assert!(!drawn("time-selected-2024-04-01", cx));
    let panel = shell.read_with(cx, |s, _| s.explore_dates(id).unwrap().panel.clone());
    assert_eq!(
        panel.read_with(cx, |p, _| p.state().chosen),
        Some((date(1, 1), date(4, 1)))
    );
    assert!(drawn("explore-time-picker-summary-top", cx));
    click("time-cell-2024-02-08", cx);
    assert_eq!(panel.read_with(cx, |p, _| p.state().shown), (2024, 2));
    assert_eq!(
        panel.read_with(cx, |p, _| p.state().chosen),
        Some((date(2, 8), date(2, 9)))
    );
    assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Map, cx)));
    settle(&shell, cx, "the February event", |s, cx| {
        s.map_settled(id, cx) && s.map_places(id).iter().filter(|p| p.in_filter).count() == 1
    });
    assert_eq!(in_filter_names(&shell, id, cx), ["Nairobi"]);
    assert!(drawn("map-selected-2024-02", cx));
    assert!(!drawn("map-selected-2024-01", cx));
    click("map-brush-clear", cx);
    settle(&shell, cx, "the clear", |s, cx| {
        s.map_settled(id, cx) && s.map_places(id).iter().all(|p| p.in_filter)
    });
    assert!(drawn("map-brush", cx));
    assert!(!drawn("explore-chip-dates", cx));
    assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Time, cx)));
    cx.run_until_parked();
    assert_eq!(panel.read_with(cx, |p, _| p.state().chosen), None);

    // Changing the date property in Time keeps both place predicates.
    shell.update(cx, |s, cx| {
        use relatitor_core::explore::filter::AreaFilter;
        s.set_map_area(
            id,
            Some(AreaFilter::Box {
                property: "location".into(),
                west: -30.,
                south: -10.,
                east: 40.,
                north: 70.,
            }),
            cx,
        )
        .unwrap();
        s.set_explore_text(id, "name", "a", cx).unwrap();
        s.set_time_property_named(id, "Event.startsAt", cx).unwrap();
    });
    settle(&shell, cx, "the narrowed year", |s, _| {
        s.time_lens(id)
            .unwrap()
            .state
            .months()
            .is_some_and(|m| m.len() == 5)
    });
    panel.update(cx, |p, cx| {
        p.set_mode(relatitor_core::explore::calendar::PickMode::Day, cx);
        p.click(date(2, 8), cx);
    });
    cx.run_until_parked();
    assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Map, cx)));
    settle(&shell, cx, "the narrowed places", |s, cx| {
        s.map_area_settled(id, cx)
    });
    assert_eq!(in_filter_names(&shell, id, cx), ["Nairobi"]);
    assert!(drawn("map-selected-2024-02", cx));
    assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Time, cx)));
    shell.update(cx, |s, cx| s.remove_explore_chip(id, ChipKind::Dates, cx));
    assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Map, cx)));
    settle(&shell, cx, "only area and text", |s, cx| {
        s.map_area_settled(id, cx)
    });
    assert_eq!(in_filter_names(&shell, id, cx), ["Nairobi", "Reykjavik"]);
    assert!(!drawn("map-selected-2024-02", cx));
}

#[gpui::test]
fn map_brush_dark(cx: &mut TestAppContext) {
    check_brush(ThemeChoice::Dark, cx);
}

#[gpui::test]
fn map_brush_light(cx: &mut TestAppContext) {
    check_brush(ThemeChoice::Light, cx);
}

#[gpui::test]
fn map_brush_on_a_dated_place(cx: &mut TestAppContext) {
    let Some((_dir, path)) = copy_of("typed") else {
        return;
    };
    {
        let db = relate::Database::open(path.to_str().unwrap()).unwrap();
        db.connect()
            .unwrap()
            .query("MATCH (p:Place) SET p.opened = date({year:2024, month:p.id + 1, day:1})")
            .unwrap();
        db.checkpoint().unwrap();
    }
    let (shell, cx) = open_shell(ThemeChoice::Light, cx);
    let id = open_map(&shell, &path, cx);
    settle(&shell, cx, "schema", |s, _| s.map_line_paths_read(id));
    // A range made with the date picker should light the same months
    // without needing to pick the direct date a second time.
    let day = |month| relatitor_core::result::Date {
        year: 2024,
        month,
        day: 1,
    };
    shell.update(cx, |s, cx| {
        s.set_explore_dates(
            id,
            super::super::dates::Surface::Popover,
            (day(4), day(6)),
            cx,
        )
        .unwrap();
    });
    settle(&shell, cx, "direct month counts", |s, cx| {
        s.map_area_settled(id, cx) && s.time_lens(id).unwrap().state.months().is_some()
    });
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(drawn("map-selected-2024-04", cx));
    assert!(drawn("map-selected-2024-05", cx));
    assert_eq!(in_filter_names(&shell, id, cx), ["Sao Paulo", "Sydney"]);
    let jan = cx.debug_bounds("map-brush-2024-01").unwrap().center();
    let mar = cx.debug_bounds("map-brush-2024-03").unwrap().center();
    drag(jan, mar, cx);
    settle(&shell, cx, "three dated places", |s, cx| {
        s.map_area_settled(id, cx)
    });
    assert_eq!(
        in_filter_names(&shell, id, cx),
        ["Lisbon", "Nairobi", "Tokyo"]
    );
}
