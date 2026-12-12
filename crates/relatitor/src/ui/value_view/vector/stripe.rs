//! The stripe: one column per dimension, on one canvas.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyView, App, BorderStyle, Bounds, Context, ElementId, Entity, Pixels, Subscription, Window,
    canvas, div, fill, point, prelude::*, px, quad, size,
};
use relatitor_core::vectors;

use crate::theme::{ActiveTheme, Theme, with_alpha};
use crate::ui::popover::Popover;
use crate::ui::tooltip::tooltip_body;

use super::quilt::VectorQuilt;
use super::{Picture, VectorState, child_id, vector_colour};

/// The stripe's height in logical pixels: readable inside a property row.
pub const STRIPE_HEIGHT: f32 = 16.;

/// The narrowest a stripe is drawn.
const MIN_WIDTH: f32 = 48.;

/// A run of pixel columns painted in one colour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StripeRun {
    /// The first column.
    pub start: usize,
    /// The number of columns.
    pub len: usize,
    /// The colour's place on the scale, -1 to 1.
    pub t: f32,
}

/// The runs to paint for `values` in `columns` columns. With at least as many
/// columns as values, each value has a column; with fewer, each column shows
/// the value of largest magnitude in its share, so a single spike in a sparse
/// vector stays visible. Neighbouring columns of the same colour are one run.
pub fn stripe_runs(values: &[f64], clip: f64, columns: usize) -> Vec<StripeRun> {
    let n = values.len();
    let columns = columns.min(n);
    let mut runs: Vec<StripeRun> = Vec::new();
    for column in 0..columns {
        let start = column * n / columns;
        let end = ((column + 1) * n / columns).max(start + 1);
        let strongest = values[start..end]
            .iter()
            .map(|&v| vectors::scaled(v, clip))
            .fold(0f32, |a, b| if b.abs() > a.abs() { b } else { a });
        match runs.last_mut() {
            Some(run) if run.t == strongest => run.len += 1,
            _ => runs.push(StripeRun {
                start: column,
                len: 1,
                t: strongest,
            }),
        }
    }
    runs
}

/// The index of the value under `x` pixels from the left of a stripe `width`
/// pixels wide that shows `n` values, or `None` outside it.
pub fn index_at(x: f32, width: f32, n: usize) -> Option<usize> {
    if n == 0 || width.is_nan() || width <= 0. || x.is_nan() || x < 0. || x > width {
        return None;
    }
    Some((((x / width) * n as f32).floor() as usize).min(n - 1))
}

/// Paints `picture` as a stripe in `bounds`: the runs, then a hairline frame
/// so an all-zero vector, which matches the canvas, still shows its extent.
fn paint_stripe(bounds: Bounds<Pixels>, picture: &Picture, theme: &Theme, window: &mut Window) {
    let values = &picture.data.values;
    let width = bounds.size.width / px(1.);
    let columns = (width.floor().max(1.)) as usize;
    let runs = stripe_runs(values, picture.summary.clip, columns);
    let shown = columns.min(values.len()).max(1) as f32;
    let column = bounds.size.width / shown;
    for run in runs {
        window.paint_quad(fill(
            Bounds::new(
                bounds.origin + point(column * run.start as f32, px(0.)),
                size(column * run.len as f32, bounds.size.height),
            ),
            vector_colour(run.t, theme),
        ));
    }
    window.paint_quad(quad(
        bounds,
        px(0.),
        with_alpha(theme.line, 0.),
        px(1.),
        theme.line,
        BorderStyle::Solid,
    ));
}

/// A vector as a stripe. Hover reads out the value under the pointer; a click
/// opens the quilt in a popover below the stripe.
#[derive(IntoElement)]
pub struct VectorStripe {
    id: ElementId,
    picture: Rc<Picture>,
    height: f32,
}

impl VectorStripe {
    pub fn new(id: impl Into<ElementId>, picture: Rc<Picture>) -> Self {
        Self {
            id: id.into(),
            picture,
            height: STRIPE_HEIGHT,
        }
    }
}

impl RenderOnce for VectorStripe {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let state = window.use_keyed_state(child_id(&self.id, "state"), cx, |_, _| {
            VectorState::default()
        });
        let open = state.read(cx).quilt_open;
        let n = self.picture.data.dimension();
        let drawn: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::default();
        let picture = self.picture.clone();
        let painted = drawn.clone();
        let picture_for_paint = picture.clone();
        let paint = canvas(
            move |bounds, _, _| painted.set(Some(bounds)),
            move |bounds, _, window, _| paint_stripe(bounds, &picture_for_paint, &theme, window),
        )
        .size_full();
        let on_move = state.clone();
        let on_leave = state.clone();
        let on_click = state.clone();
        let for_tooltip = state.clone();
        let tooltip_picture = picture.clone();
        let stripe = div()
            .id(self.id.clone())
            .debug_selector(|| "vector-stripe".into())
            .w_full()
            .min_w(px(MIN_WIDTH))
            .h(px(self.height))
            .cursor_pointer()
            .child(paint)
            .on_mouse_move(move |event, _, cx| {
                let Some(bounds) = drawn.get() else { return };
                let x = (event.position.x - bounds.left()) / px(1.);
                let index = index_at(x, bounds.size.width / px(1.), n);
                on_move.update(cx, |state, cx| {
                    if state.hovered != index {
                        state.hovered = index;
                        cx.notify();
                    }
                });
            })
            .on_hover(move |hovered, _, cx| {
                if !hovered {
                    on_leave.update(cx, |state, cx| {
                        state.hovered = None;
                        cx.notify();
                    });
                }
            })
            .tooltip(move |_, cx| Readout::view(for_tooltip.clone(), tooltip_picture.clone(), cx))
            .on_click(move |_, _, cx| {
                on_click.update(cx, |state, cx| {
                    state.quilt_open = !state.quilt_open;
                    cx.notify();
                });
            });
        let dismiss = state.clone();
        // The popover hangs from a hairline at the stripe's left edge, so the
        // quilt opens below the stripe, lined up with it.
        let quilt = Popover::new(child_id(&self.id, "quilt"), open)
            .trigger(div().w(px(1.)).h(px(self.height)))
            .content(VectorQuilt::new(
                child_id(&self.id, "quilt-panel"),
                picture,
                state,
            ))
            .on_dismiss(move |_, cx| {
                dismiss.update(cx, |state, cx| {
                    state.quilt_open = false;
                    state.quilt_hovered = None;
                    cx.notify();
                });
            });
        div()
            .relative()
            .w_full()
            .min_w(px(MIN_WIDTH))
            .child(stripe)
            .child(div().absolute().top_0().left_0().child(quilt))
    }
}

/// The hover readout: a tooltip that follows the value under the pointer.
struct Readout {
    state: Entity<VectorState>,
    picture: Rc<Picture>,
    _changes: Subscription,
}

impl Readout {
    fn view(state: Entity<VectorState>, picture: Rc<Picture>, cx: &mut App) -> AnyView {
        cx.new(|cx: &mut Context<Self>| Readout {
            _changes: cx.observe(&state, |_, _, cx| cx.notify()),
            state,
            picture,
        })
        .into()
    }

    /// The text shown, or `None` when no value is under the pointer.
    fn text(&self, cx: &App) -> Option<String> {
        let index = self.state.read(cx).hovered?;
        let value = *self.picture.data.values.get(index)?;
        Some(vectors::readout(index, value))
    }
}

impl Render for Readout {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let text = self
            .text(cx)
            .unwrap_or_else(|| self.picture.data.type_name());
        div()
            .pl(px(8.))
            .pt(px(10.))
            .child(tooltip_body(cx.theme(), text.into(), None))
    }
}
