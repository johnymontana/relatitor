//! The graph tools row, drawn headless (issue #267): at the default window
//! size and at the smallest, with both side panels open, every tool, the
//! count of what is in view and the search field are drawn whole inside the
//! row, and the search field has room for its whole placeholder. No graph
//! surface is made, so these run on every platform in CI.
//!
//! In tests GPUI shapes text with a stand-in text system whose glyphs are
//! wider than Public Sans, so text that fits here fits on screen too.

use std::time::{Duration, Instant};

use gpui::{Bounds, Hsla, Pixels, TextRun, VisualTestContext, font, px, size};
use relatitor_core::query::RunKind;
use relatitor_core::shell::{
    DEFAULT_WINDOW, DatabaseTab, INSPECTOR, MIN_WINDOW, RAIL_WIDTH, SIDEBAR,
};

use super::super::tests::{basic_copy, open_query, open_shell, run};
use super::SEARCH_WIDTH;
use crate::query_runner::POLL_INTERVAL;
use crate::typography::{BODY, INTERFACE_FAMILY};

const STATEMENT: &str = "MATCH (n)-[r]->(m) RETURN n, r, m LIMIT 50";

/// The placeholder of the graph search (`views/graph/mod.rs`).
const PLACEHOLDER: &str = "Search captions";

/// What the search field takes besides its text: 8 of padding and 1 of border
/// on each side, the search icon (14) and its gap (6), and the clear button
/// (18) and its gap (6) once there is text (`ui/text_input.rs`).
const FIELD_CHROME: f32 = 2. * (8. + 1.) + 14. + 6. + 18. + 6.;

/// Every tool of the Query row, by debug selector.
const TOOLS: &[&str] = &[
    "graph-zoom",
    "graph-drag-mode",
    "graph-style",
    "graph-expand",
    "graph-remove",
    "graph-layout",
    "graph-relayout",
    "graph-reset",
];

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("`{selector}` is drawn"))
}

fn inside(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    inner.left() >= outer.left()
        && inner.right() <= outer.right()
        && inner.top() >= outer.top()
        && inner.bottom() <= outer.bottom()
}

fn overlap(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    a.left() < b.right() && b.left() < a.right() && a.top() < b.bottom() && b.top() < a.bottom()
}

/// The laid-out width of the search placeholder at the field's text size.
fn placeholder_width(cx: &mut VisualTestContext) -> Pixels {
    cx.update(|window, _| {
        let run = TextRun {
            len: PLACEHOLDER.len(),
            font: font(INTERFACE_FAMILY),
            color: Hsla::default(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        window
            .text_system()
            .shape_line(PLACEHOLDER.into(), px(BODY.size), &[run], None)
            .width
    })
}

/// Checks the drawn row: every tool, the counts, the search and the match
/// count inside it and none over another, and the whole placeholder in
/// the field.
fn check_row(cx: &mut VisualTestContext, at: &str) {
    let row = bounds(cx, "graph-tools");
    let mut drawn: Vec<(&str, Bounds<Pixels>)> = Vec::new();
    let optional = cx
        .debug_bounds("graph-search-matches")
        .map(|_| "graph-search-matches");
    for &tool in TOOLS
        .iter()
        .chain(&["graph-counts", "graph-search"])
        .chain(optional.iter())
    {
        let each = bounds(cx, tool);
        assert!(
            each.size.width > px(0.) && each.size.height > px(0.),
            "{at}: `{tool}` is drawn with a size: {each:?}"
        );
        assert!(
            inside(each, row),
            "{at}: `{tool}` {each:?} is inside the row {row:?}"
        );
        for (other, its) in &drawn {
            assert!(
                !overlap(each, *its),
                "{at}: `{tool}` {each:?} and `{other}` {its:?} do not overlap"
            );
        }
        drawn.push((tool, each));
    }
    let search = bounds(cx, "graph-search");
    assert_eq!(
        search.size.width,
        px(SEARCH_WIDTH),
        "{at}: the search field"
    );
    let text = placeholder_width(cx);
    assert!(
        search.size.width - px(FIELD_CHROME) >= text,
        "{at}: the placeholder ({text:?} wide) fits in the field {search:?}"
    );
}

#[gpui::test]
fn the_tools_row_fits_with_both_panels_open(cx: &mut gpui::TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    run(&shell, id, STATEMENT, RunKind::Run, cx);

    // The default window, with the sidebar and the inspector at their
    // default widths.
    let row = bounds(cx, "graph-tools");
    let centre = DEFAULT_WINDOW.0 - RAIL_WIDTH - SIDEBAR.default - INSPECTOR.default;
    assert!(
        row.size.width <= px(centre + 1.),
        "both panels are open: the row is {row:?}, the centre {centre}"
    );
    check_row(cx, "1280 wide");

    // A search with matches adds the match count to the group.
    shell.update(cx, |s, cx| s.search_graph(id, "PERSON", cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("graph-search-matches").is_some());
    check_row(cx, "1280 wide, with matches");

    // The smallest window: both panels at their narrowest.
    cx.simulate_resize(size(px(MIN_WINDOW.0), px(MIN_WINDOW.1)));
    cx.run_until_parked();
    let row = bounds(cx, "graph-tools");
    assert!(
        row.size.width < px(centre),
        "the row is narrower at the smallest window: {row:?}"
    );
    check_row(cx, "smallest window");
}

/// The Overview's schema graph draws the same row with no counts and no
/// search: at the smallest window its tools are inside it, on one line.
#[gpui::test]
fn the_overview_row_fits_on_one_line(cx: &mut gpui::TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    open_query(&shell, &path, cx);
    cx.simulate_resize(size(px(MIN_WINDOW.0), px(MIN_WINDOW.1)));
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Overview, cx));
    let started = Instant::now();
    while cx.debug_bounds("graph-tools").is_none() {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the Overview's schema graph did not draw its tools"
        );
        cx.executor().advance_clock(POLL_INTERVAL);
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    let row = bounds(cx, "graph-tools");
    let zoom = bounds(cx, "graph-zoom");
    let drag = bounds(cx, "graph-drag-mode");
    assert!(inside(zoom, row) && inside(drag, row), "{row:?}");
    assert!(!overlap(zoom, drag));
    assert!(
        zoom.top() < drag.bottom() && drag.top() < zoom.bottom(),
        "one line: {zoom:?}, {drag:?}"
    );
    for absent in [
        "graph-counts",
        "graph-search",
        "graph-style",
        "graph-expand",
    ] {
        assert!(
            cx.debug_bounds(absent).is_none(),
            "no `{absent}` on the Overview"
        );
    }
}
