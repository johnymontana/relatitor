//! Tests for vector pictures: the colour scale, the stripe's runs and hit
//! testing, the quilt's grid, and, in a headless window, drawing, timing,
//! opening the quilt and Copy.

use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyView, Context, Modifiers, Render, TestAppContext, VisualTestContext, Window, div, point, px,
    size,
};
use relatitor_core::result::{Value, Vector};
use relatitor_core::settings::ThemeChoice;
use relatitor_core::vectors::{VectorBadge, VectorData};

use super::quilt::{quilt_cell, quilt_index_at};
use super::stripe::{STRIPE_HEIGHT, StripeRun, index_at, stripe_runs};
use super::*;
use crate::theme;
use crate::ui::value_view::{ValueView, Variant};

/// 1,536 values of both signs, none zero, of varied size.
fn dense(n: usize) -> Vec<f32> {
    (0..n)
        .map(|i| ((i * 7919 % 2003) as f32 / 1001.5 - 1.) * 0.1 + 0.0001)
        .collect()
}

/// Two colours equal to within rounding.
fn close(a: gpui::Rgba, b: gpui::Rgba) -> bool {
    [(a.r, b.r), (a.g, b.g), (a.b, b.b), (a.a, b.a)]
        .iter()
        .all(|(x, y)| (x - y).abs() < 1e-5)
}

#[test]
fn the_ends_and_middle_of_the_scale_are_the_tokens_in_both_themes() {
    for theme in [Theme::dark(), Theme::light()] {
        assert_eq!(vector_colour(-1., &theme), theme.dv_n3);
        assert_eq!(vector_colour(0., &theme), theme.dv_mid);
        assert_eq!(vector_colour(1., &theme), theme.dv_p3);
        assert!(close(vector_colour(-1. / 3., &theme), theme.dv_n1));
        assert!(close(vector_colour(2. / 3., &theme), theme.dv_p2));
        // Clamped, and a NaN is the middle.
        assert_eq!(vector_colour(-7., &theme), theme.dv_n3);
        assert_eq!(vector_colour(7., &theme), theme.dv_p3);
        assert_eq!(vector_colour(f32::NAN, &theme), theme.dv_mid);
    }
}

#[test]
fn the_scale_changes_with_the_theme() {
    let (dark, light) = (Theme::dark(), Theme::light());
    for t in [-1., -0.5, 0., 0.25, 1.] {
        assert_ne!(vector_colour(t, &dark), vector_colour(t, &light), "t = {t}");
    }
}

#[test]
fn between_stops_the_colour_is_a_mix_of_its_neighbours() {
    let theme = Theme::dark();
    let half = vector_colour(1. / 6., &theme);
    assert!(close(
        half,
        crate::theme::mix(theme.dv_mid, theme.dv_p1, 0.5)
    ));
}

#[test]
fn a_wide_stripe_gives_each_value_a_column() {
    let values = [0.5, -0.5, 0., 0., 1.];
    let runs = stripe_runs(&values, 1., 300);
    assert_eq!(
        runs,
        [
            StripeRun {
                start: 0,
                len: 1,
                t: 0.5
            },
            StripeRun {
                start: 1,
                len: 1,
                t: -0.5
            },
            StripeRun {
                start: 2,
                len: 2,
                t: 0.
            },
            StripeRun {
                start: 4,
                len: 1,
                t: 1.
            },
        ]
    );
    assert!(stripe_runs(&[], 1., 300).is_empty());
}

#[test]
fn a_narrow_stripe_keeps_a_lone_spike_visible() {
    let mut values = vec![0.; 1536];
    values[700] = -0.8;
    let runs = stripe_runs(&values, 0.8, 100);
    assert_eq!(runs.len(), 3, "zeros, the spike, zeros: {runs:?}");
    assert_eq!(runs[1].t, -1.);
    assert_eq!(runs.iter().map(|r| r.len).sum::<usize>(), 100);
    // 1,536 dense values in 300 columns are at most 300 quads.
    let dense: Vec<f64> = dense(1536).into_iter().map(f64::from).collect();
    assert!(stripe_runs(&dense, 0.1, 300).len() <= 300);
}

#[test]
fn the_hover_index_follows_the_pointer() {
    assert_eq!(index_at(0., 300., 1536), Some(0));
    assert_eq!(index_at(150., 300., 1536), Some(768));
    assert_eq!(index_at(299.9, 300., 1536), Some(1535));
    assert_eq!(index_at(300., 300., 1536), Some(1535), "the right edge");
    assert_eq!(index_at(-1., 300., 1536), None);
    assert_eq!(index_at(301., 300., 1536), None);
    assert_eq!(index_at(10., 300., 0), None);
    assert_eq!(index_at(10., 0., 8), None);
    // Wider than the values: each value has a band.
    assert_eq!(index_at(37., 300., 8), Some(0));
    assert_eq!(index_at(38., 300., 8), Some(1));
}

#[test]
fn quilt_cells_fit_the_grid() {
    assert_eq!(quilt_cell(48), 8.);
    assert_eq!(quilt_cell(24), 16.);
    assert_eq!(quilt_cell(4), 16.);
    assert_eq!(quilt_cell(200), 4.);
    assert_eq!(quilt_index_at(0., 0., 8., 48, 1536), Some(0));
    assert_eq!(quilt_index_at(9., 0., 8., 48, 1536), Some(1));
    assert_eq!(quilt_index_at(0., 9., 8., 48, 1536), Some(48));
    assert_eq!(quilt_index_at(383., 255., 8., 48, 1536), Some(1535));
    assert_eq!(
        quilt_index_at(385., 0., 8., 48, 1536),
        None,
        "past the columns"
    );
    assert_eq!(
        quilt_index_at(0., 300., 8., 48, 1536),
        None,
        "past the rows"
    );
    // 10 values in a 4-column grid: the last row has two cells.
    assert_eq!(quilt_index_at(9., 17., 8., 4, 10), Some(9));
    assert_eq!(quilt_index_at(17., 17., 8., 4, 10), None);
}

#[test]
fn badges_carry_an_icon_and_warnings_their_tone() {
    use crate::ui::pill::PillTone;
    assert_eq!(
        badges::badge_look(&VectorBadge::AllZero),
        (crate::icons::Icon::Warning, PillTone::Warning)
    );
    assert_eq!(
        badges::badge_look(&VectorBadge::Sparse),
        (crate::icons::Icon::Info, PillTone::Neutral)
    );
}

#[test]
fn the_comparison_line_names_shared_values_and_similarity() {
    let a = Picture::new(VectorData::from_vector(&Vector::float32(&[1., 0., 1., 0.])));
    let b = Picture::new(VectorData::from_vector(&Vector::float32(&[1., 1., 0., 0.])));
    assert_eq!(
        profile::comparison_text(&a, &b),
        "shared non-zero 1 · similarity 0.75"
    );
    let zero = Picture::new(VectorData::from_vector(&Vector::float32(&[0.; 4])));
    assert_eq!(
        profile::comparison_text(&a, &zero),
        "shared non-zero 0 · no similarity: a vector is all zero"
    );
    let short = Picture::new(VectorData::from_vector(&Vector::float32(&[1.; 3])));
    assert_eq!(
        profile::comparison_text(&a, &short),
        "dimensions differ · 4 and 3"
    );
}

/// One value drawn by the value view, in a window wide enough for a stripe.
struct OneValue {
    value: Value,
    variant: Variant,
}

impl Render for OneValue {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().p(px(20.)).w(px(520.)).child(
            ValueView::new("one", self.value.clone())
                .variant(self.variant)
                .expanded(true),
        )
    }
}

fn open(cx: &mut TestAppContext, value: Value, variant: Variant) -> &mut VisualTestContext {
    cx.update(|cx| {
        theme::init_for_tests(ThemeChoice::Dark, cx);
        crate::ui::init(cx);
    });
    let (_, cx) = cx.add_window_view(|_, _| OneValue { value, variant });
    cx.run_until_parked();
    cx
}

fn vector_1536() -> Value {
    Value::Vector(Vector::float32(&dense(1536)))
}

#[gpui::test]
fn a_1536_value_stripe_lays_out_and_paints(cx: &mut TestAppContext) {
    for variant in [Variant::Compact, Variant::Expanded] {
        let cx = open(cx, vector_1536(), variant);
        let stripe = cx.debug_bounds("vector-stripe").expect("a stripe is drawn");
        assert_eq!(stripe.size.height, px(STRIPE_HEIGHT));
        assert!(stripe.size.width > px(200.), "{stripe:?}");
        assert!(cx.debug_bounds("vector-quilt").is_none(), "closed at first");
    }
}

/// A stripe of 1,536 values alone.
struct StripeOnly(Rc<Picture>);

impl Render for StripeOnly {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(600.))
            .child(VectorStripe::new("timed", self.0.clone()))
    }
}

/// The mean time to lay out and paint a 1,536-value stripe, over 100 frames,
/// is inside a 60 Hz frame. Debug builds on shared CI machines are slower
/// than the app, so this is a ceiling, not a measure.
#[gpui::test]
fn a_1536_value_stripe_paints_inside_a_frame(cx: &mut TestAppContext) {
    cx.update(|cx| theme::init_for_tests(ThemeChoice::Dark, cx));
    let picture = Picture::new(VectorData::from_value(&vector_1536()).unwrap());
    let (view, cx) = cx.add_window_view(|_, _| StripeOnly(picture));
    cx.run_until_parked();
    let view = AnyView::from(view);
    const FRAMES: u32 = 100;
    let started = Instant::now();
    for _ in 0..FRAMES {
        let view = view.clone();
        cx.draw(point(px(0.), px(0.)), size(px(600.), px(40.)), |_, _| {
            view.into_any_element()
        });
    }
    let mean = started.elapsed() / FRAMES;
    eprintln!("vector stripe: mean layout and paint {mean:?} over {FRAMES} frames");
    assert!(
        mean < Duration::from_millis(16),
        "mean {mean:?} is over a frame"
    );
}

#[gpui::test]
fn a_click_on_the_stripe_opens_the_quilt(cx: &mut TestAppContext) {
    let cx = open(cx, vector_1536(), Variant::Compact);
    let stripe = cx.debug_bounds("vector-stripe").expect("a stripe");
    cx.simulate_click(stripe.center(), Modifiers::none());
    cx.run_until_parked();
    let quilt = cx.debug_bounds("vector-quilt").expect("the quilt opens");
    assert!(quilt.top() >= stripe.bottom(), "below the stripe");
    // 48 by 32 cells of 8 pixels, plus the panel's padding.
    assert!(quilt.size.width >= px(48. * 8.));
    // A click outside closes it.
    cx.simulate_click(point(px(5.), px(700.)), Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("vector-quilt").is_none(), "closed");
}

#[gpui::test]
fn escape_closes_the_quilt_opened_by_a_click(cx: &mut TestAppContext) {
    let cx = open(cx, vector_1536(), Variant::Compact);
    let stripe = cx.debug_bounds("vector-stripe").expect("a stripe");
    cx.simulate_click(stripe.center(), Modifiers::none());
    // The frame the quilt opens in, then the one after, when its panel takes
    // the focus.
    cx.run_until_parked();
    assert!(cx.debug_bounds("vector-quilt").is_some(), "the quilt opens");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("vector-quilt").is_none(),
        "Escape closes it"
    );
}

#[gpui::test]
fn copy_puts_the_raw_array_on_the_clipboard(cx: &mut TestAppContext) {
    let values = [0.12, -0.5, 0., 1., 0.25, 0.5, -0.75, 0.125];
    let cx = open(
        cx,
        Value::Vector(Vector::float32(&values)),
        Variant::Expanded,
    );
    let stripe = cx.debug_bounds("vector-stripe").expect("a stripe");
    // The Copy button is 26 pixels square, 6 pixels right of the stripe.
    let copy = point(stripe.right() + px(6. + 13.), stripe.center().y);
    cx.simulate_click(copy, Modifiers::none());
    cx.run_until_parked();
    let text = cx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .expect("text on the clipboard");
    assert_eq!(text, "[0.12, -0.5, 0.0, 1.0, 0.25, 0.5, -0.75, 0.125]");
    assert!(
        cx.debug_bounds("vector-quilt").is_none(),
        "Copy does not open the quilt"
    );
}

#[gpui::test]
fn a_list_of_eight_floats_is_a_stripe(cx: &mut TestAppContext) {
    let list = Value::List((0..8).map(|i| Value::Float(i as f64 / 8. - 0.4)).collect());
    for variant in [Variant::Compact, Variant::Expanded] {
        let cx = open(cx, list.clone(), variant);
        assert!(
            cx.debug_bounds("vector-stripe").is_some(),
            "{variant:?}: drawn as a vector"
        );
    }
}

#[gpui::test]
fn a_list_of_three_floats_stays_a_list(cx: &mut TestAppContext) {
    let list = Value::List(vec![
        Value::Float(0.1),
        Value::Float(0.2),
        Value::Float(0.3),
    ]);
    for variant in [Variant::Compact, Variant::Expanded] {
        let cx = open(cx, list.clone(), variant);
        assert!(
            cx.debug_bounds("vector-stripe").is_none(),
            "{variant:?}: still a list"
        );
    }
}

#[gpui::test]
fn every_picture_draws_in_both_themes(cx: &mut TestAppContext) {
    struct All;
    impl Render for All {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let a = Picture::new(VectorData::from_value(&vector_1536()).unwrap());
            let mut sparse = vec![0.; 1536];
            sparse[3] = 1.;
            let b = Picture::new(VectorData::from_vector(&Vector::float32(&sparse)));
            let zero = Picture::new(VectorData::from_vector(&Vector::float32(&[0.; 8])));
            div()
                .w(px(600.))
                .flex()
                .flex_col()
                .child(VectorStripe::new("a", a.clone()))
                .child(VectorStripe::new("zero", zero.clone()))
                .child(VectorProfile::new("profile", a.clone()).overlay(b))
                .child(VectorProfile::new("mismatch", a).overlay(zero))
                .children(identical_note(
                    &[("embedding", "embeddingList")],
                    crate::theme::ActiveTheme::theme(&**cx),
                ))
                .child(badge_pill(
                    "badge",
                    &VectorBadge::WrongDimension {
                        expected: 16,
                        found: 8,
                    },
                ))
        }
    }
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        cx.update(|cx| theme::init_for_tests(choice, cx));
        let (_, cx) = cx.add_window_view(|_, _| All);
        cx.run_until_parked();
    }
    assert!(identical_note(&[], &Theme::dark()).is_none());
}
