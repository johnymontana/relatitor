//! The list's row maths, and the list drawn headless: which rows it builds, where
//! it keeps its scroll position, and the keys.

use std::{cell::RefCell, collections::BTreeSet, rc::Rc};

use gpui::{
    Context, Entity, FocusHandle, Render, ScrollDelta, ScrollEvent, ScrollHandle, TestAppContext,
    VisualTestContext, canvas,
};
use relatitor_core::settings::ThemeChoice;

use super::*;
use crate::theme;
use crate::ui::virtual_table::{Column, VirtualTable};

#[test]
fn visible_rows_cover_the_viewport_and_no_more() {
    assert_eq!(visible_rows(0., 400., 20., 100_000), 0..20);
    // A row cut off at the bottom is in view.
    assert_eq!(visible_rows(0., 410., 20., 100_000), 0..21);
    // A row cut off at the top is in view.
    assert_eq!(visible_rows(10., 400., 20., 100_000), 0..21);
    assert_eq!(visible_rows(1_000_000., 400., 20., 100_000), 50_000..50_020);
    // Near the end the count stops it.
    assert_eq!(
        visible_rows(1_999_600., 400., 20., 100_000),
        99_980..100_000
    );
    assert_eq!(visible_rows(0., 400., 20., 5), 0..5);
}

#[test]
fn visible_rows_of_nothing_are_empty() {
    assert_eq!(visible_rows(0., 400., 20., 0), 0..0);
    assert_eq!(visible_rows(0., 0., 20., 10), 0..0);
    assert_eq!(visible_rows(0., 400., 0., 10), 0..0);
    assert_eq!(visible_rows(-50., 400., 20., 10), 0..10);
    assert!(visible_rows(9_999., 400., 20., 10).is_empty());
}

#[test]
fn a_page_is_the_whole_rows_in_view() {
    assert_eq!(page_rows(400., 20.), 20);
    assert_eq!(page_rows(410., 20.), 20);
    assert_eq!(page_rows(10., 20.), 1);
    assert_eq!(page_rows(400., 0.), 1);
}

#[test]
fn the_end_leaves_the_last_screen_in_view() {
    assert_eq!(max_scroll(100_000, 20., 400.), 1_999_600.);
    assert_eq!(max_scroll(5, 20., 400.), 0.);
}

#[test]
fn scroll_keys_are_bound_only_in_the_list_context() {
    let bindings = key_bindings();
    assert_eq!(bindings.len(), 6);
    for binding in bindings {
        assert_eq!(binding.predicate().expect("a context").to_string(), CONTEXT);
    }
}

#[test]
fn the_state_keeps_its_count_and_height() {
    let mut state = VirtualListState::fixed(10, px(20.));
    assert_eq!(state.row_height(), RowHeight::Fixed(px(20.)));
    state.set_count(100_000);
    assert_eq!(state.count(), 100_000);
    let mut measured = VirtualListState::measured(3);
    measured.set_count(7);
    assert_eq!(measured.count(), 7);
    measured.set_count(2);
    assert_eq!(measured.count(), 2);
    assert_eq!(measured.row_height(), RowHeight::Measured);
    assert_eq!(VirtualListState::fixed(0, px(20.)).first_visible(), 0);
}

/// The test view: a list 400 px tall that records every row it is asked for.
struct Harness {
    state: VirtualListState,
    list_focus: FocusHandle,
    other_focus: FocusHandle,
    built: Rc<RefCell<Vec<usize>>>,
}

/// The height of measured row `ix`: 20, 30 and 40 px in turn.
fn measured_height(ix: usize) -> f32 {
    20. + (ix % 3) as f32 * 10.
}

impl Render for Harness {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let built = self.built.clone();
        let measured = self.state.row_height() == RowHeight::Measured;
        div().size_full().track_focus(&self.other_focus).child(
            div().w(px(300.)).h(px(400.)).flex().flex_col().child(
                VirtualList::new("list", &self.state, move |ix, _, _| {
                    built.borrow_mut().push(ix);
                    let row = div().w_full();
                    if measured {
                        row.h(px(measured_height(ix))).into_any_element()
                    } else {
                        row.h_full().into_any_element()
                    }
                })
                .track_focus(&self.list_focus),
            ),
        )
    }
}

fn open(
    state: VirtualListState,
    cx: &mut TestAppContext,
) -> (Entity<Harness>, &mut VisualTestContext) {
    cx.update(|cx| {
        theme::init_for_tests(ThemeChoice::Dark, cx);
        cx.bind_keys(key_bindings());
    });
    let (harness, cx) = cx.add_window_view(|_, cx| Harness {
        state,
        list_focus: cx.focus_handle(),
        other_focus: cx.focus_handle(),
        built: Rc::default(),
    });
    cx.run_until_parked();
    (harness, cx)
}

/// The rows built since the last call, each once, and how many calls there were.
fn take_built(harness: &Entity<Harness>, cx: &mut VisualTestContext) -> (BTreeSet<usize>, usize) {
    harness.read_with(cx, |harness, _| {
        let calls: Vec<usize> = harness.built.borrow_mut().drain(..).collect();
        (calls.iter().copied().collect(), calls.len())
    })
}

fn redraw(harness: &Entity<Harness>, cx: &mut VisualTestContext) {
    harness.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
}

fn first_visible(harness: &Entity<Harness>, cx: &mut VisualTestContext) -> usize {
    harness.read_with(cx, |harness, _| harness.state.first_visible())
}

#[gpui::test]
fn a_fixed_list_builds_only_the_rows_in_view(cx: &mut TestAppContext) {
    let (harness, cx) = open(VirtualListState::fixed(100_000, px(20.)), cx);
    let (rows, calls) = take_built(&harness, cx);
    // 400 px of 20 px rows.
    assert_eq!(rows, (0..20).collect(), "rows built at the top");
    // GPUI's uniform_list measures one row (the first in view) twice a frame.
    assert!(calls <= 20 + 2, "{calls} calls for 20 rows");

    harness.update(cx, |harness, cx| {
        harness.state.scroll_to(50_000);
        cx.notify();
    });
    cx.run_until_parked();
    let (rows, calls) = take_built(&harness, cx);
    assert_eq!(rows, (50_000..50_020).collect(), "rows built at row 50,000");
    assert!(calls <= 20 + 2, "{calls} calls for 20 rows");
    assert_eq!(first_visible(&harness, cx), 50_000);

    // A redraw keeps the position.
    redraw(&harness, cx);
    assert_eq!(first_visible(&harness, cx), 50_000);
    assert_eq!(
        harness.read_with(cx, |h, _| h.state.visible_range()),
        Some(50_000..50_020)
    );
    let (rows, _) = take_built(&harness, cx);
    assert_eq!(rows, (50_000..50_020).collect());
}

#[gpui::test]
fn a_fixed_list_stops_at_its_end(cx: &mut TestAppContext) {
    let (harness, cx) = open(VirtualListState::fixed(100_000, px(20.)), cx);
    harness.update(cx, |harness, cx| {
        harness.state.scroll_to(usize::MAX);
        cx.notify();
    });
    cx.run_until_parked();
    take_built(&harness, cx);
    redraw(&harness, cx);
    assert_eq!(first_visible(&harness, cx), 99_980);
    let (rows, _) = take_built(&harness, cx);
    assert_eq!(rows, (99_980..100_000).collect());
}

#[gpui::test]
fn the_keys_scroll_the_focused_list(cx: &mut TestAppContext) {
    let (harness, cx) = open(VirtualListState::fixed(100_000, px(20.)), cx);
    harness.update_in(cx, |harness, window, cx| {
        window.focus(&harness.list_focus, cx)
    });
    cx.run_until_parked();

    cx.simulate_keystrokes("pagedown");
    assert_eq!(first_visible(&harness, cx), 20);
    cx.simulate_keystrokes("down down");
    assert_eq!(first_visible(&harness, cx), 22);
    cx.simulate_keystrokes("up");
    assert_eq!(first_visible(&harness, cx), 21);
    cx.simulate_keystrokes("pageup");
    assert_eq!(first_visible(&harness, cx), 1);
    cx.simulate_keystrokes("end");
    assert_eq!(first_visible(&harness, cx), 99_980);
    take_built(&harness, cx);
    redraw(&harness, cx);
    let (rows, _) = take_built(&harness, cx);
    assert_eq!(rows, (99_980..100_000).collect());
    cx.simulate_keystrokes("home");
    assert_eq!(first_visible(&harness, cx), 0);
}

#[gpui::test]
fn the_keys_do_nothing_when_the_list_is_not_focused(cx: &mut TestAppContext) {
    let (harness, cx) = open(VirtualListState::fixed(100_000, px(20.)), cx);
    harness.update_in(cx, |harness, window, cx| {
        window.focus(&harness.other_focus, cx)
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("pagedown end down");
    assert_eq!(first_visible(&harness, cx), 0);
}

#[gpui::test]
fn a_measured_list_builds_only_the_rows_in_view(cx: &mut TestAppContext) {
    let (harness, cx) = open(VirtualListState::measured(100_000), cx);
    let (rows, _) = take_built(&harness, cx);
    // Rows of 20, 30 and 40 px: twelve rows fill 360 px, two more pass 400 px.
    assert_eq!(rows, (0..14).collect(), "rows built at the top");

    harness.update(cx, |harness, cx| {
        harness.state.scroll_to(50_001);
        cx.notify();
    });
    cx.run_until_parked();
    let (rows, _) = take_built(&harness, cx);
    let first = *rows.first().expect("rows were built");
    let last = *rows.last().expect("rows were built");
    assert_eq!(first, 50_001);
    // Rows from 50,001 until 400 px are filled, and none after.
    let filled: f32 = (first..last).map(measured_height).sum();
    assert!(filled < 400., "{filled} px before the last row built");
    assert!(filled + measured_height(last) >= 400.);
    assert_eq!(rows.len(), last - first + 1, "{rows:?}");

    redraw(&harness, cx);
    assert_eq!(first_visible(&harness, cx), 50_001);
}

#[gpui::test]
fn the_keys_scroll_a_measured_list(cx: &mut TestAppContext) {
    let (harness, cx) = open(VirtualListState::measured(1_000), cx);
    harness.update_in(cx, |harness, window, cx| {
        window.focus(&harness.list_focus, cx)
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    assert_eq!(first_visible(&harness, cx), 1);
    cx.simulate_keystrokes("pagedown");
    cx.run_until_parked();
    assert!(first_visible(&harness, cx) > 1);
    cx.simulate_keystrokes("end");
    cx.run_until_parked();
    assert!(
        first_visible(&harness, cx) > 980,
        "{}",
        first_visible(&harness, cx)
    );
    cx.simulate_keystrokes("home");
    cx.run_until_parked();
    assert_eq!(first_visible(&harness, cx), 0);
}

#[test]
fn only_a_mainly_vertical_scroll_is_kept_from_the_scrollers_around() {
    assert!(mainly_vertical(point(px(0.), px(-200.))));
    assert!(mainly_vertical(point(px(3.), px(-4.))));
    assert!(!mainly_vertical(point(px(-100.), px(0.))));
    assert!(!mainly_vertical(point(px(-4.), px(3.))));
    // A diagonal at 45 degrees, or no movement at all, goes on.
    assert!(!mainly_vertical(point(px(5.), px(5.))));
    assert!(!mainly_vertical(point(px(0.), px(0.))));
}

/// What the nested test view puts inside its scrolling panel.
#[derive(Clone, Copy, PartialEq)]
enum Inner {
    List,
    Table,
    /// A table whose columns fit its width, so it does not scroll sideways.
    NarrowTable,
}

/// A panel 500 px tall that scrolls up and down, holding 100 px of space, a list
/// or a table 300 px tall and 600 px wide, then 600 px more of space. The list
/// sits from 100 to 400 px down the window.
struct Nested {
    inner: Inner,
    state: VirtualListState,
    panel: ScrollHandle,
    /// Where the first column of the first row in view was drawn, left edge.
    first_cell_x: Rc<RefCell<Option<Pixels>>>,
}

/// The table's columns: 20 of 90 px, 1,800 px in all, three times its width.
const TABLE_COLUMNS: usize = 20;
/// The narrow table's columns: 3 of 90 px, 270 px in all, less than its width.
const NARROW_TABLE_COLUMNS: usize = 3;

impl Render for Nested {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let inner = match self.inner {
            Inner::List => VirtualList::new("list", &self.state, |ix, _, _| {
                // A measured list can scroll only as far as the rows it has
                // measured, so the last row in view must reach past the bottom.
                div().w_full().h(px(measured_height(ix))).into_any_element()
            })
            .into_any_element(),
            Inner::Table | Inner::NarrowTable => {
                let first_cell_x = self.first_cell_x.clone();
                let count = if self.inner == Inner::Table {
                    TABLE_COLUMNS
                } else {
                    NARROW_TABLE_COLUMNS
                };
                let columns: Vec<Column> = (0..count)
                    .map(|col| Column::new(format!("c{col}"), px(90.)))
                    .collect();
                VirtualTable::new("table", &self.state, columns, move |_, col, _, _| {
                    let first_cell_x = first_cell_x.clone();
                    canvas(
                        move |bounds, _, _| {
                            if col == 0 {
                                *first_cell_x.borrow_mut() = Some(bounds.origin.x);
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .size_full()
                    .into_any_element()
                })
                .into_any_element()
            }
        };
        div().size_full().child(
            div()
                .id("panel")
                .w(px(600.))
                .h(px(500.))
                .overflow_y_scroll()
                .track_scroll(&self.panel)
                .child(div().h(px(100.)).flex_none())
                .child(
                    div()
                        .w(px(600.))
                        .h(px(300.))
                        .flex_none()
                        .flex()
                        .flex_col()
                        .child(inner),
                )
                .child(div().h(px(600.)).flex_none()),
        )
    }
}

fn open_nested(
    inner: Inner,
    state: VirtualListState,
    cx: &mut TestAppContext,
) -> (Entity<Nested>, &mut VisualTestContext) {
    cx.update(|cx| theme::init_for_tests(ThemeChoice::Light, cx));
    let (nested, cx) = cx.add_window_view(|_, _| Nested {
        inner,
        state,
        panel: ScrollHandle::new(),
        first_cell_x: Rc::default(),
    });
    cx.run_until_parked();
    (nested, cx)
}

/// Scrolls by `delta` pixels with the pointer at `at`, then lets the view redraw.
fn wheel(cx: &mut VisualTestContext, at: (f32, f32), delta: (f32, f32)) {
    cx.simulate_event(ScrollEvent {
        position: point(px(at.0), px(at.1)),
        delta: ScrollDelta::Pixels(point(px(delta.0), px(delta.1))),
        ..Default::default()
    });
    cx.run_until_parked();
}

fn panel_offset(nested: &Entity<Nested>, cx: &mut VisualTestContext) -> Point<Pixels> {
    nested.read_with(cx, |n, _| n.panel.offset())
}

fn nested_first_visible(nested: &Entity<Nested>, cx: &mut VisualTestContext) -> usize {
    nested.read_with(cx, |n, _| n.state.first_visible())
}

fn first_cell_x(nested: &Entity<Nested>, cx: &mut VisualTestContext) -> Pixels {
    nested
        .read_with(cx, |n, _| *n.first_cell_x.borrow())
        .expect("the first column was drawn")
}

/// The pointer over the list.
const OVER_LIST: (f32, f32) = (300., 250.);
/// The pointer over a table's header row, which takes its top 20 px or so.
const OVER_HEADER: (f32, f32) = (300., 105.);
/// The pointer over the panel, above the list.
const OVER_PANEL: (f32, f32) = (300., 50.);

#[gpui::test]
fn a_scroll_over_a_fixed_list_leaves_the_panel_where_it_was(cx: &mut TestAppContext) {
    let (nested, cx) = open_nested(Inner::List, VirtualListState::fixed(10_000, px(20.)), cx);
    wheel(cx, OVER_LIST, (0., -200.));
    assert_eq!(nested_first_visible(&nested, cx), 10, "the list scrolled");
    assert_eq!(
        panel_offset(&nested, cx),
        Point::default(),
        "the panel did not"
    );
    // Back to the top and past it: the list stops there and the panel stays put.
    wheel(cx, OVER_LIST, (0., 1_000.));
    assert_eq!(nested_first_visible(&nested, cx), 0);
    assert_eq!(panel_offset(&nested, cx), Point::default());
}

#[gpui::test]
fn a_scroll_over_a_measured_list_leaves_the_panel_where_it_was(cx: &mut TestAppContext) {
    let (nested, cx) = open_nested(Inner::List, VirtualListState::measured(10_000), cx);
    wheel(cx, OVER_LIST, (0., -200.));
    assert!(nested_first_visible(&nested, cx) > 0, "the list scrolled");
    assert_eq!(
        panel_offset(&nested, cx),
        Point::default(),
        "the panel did not"
    );
}

#[gpui::test]
fn a_scroll_over_the_panel_outside_the_list_scrolls_the_panel(cx: &mut TestAppContext) {
    let (nested, cx) = open_nested(Inner::List, VirtualListState::fixed(10_000, px(20.)), cx);
    wheel(cx, OVER_PANEL, (0., -40.));
    assert_eq!(panel_offset(&nested, cx), point(px(0.), px(-40.)));
    assert_eq!(
        nested_first_visible(&nested, cx),
        0,
        "the list did not move"
    );
}

#[gpui::test]
fn a_table_in_a_scrolling_panel_scrolls_sideways_and_keeps_up_and_down(cx: &mut TestAppContext) {
    let (nested, cx) = open_nested(Inner::Table, VirtualListState::fixed(10_000, px(20.)), cx);
    let left = first_cell_x(&nested, cx);

    // Sideways over the rows: the table's columns move left, the rows do not.
    wheel(cx, OVER_LIST, (-100., 0.));
    assert_eq!(
        first_cell_x(&nested, cx),
        left - px(100.),
        "the table scrolled sideways"
    );
    assert_eq!(
        nested_first_visible(&nested, cx),
        0,
        "the rows did not move"
    );

    // Up and down over the rows: the rows move, the panel does not.
    let panel = panel_offset(&nested, cx);
    wheel(cx, OVER_LIST, (0., -200.));
    assert_eq!(nested_first_visible(&nested, cx), 10, "the rows scrolled");
    assert_eq!(panel_offset(&nested, cx), panel, "the panel did not");
}

#[gpui::test]
fn a_sideways_scroll_over_a_table_leaves_the_panel_where_it_was(cx: &mut TestAppContext) {
    let (nested, cx) = open_nested(Inner::Table, VirtualListState::fixed(10_000, px(20.)), cx);
    let left = first_cell_x(&nested, cx);

    // Over the rows: the table moves sideways, the panel does not move at all.
    wheel(cx, OVER_LIST, (-100., 0.));
    assert_eq!(
        first_cell_x(&nested, cx),
        left - px(100.),
        "the table scrolled"
    );
    assert_eq!(
        panel_offset(&nested, cx),
        Point::default(),
        "the panel did not"
    );

    // Over the header row: the same.
    wheel(cx, OVER_HEADER, (-100., 0.));
    assert_eq!(
        first_cell_x(&nested, cx),
        left - px(200.),
        "the table scrolled"
    );
    assert_eq!(
        panel_offset(&nested, cx),
        Point::default(),
        "the panel did not"
    );

    // Back to the left end and past it: the table stops there, the panel stays.
    wheel(cx, OVER_LIST, (1_000., 0.));
    assert_eq!(
        first_cell_x(&nested, cx),
        left,
        "the table is at its left end"
    );
    assert_eq!(panel_offset(&nested, cx), Point::default());

    // A diagonal that is mainly sideways is the table's too.
    wheel(cx, OVER_LIST, (-60., 20.));
    assert_eq!(first_cell_x(&nested, cx), left - px(60.));
    assert_eq!(panel_offset(&nested, cx), Point::default());

    // Up and down over the header, where there are no rows, is the panel's.
    wheel(cx, OVER_HEADER, (0., -40.));
    assert_eq!(panel_offset(&nested, cx), point(px(0.), px(-40.)));
    assert_eq!(
        nested_first_visible(&nested, cx),
        0,
        "the rows did not move"
    );
}

#[gpui::test]
fn a_sideways_scroll_over_a_table_that_fits_leaves_the_panel_where_it_was(cx: &mut TestAppContext) {
    let (nested, cx) = open_nested(
        Inner::NarrowTable,
        VirtualListState::fixed(10_000, px(20.)),
        cx,
    );
    let left = first_cell_x(&nested, cx);
    for at in [OVER_LIST, OVER_HEADER] {
        wheel(cx, at, (-100., 0.));
        assert_eq!(first_cell_x(&nested, cx), left, "the columns fit: no move");
        assert_eq!(
            panel_offset(&nested, cx),
            Point::default(),
            "the panel did not move"
        );
    }
    // Up and down still work: over the rows they move the rows only.
    wheel(cx, OVER_LIST, (0., -200.));
    assert_eq!(nested_first_visible(&nested, cx), 10, "the rows scrolled");
    assert_eq!(panel_offset(&nested, cx), Point::default());
}
