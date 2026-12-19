//! The Map lens, headless (issue #49). No graph surface is made
//! (`SurfacePolicy::Never`), so these run on every platform in CI.
//!
//! The fixture tests open copies of `typed` and `lens` from `fixtures/out` in
//! a temporary folder. A missing fixture skips with a message unless
//! `RELATITOR_REQUIRE_FIXTURES=1`, as in CI.

mod accessibility;
mod brush;
mod query;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, point, px, size};
use relatitor_core::explore::map::Place;
use relatitor_core::settings::{Lens, ThemeChoice};
use relatitor_core::shell::{
    DatabaseId, DatabaseRef, DatabaseTab, OpenState, Selected, ShellLayout,
};

use super::bar::{basemap_words, count_words};
use super::side_panel::in_view_words;
use super::{PLACES_LAYER, Presentation, dots};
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
    settle(shell, cx, "the places", |s, _| s.map_settled(id));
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
    let location = shell
        .read_with(cx, |s, _| {
            s.explore.get(id).unwrap().map.matches.label(&place.id)
        })
        .unwrap_or(place.at);
    let map = shell.read_with(cx, |s, _| s.map_view(id)).expect("a map");
    map.read_with(cx, |map, _| {
        let bounds = map.bounds().expect("the map is painted");
        let s = map.viewport().lonlat_to_screen(location);
        bounds.origin + point(px(s.x as f32), px(s.y as f32))
    })
}

#[test]
fn the_words_of_the_bar_and_panel() {
    assert_eq!(
        basemap_words(4.25, false, None),
        "Zoom 4.2 · Shading off · Lines off"
    );
    assert_eq!(
        basemap_words(6., true, None),
        "Zoom 6.0 · Shading off · Lines on"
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
        matches: Default::default(),
        places: (0..n).map(|i| place(&i.to_string(), 1., true)).collect(),
        mappable_total: total,
        not_mappable: 0,
        polygon: None,
        shading: None,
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
            .filter()
            .cloned()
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
        Some(Selected::Node(found[2].id.as_str().into()))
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
    assert_eq!(
        selection(&shell, id, cx),
        Some(Selected::Node(highlighted.into()))
    );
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
    match shell.read_with(cx, |s, _| s.map_presentation(id)) {
        Some(Presentation::Ready(read)) => {
            assert_eq!(read.points.not_mappable, 1);
            assert_eq!(read.points.mappable_total, 11);
        }
        other => panic!("{other:?}"),
    }
    shell
        .update(cx, |s, cx| s.set_explore_text(id, "name", "lisbon", cx))
        .expect("a label is chosen");
    settle(&shell, cx, "the filtered places", |s, _| {
        s.map_settled(id) && s.map_places(id).iter().filter(|p| !p.in_filter).count() == 10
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
    shell.update(cx, |s, cx| {
        s.select_map_place(id, found[lisbon].id.clone(), cx)
    });
    assert_eq!(
        selection(&shell, id, cx),
        Some(Selected::Node(found[lisbon].id.as_str().into()))
    );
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
            .and_then(|f| f.filter())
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
    let map_bounds = shell.read_with(cx, |s, cx| {
        s.map_view(id).unwrap().read(cx).bounds().unwrap()
    });
    assert!(map_bounds.contains(&nw), "{nw:?} outside {map_bounds:?}");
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
    settle(&shell, cx, "the places in the box", |s, _| {
        s.map_settled(id)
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
    settle(&shell, cx, "the places in the larger box", |s, _| {
        s.map_settled(id)
    });
    assert_eq!(
        in_filter_names(&shell, id, cx),
        ["Lisbon", "Mumbai", "Nairobi", "Reykjavik"]
    );

    check_area_counts(&shell, id, LonLat::new(-9.14, 38.72), 4, cx);

    // The area is the shared filter's: the Graph lens's query carries it.
    let filter = shell
        .read_with(cx, |s, _| s.explore_frame(id).unwrap().filter().cloned())
        .unwrap();
    let graph = relatitor_core::explore::graph::graph_query(&filter).unwrap();
    assert!(graph.rows.statement.contains("point.withinBBox"));
    assert_eq!(
        graph.rows.params.get("east"),
        filter_param(&filter, "east").as_ref()
    );

    // The statement shown runs unchanged in the Query tab, with the same count.
    query::check_places_query(&shell, id, 4, cx);

    // Clear area removes it from the filter, and the map stops drawing it.
    shell.update(cx, |s, cx| {
        s.select_tab(relatitor_core::shell::DatabaseTab::Explore, cx);
        s.clear_map_area(id, cx);
    });
    assert_eq!(frame_area(&shell, id, cx), None);
    settle(&shell, cx, "the map without an area", |s, cx| {
        s.map_view(id).is_some_and(|m| m.read(cx).area().is_none()) && s.map_settled(id)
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
    settle(&shell, cx, "the places in the circle", |s, _| {
        s.map_settled(id)
    });
    assert_eq!(in_filter_names(&shell, id, cx), ["Lisbon"]);

    // A box across the antimeridian, through the path a finished drag takes.
    shell
        .update(cx, |s, cx| {
            s.map_area_changed(id, Shape::Box(GeoBox::new(130., -40., -70., 50.)), cx)
        })
        .expect("the box is set");
    settle(&shell, cx, "the places across the antimeridian", |s, _| {
        s.map_settled(id)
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
        .expect("the schema read finished")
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
        .expect("the schema read finished")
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
    let labels = shell.read_with(cx, |s, _| {
        s.explore.get(id).unwrap().map.matches.hits.clone()
    });
    let at = |id: &str| {
        labels
            .get(id)
            .filter(|hit| hit.conflict.is_none())
            .map(|hit| hit.label)
            .or_else(|| found.iter().find(|p| p.id == id).map(|p| p.at))
    };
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

#[gpui::test]
fn polygon_closes_with_enter_or_double_click_and_rejects_crossings(cx: &mut TestAppContext) {
    use crate::ui::map::MapTool;
    use relatitor_core::basemap::projection::LonLat;
    use relatitor_core::explore::filter::AreaFilter;

    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let Some((_dir, path)) = copy_of("typed") else {
            return;
        };
        let mut app = cx.clone();
        let (shell, cx) = open_shell(choice, &mut app);
        let id = open_map(&shell, &path, cx);
        shell.update(cx, |s, cx| s.set_map_tool(id, MapTool::Polygon, cx));
        cx.run_until_parked();
        let a = map_point(&shell, id, LonLat::new(-30., -5.), cx);
        let b = map_point(&shell, id, LonLat::new(40., -5.), cx);
        let c = map_point(&shell, id, LonLat::new(5., 70.), cx);
        let map_bounds = shell.read_with(cx, |s, cx| {
            s.map_view(id).unwrap().read(cx).bounds().unwrap()
        });
        assert!(map_bounds.contains(&c), "{c:?} outside {map_bounds:?}");
        for point in [a, b, c] {
            cx.simulate_click(point, Modifiers::none());
            cx.run_until_parked();
        }
        assert!(frame_area(&shell, id, cx).is_none());
        if choice == ThemeChoice::Dark {
            cx.simulate_keystrokes("enter");
        } else {
            cx.simulate_event(gpui::MouseDownEvent {
                button: gpui::MouseButton::Left,
                position: c,
                modifiers: Modifiers::none(),
                click_count: 2,
                first_mouse: false,
            });
            cx.simulate_event(gpui::MouseUpEvent {
                button: gpui::MouseButton::Left,
                position: c,
                modifiers: Modifiers::none(),
                click_count: 2,
            });
        }
        cx.run_until_parked();
        let Some(AreaFilter::Polygon { ring, .. }) = frame_area(&shell, id, cx) else {
            panic!("no polygon")
        };
        assert_eq!(ring.len(), 3);
        settle(&shell, cx, "the polygon", |s, _| s.map_settled(id));
        assert_eq!(in_filter_names(&shell, id, cx), ["Lisbon", "Nairobi"]);
        for selector in [
            "explore-map-engine",
            "explore-map-in-area",
            "explore-map-statement",
        ] {
            assert!(drawn(selector, cx), "{selector}");
        }
        shell.read_with(cx, |s, _| {
            let Presentation::Ready(read) = s.explore.get(id).unwrap().map.load.presentation()
            else {
                panic!("no results")
            };
            let counts = read.points.polygon.unwrap();
            assert_eq!((counts.candidates, counts.inside), (3, 2));
            assert!(read.points.statement.statement.contains("point.withinBBox"));
        });
        let move_to = map_point(&shell, id, LonLat::new(55., -5.), cx);
        // The filter chip can reflow the bar. Resolve the corner again.
        let corner = map_point(&shell, id, LonLat::new(40., -5.), cx);
        drag(corner, move_to, cx);
        let changed = frame_area(&shell, id, cx);
        let Some(AreaFilter::Polygon { ring: updated, .. }) = &changed else {
            panic!("no polygon after drag")
        };
        assert!((updated[1].0 - 55.).abs() < 1., "{updated:?}");
        let corners = [(-10., 0.), (30., 30.), (-10., 30.), (30., 0.)];
        for (lon, lat) in corners {
            let point = map_point(&shell, id, LonLat::new(lon, lat), cx);
            cx.simulate_click(point, Modifiers::none());
            cx.run_until_parked();
        }
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert_eq!(frame_area(&shell, id, cx), changed);
        assert!(drawn("map-polygon-error", cx));
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(!drawn("map-polygon-error", cx));
    }
}

#[gpui::test]
fn country_and_state_shading_in_both_themes(cx: &mut TestAppContext) {
    use crate::theme::ActiveTheme;
    use relatitor_core::basemap::{projection::LonLat, regions::Level};
    use relatitor_core::explore::filter::AreaFilter;

    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let Some((_dir, path)) = copy_of("typed") else {
            return;
        };
        let mut app = cx.clone();
        let (shell, cx) = open_shell(choice, &mut app);
        let id = open_map(&shell, &path, cx);
        let click = |selector: &'static str, cx: &mut VisualTestContext| {
            let pos = cx.debug_bounds(selector).unwrap().center();
            cx.simulate_click(pos, Modifiers::none());
            cx.run_until_parked();
        };
        click("explore-map-shade", cx);
        settle(&shell, cx, "country shading", |s, _| s.map_settled(id));
        let map = shell.read_with(cx, |s, _| s.map_view(id)).unwrap();
        shell.read_with(cx, |s, cx| {
            let map = map.read(cx);
            assert!(
                !map.overlays()
                    .iter()
                    .any(|l| matches!(l.shape, OverlayShape::Dots(_)))
            );
            let shade = s
                .explore
                .get(id)
                .unwrap()
                .map
                .points()
                .unwrap()
                .shading
                .as_ref()
                .unwrap();
            assert_eq!(
                (shade.level(), shade.total, shade.unassigned),
                (Level::Country, 8, 0)
            );
            let theme = cx.theme();
            assert_eq!(
                crate::ui::map::basemap::amounts(theme),
                [theme.h0, theme.h1, theme.h2, theme.h3, theme.h4]
            );
            assert!(!shade.frame(map.viewport())[1].is_empty());
        });
        for selector in [
            "explore-map-band-0",
            "explore-map-band-1",
            "explore-map-band-2",
            "explore-map-band-3",
            "explore-map-band-4",
        ] {
            assert!(drawn(selector, cx), "{selector}");
        }
        assert!(drawn("explore-map-near", cx));
        assert!(!drawn("explore-map-legend", cx));
        let p = map_point(&shell, id, LonLat::new(37., 0.), cx);
        cx.simulate_mouse_move(p, None, Modifiers::none());
        cx.run_until_parked();
        shell.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        assert!(drawn("explore-map-region-tooltip", cx));
        cx.simulate_click(p, Modifiers::none());
        cx.run_until_parked();
        settle(&shell, cx, "the Kenya filter", |s, _| s.map_settled(id));
        let Some(AreaFilter::Region { region, .. }) = frame_area(&shell, id, cx) else {
            panic!("region click did not set an area")
        };
        assert_eq!(region.name(), "Kenya");
        assert_eq!(in_filter_names(&shell, id, cx), ["Nairobi"]);
        shell.update(cx, |s, cx| s.clear_map_area(id, cx));
        cx.run_until_parked();
        click("explore-map-shade-level", cx);
        settle(&shell, cx, "state shading", |s, _| s.map_settled(id));
        shell.read_with(cx, |s, _| {
            let shade = s
                .explore
                .get(id)
                .unwrap()
                .map
                .points()
                .unwrap()
                .shading
                .as_ref()
                .unwrap();
            assert_eq!(shade.level(), Level::State);
        });
        click("explore-map-shade", cx);
        settle(&shell, cx, "dots", |s, _| s.map_settled(id));
        assert!(drawn("explore-map-legend", cx));
        assert!(map.read_with(cx, |m, _| {
            m.overlays()
                .iter()
                .any(|l| matches!(l.shape, OverlayShape::Dots(_)))
        }));
    }
}

/// #693. A same-named state in Venezuela must not move a city in Spain.
#[gpui::test]
fn map_positions_keep_merida_and_its_roads_in_spain_until_previewed(cx: &mut TestAppContext) {
    use crate::shell::tests::press;
    use relatitor_core::basemap::projection::{GeoBox, LonLat};
    use relatitor_core::explore::filter::AreaFilter;

    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let Some((_dir, path)) = copy_of("lens.rl") else {
            return;
        };
        let before = std::fs::read(&path).unwrap();
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(choice, &mut app);
        cx.simulate_resize(size(px(1280.), px(800.)));
        let id = open_lines(&shell, &path, cx);
        pick_lines(&shell, id, "City -ROAD-> City", cx);
        let cities = places(&shell, id, cx);
        assert_eq!(cities.len(), 11);
        assert!(cities.iter().all(|p| p.caption != "Gridtown"));
        assert!(drawn("explore-map-not-mappable", cx));
        let i = cities.iter().position(|p| p.id == "5").unwrap();
        let stored = LonLat::new(-6.3437, 38.9161);
        assert_eq!(cities[i].at, stored);
        let preview = shell.read_with(cx, |s, _| {
            s.explore.get(id).unwrap().map.matches.hits["5"].label
        });
        let map = shell.read_with(cx, |s, _| s.map_view(id)).unwrap();
        let pairs = shell.read_with(cx, |s, _| s.map_line_pairs(id));
        let iberia = GeoBox::new(-10., 36., 3., 44.);
        let check = |on: bool, cx: &mut VisualTestContext| {
            let at = if on { preview } else { stored };
            let position = map_point(&shell, id, at, cx);
            map.read_with(cx, |m, _| {
                assert_eq!(m.fit_target().contains(preview), on);
                let layers = m.overlays();
                let OverlayShape::Arcs(arcs) = &layers[0].shape else {
                    panic!("no roads")
                };
                let OverlayShape::Dots(dots) = &layers[1].shape else {
                    panic!("no cities")
                };
                assert_eq!((dots[i].at, dots[i].area), (at, on));
                assert_eq!(m.dot_at(position), Some((PLACES_LAYER.into(), i)));
                assert_eq!(arcs.len(), 13);
                for (arc, pair) in arcs.iter().zip(&pairs) {
                    for (node, end) in [(&pair.from_id, arc.from), (&pair.to_id, arc.to)] {
                        if node == "5" {
                            assert_eq!(end, at);
                        } else {
                            assert!(iberia.contains(end));
                        }
                    }
                }
            });
        };
        check(false, cx);
        let position = map_point(&shell, id, stored, cx);
        cx.simulate_mouse_move(position, None, Modifiers::none());
        cx.run_until_parked();
        assert!(drawn("explore-map-tooltip", cx));
        let review = cx.debug_bounds("explore-area-matches").unwrap();
        cx.simulate_click(review.center(), Modifiers::none());
        cx.run_until_parked();
        let panel = cx.debug_bounds("explore-map-side").unwrap();
        for selector in ["Merida · #5 → Mérida, Venezuela", "explore-area-switch-0"] {
            let bounds = cx.debug_bounds(selector).expect(selector);
            assert!(panel.contains(&bounds.origin) && panel.contains(&bounds.bottom_right()));
        }
        press("tab space", cx);
        check(true, cx);
        for enabled in [true, false] {
            let point = if enabled { preview } else { stored };
            let position = map_point(&shell, id, point, cx);
            cx.simulate_mouse_move(position, None, Modifiers::none());
            cx.run_until_parked();
            assert!(map.read_with(cx, |m, _| m.hovered().is_some()));
            press("enter", cx);
            check(!enabled, cx);
            assert!(map.read_with(cx, |m, _| m.hovered().is_none()));
            shell.read_with(cx, |s, _| {
                let lens = &s.explore.get(id).unwrap().map;
                assert_eq!((lens.hovered, lens.lines.hovered), (None, None));
            });
        }
        press("enter", cx);
        check(false, cx);

        // Even with the preview enabled, the box and Table use the stored point.
        press("space", cx);
        check(true, cx);
        let area = AreaFilter::Box {
            property: "location".into(),
            west: iberia.west,
            south: iberia.south,
            east: iberia.east,
            north: iberia.north,
        };
        shell.update(cx, |s, cx| s.set_map_area(id, Some(area), cx).unwrap());
        settle(&shell, cx, "the Iberian box", |s, _| s.map_settled(id));
        assert_eq!(in_filter_names(&shell, id, cx).len(), 11);
        check(true, cx);
        assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Table, cx)));
        settle(&shell, cx, "the City table", |s, cx| {
            s.explore_lens_settled(id, cx)
        });
        assert_eq!(
            shell.read_with(cx, |s, cx| s.explore_match_count(id, cx)),
            Some(11)
        );
        assert!(
            std::fs::read(&path).unwrap() == before,
            "source bundle changed"
        );
    }
}

#[gpui::test]
fn matched_country_replaces_the_dot_and_anchors_its_roads(cx: &mut TestAppContext) {
    for choice in [ThemeChoice::Light, ThemeChoice::Dark] {
        let Some((_dir, path)) = copy_of("lens") else {
            return;
        };
        {
            let db = relate::Database::open(path.to_str().unwrap()).unwrap();
            db.connect().unwrap().query("MATCH (c:City) SET c.name = CASE WHEN c.id=2 THEN 'Portugal' ELSE 'Village ' + toString(c.id) END").unwrap();
            db.checkpoint().unwrap();
        }
        let mut app = cx.clone();
        let (shell, cx) = open_shell(choice, &mut app);
        let id = open_lines(&shell, &path, cx);
        let found = places(&shell, id, cx);
        let (i, place) = found
            .iter()
            .enumerate()
            .find(|(_, p)| p.caption == "Portugal")
            .unwrap();
        let map = shell.read_with(cx, |s, _| s.map_view(id)).unwrap();
        let label = shell.read_with(cx, |s, _| {
            let matches = &s.explore.get(id).unwrap().map.matches;
            assert_eq!(matches.hits.len(), 1);
            matches.label(&place.id).unwrap()
        });
        assert_ne!(label, place.at);
        settle(&shell, cx, "Portugal label", |_, cx| {
            map.read(cx)
                .painted_labels()
                .iter()
                .any(|l| l.name == "Portugal")
        });
        assert_eq!(
            map.read_with(cx, |m, _| m.painted_points().len()),
            found.len() - 1
        );
        pick_lines(&shell, id, "City -ROAD-> City", cx);
        let pairs = shell.read_with(cx, |s, _| s.map_line_pairs(id));
        let to = pairs
            .iter()
            .position(|pair| pair.to_id == place.id)
            .expect("a road to Portugal");
        let check = |on: bool, cx: &mut VisualTestContext| {
            map.read_with(cx, |m, _| {
                let at = if on { label } else { place.at };
                let layers = m.overlays();
                let OverlayShape::Arcs(arcs) = &layers[0].shape else {
                    panic!("no roads")
                };
                let OverlayShape::Dots(markers) = &layers[1].shape else {
                    panic!("no place markers")
                };
                let OverlayShape::Points(ends) = &layers[3].shape else {
                    panic!("no endpoints")
                };
                assert_eq!(arcs[to].to, at);
                assert_eq!(markers[i].area, on);
                assert_eq!(markers[i].at, at);
                assert_eq!(ends.contains(&place.at), !on);
            });
        };
        check(true, cx);
        assert!(drawn("explore-area-count", cx));
        for selector in ["explore-area-matches", "explore-area-switch-0"] {
            let at = cx.debug_bounds(selector).expect(selector).center();
            cx.simulate_click(at, Modifiers::none());
            cx.run_until_parked();
        }
        check(false, cx);
        shell.read_with(cx, |s, _| {
            let db = s.workspace().get(id).unwrap();
            let relatitor_core::shell::PreferencesState::Loaded(prefs) = db.preferences() else {
                panic!("no preferences")
            };
            assert!(prefs.place_dots.contains(&place.id));
        });
    }
}

/// #554: wrap the point predicate and the weight expression in the narrow
/// side panel, but copy the original statement without soft line breaks.
#[gpui::test]
fn map_preview_wraps_long_clauses_and_copies_the_original(cx: &mut TestAppContext) {
    let Some((_dir, path)) = copy_of("typed") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, cx);
    let id = open_map(&shell, &path, cx);
    let Some(Presentation::Ready(read)) = shell.read_with(cx, |s, _| s.map_presentation(id)) else {
        panic!("no places");
    };
    let statement = &read.points.statement.statement;
    assert!(statement.contains("place.srid"));
    assert!(statement.contains("AS weight"));
    let count = statement.lines().count() as f32;
    let height = crate::typography::MONO.line_height_px();
    let minimum = px(18. + (count - 1.) * 3. + (count + 2.) * height);
    for width in [1172., 1600.] {
        cx.simulate_resize(size(px(width), px(762.)));
        cx.run_until_parked();
        let preview = cx.debug_bounds("explore-map-statement").unwrap();
        let side = cx.debug_bounds("explore-map-side").unwrap();
        assert!(preview.right() < side.right());
        assert!(preview.size.height >= minimum, "{preview:?}");
    }
    let copy = cx.debug_bounds("explore-map-copy").unwrap();
    cx.simulate_click(copy.center(), Modifiers::none());
    cx.run_until_parked();
    let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_ref(), Some(statement));
}
