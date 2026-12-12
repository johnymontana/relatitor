//! The list's row maths, and the list drawn headless: which rows it builds, where
//! it keeps its scroll position, and the keys.

use std::{cell::RefCell, collections::BTreeSet, rc::Rc};

use gpui::{Context, Entity, FocusHandle, Render, TestAppContext, VisualTestContext};
use relatitor_core::settings::ThemeChoice;

use super::*;
use crate::theme;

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
