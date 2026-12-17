//! A native scatter. All hits, brushes and strokes share one transform.
use super::{Shell, Vectors};
use crate::theme::ActiveTheme;
use gpui::{
    App, BorderStyle, Bounds, ContentMask, Context, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PathBuilder, PinchEvent, Pixels, Point, Rgba, ScrollEvent, Window, canvas, div,
    point, prelude::*, px, quad, size,
};
use relatitor_core::{
    explore::scatter::{Plot, View, XY},
    shell::DatabaseId,
};
use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Surface {
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub(super) view: View,
    pub(super) lasso: bool,
    drag: Vec<XY>,
    start_pan: XY,
}

fn dimensions(bounds: Bounds<Pixels>) -> XY {
    [bounds.size.width.into(), bounds.size.height.into()]
}
fn local(bounds: Bounds<Pixels>, position: Point<Pixels>) -> XY {
    [
        (position.x - bounds.origin.x).into(),
        (position.y - bounds.origin.y).into(),
    ]
}

impl Surface {
    pub(super) fn visible(&self, plot: &Plot) -> usize {
        self.bounds.get().map_or(plot.dots.len(), |bounds| {
            plot.in_view(dimensions(bounds), self.view)
        })
    }

    pub(super) fn fit(&mut self) {
        self.view = View::default();
        self.drag.clear();
    }
    fn zoom(&mut self, position: Point<Pixels>, factor: f64) {
        if let Some(bounds) = self.bounds.get() {
            self.view
                .zoom(local(bounds, position), dimensions(bounds), factor);
        }
    }
    fn start(&mut self, position: Point<Pixels>) {
        if let Some(bounds) = self.bounds.get() {
            self.drag = vec![local(bounds, position)];
            self.start_pan = self.view.pan;
        }
    }
    fn update(&mut self, position: Point<Pixels>) -> bool {
        let (Some(first), Some(bounds)) = (self.drag.first().copied(), self.bounds.get()) else {
            return false;
        };
        let p = local(bounds, position);
        let last = self.drag.last().unwrap();
        if (p[0] - last[0]).hypot(p[1] - last[1]) < 3. {
            return false;
        }
        if !self.lasso {
            self.view.pan = std::array::from_fn(|i| self.start_pan[i] + p[i] - first[i]);
        }
        self.drag.push(p);
        true
    }
    fn finish(&mut self, plot: &Plot, position: Point<Pixels>) -> Option<(Vec<i64>, bool)> {
        if self.drag.is_empty() {
            return None;
        }
        self.update(position);
        let path = std::mem::take(&mut self.drag);
        let screen = plot.screen(dimensions(self.bounds.get()?), self.view);
        if path.len() == 1 {
            Some((screen.pick(&plot.dots, path[0]).into_iter().collect(), true))
        } else if self.lasso {
            Some((screen.lasso(&plot.dots, &path), false))
        } else {
            None
        }
    }

    #[cfg(test)]
    pub(super) fn at(&self, plot: &Plot, at: usize) -> Point<Pixels> {
        let bounds = self.bounds.get().expect("painted bounds");
        let position = plot
            .screen(dimensions(bounds), self.view)
            .position(plot.dots[at].point);
        window_point(bounds, position)
    }
}

fn window_point(bounds: Bounds<Pixels>, p: XY) -> Point<Pixels> {
    bounds.origin + point(px(p[0] as f32), px(p[1] as f32))
}

fn circle(
    window: &mut Window,
    at: Point<Pixels>,
    radius: f32,
    fill: Rgba,
    width: f32,
    stroke: Rgba,
) {
    let r = px(radius);
    window.paint_quad(quad(
        Bounds::new(at - point(r, r), size(r * 2., r * 2.)),
        r,
        fill,
        px(width),
        stroke,
        BorderStyle::Solid,
    ));
}

fn line(window: &mut Window, path: &[Point<Pixels>], closed: bool, colour: Rgba) {
    if path.len() < 2 {
        return;
    }
    let mut builder = PathBuilder::stroke(px(1.25));
    builder.add_polygon(path, closed);
    if let Ok(path) = builder.build() {
        window.paint_path(path, colour);
    }
}

pub(super) fn render(
    id: DatabaseId,
    v: &Vectors,
    plot: Arc<Plot>,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let theme = cx.theme().clone();
    let view = v.surface.view;
    let bounds_cell = v.surface.bounds.clone();
    let selection: HashSet<_> = v.selection.ids.iter().copied().collect();
    let hits: HashSet<_> = v.neighbours.hits.iter().map(|h| h.node.id).collect();
    let lasso = v.surface.lasso;
    let drag = if lasso {
        v.surface.drag.clone()
    } else {
        Vec::new()
    };
    // The footer renders before the canvas knows its new dimensions.
    // Update it once after a resize if the camera can exclude points.
    let owner = cx.entity_id();
    let plot_canvas = canvas(
        move |bounds, _, cx: &mut App| {
            let old = bounds_cell.replace(Some(bounds));
            if view.can_clip() && old.map(|b| b.size) != Some(bounds.size) {
                cx.defer(move |cx| cx.notify(owner));
            }
        },
        move |bounds, _, window, _| {
            let screen = plot.screen(dimensions(bounds), view);
            let at = |p| window_point(bounds, screen.position(p));
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                if selection.len() == 1
                    && !hits.is_empty()
                    && let Some(origin) = plot
                        .dots
                        .iter()
                        .find(|d| selection.contains(&d.point.id))
                        .map(|d| at(d.point))
                {
                    for dot in plot.dots.iter().filter(|d| hits.contains(&d.point.id)) {
                        line(window, &[origin, at(dot.point)], false, theme.muted);
                    }
                }
                for dot in &plot.dots {
                    let position = at(dot.point);
                    if !bounds.contains(&position) {
                        continue;
                    }
                    let fill = theme.label(dot.slot as usize).fill;
                    let selected = selection.contains(&dot.point.id);
                    let hit = hits.contains(&dot.point.id);
                    if selected || hit {
                        circle(
                            window,
                            position,
                            if selected { 9. } else { 6.5 },
                            theme.ground,
                            1.5,
                            if selected { theme.accent } else { theme.muted },
                        );
                    }
                    circle(
                        window,
                        position,
                        if selected { 5.5 } else { 3.8 },
                        fill,
                        0.5,
                        theme.ground,
                    );
                }
                let path = drag
                    .iter()
                    .map(|p| window_point(bounds, *p))
                    .collect::<Vec<_>>();
                line(window, &path, true, theme.accent);
            });
        },
    )
    .size_full();
    let finish = move |s: &mut Shell, e: &MouseUpEvent, _: &mut Window, cx: &mut Context<Shell>| {
        if let Some(v) = s.vector_view_mut(id)
            && let Some(plot) = v.plot.as_ref()
            && let Some((ids, search)) = v.surface.finish(plot, e.position)
        {
            s.select_vectors(id, ids, search, cx);
        }
    };
    div()
        .id("vectors-plot")
        .debug_selector(|| "vectors-plot".into())
        .size_full()
        .overflow_hidden()
        .when(lasso, |d| d.cursor_crosshair())
        .when(!lasso, |d| d.cursor_grab())
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                if let Some(v) = s.vector_view_mut(id).filter(|v| v.picker.is_none()) {
                    v.surface.start(e.position);
                    cx.notify();
                }
            }),
        )
        .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
            if let Some(v) = s.vector_view_mut(id)
                && v.surface.update(e.position)
            {
                cx.notify();
            }
        }))
        .on_mouse_up(MouseButton::Left, cx.listener(finish))
        .on_mouse_up_out(MouseButton::Left, cx.listener(finish))
        .on_scroll(cx.listener(move |s, e: &ScrollEvent, _, cx| {
            if let Some(v) = s.vector_view_mut(id) {
                let dy: f64 = e.delta.pixel_delta(px(28.)).y.into();
                v.surface.zoom(e.position, (dy * 0.005).exp());
                cx.notify();
            }
        }))
        .on_pinch(cx.listener(move |s, e: &PinchEvent, _, cx| {
            if let Some(v) = s.vector_view_mut(id) {
                v.surface.zoom(e.position, 1. + f64::from(e.delta));
                cx.notify();
            }
        }))
        .child(plot_canvas)
}
