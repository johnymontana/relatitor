//! The Map lens, headless (issue #49). No graph surface is made
//! (`SurfacePolicy::Never`), so these run on every platform in CI.
//!
//! The fixture tests open copies of `typed` and `lens` from `fixtures/out` in
//! a temporary folder. A missing fixture skips with a message unless
//! `RELATITOR_REQUIRE_FIXTURES=1`, as in CI.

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
use super::{Loaded, PLACES_LAYER, dots};
use crate::query_runner::POLL_INTERVAL;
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
        basemap_words(4.25),
        "Zoom 4.2 · Shading later · Lines later"
    );
    assert_eq!(in_view_words(1), "1 place in view");
    assert_eq!(in_view_words(1_200), "1,200 places in view");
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
    assert_eq!(count_words(&points(11, 11)), "11 places");
    assert_eq!(count_words(&points(1, 1)), "1 place");
    assert_eq!(
        count_words(&points(5, 11)),
        "5 of 11 places, the heaviest first"
    );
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
