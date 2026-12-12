//! The quilt: the stripe's values folded into a grid, in the stripe's popover.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, BorderStyle, Bounds, ElementId, Entity, Pixels, Window, canvas, div, fill, point,
    prelude::*, px, quad, size,
};
use relatitor_core::vectors;

use crate::icons::Icon;
use crate::theme::{ActiveTheme, Theme, with_alpha};
use crate::typography::{MONO, SMALL};
use crate::ui::button::Button;
use crate::ui::popover::{PANEL_WIDTH, popover_panel};

use super::{
    Picture, VectorState, badge_pill, child_id, copy_button, type_line_view, vector_colour,
};

/// About how wide the grid is drawn, in logical pixels.
pub const QUILT_WIDTH: f32 = 384.;

/// The smallest and largest side of a cell, in logical pixels.
const CELL_RANGE: (f32, f32) = (4., 16.);

/// The side of a cell for a grid of `columns`: [`QUILT_WIDTH`] shared out in
/// whole pixels, 8 for 48 columns and 16 for 24.
pub fn quilt_cell(columns: usize) -> f32 {
    if columns == 0 {
        return CELL_RANGE.1;
    }
    (QUILT_WIDTH / columns as f32)
        .floor()
        .clamp(CELL_RANGE.0, CELL_RANGE.1)
}

/// The index of the value in the cell at (`x`, `y`) pixels from the grid's top
/// left, for `cell`-pixel cells in `columns` columns holding `n` values, or
/// `None` outside the grid or past the last value.
pub fn quilt_index_at(x: f32, y: f32, cell: f32, columns: usize, n: usize) -> Option<usize> {
    if columns == 0 || cell.is_nan() || cell <= 0. || x.is_nan() || y.is_nan() || x < 0. || y < 0. {
        return None;
    }
    let column = (x / cell).floor() as usize;
    let row = (y / cell).floor() as usize;
    if column >= columns {
        return None;
    }
    let index = row * columns + column;
    (index < n).then_some(index)
}

fn paint_quilt(
    bounds: Bounds<Pixels>,
    picture: &Picture,
    columns: usize,
    cell: f32,
    hovered: Option<usize>,
    theme: &Theme,
    window: &mut Window,
) {
    let clip = picture.summary.clip;
    let side = px(cell);
    for (i, &value) in picture.data.values.iter().enumerate() {
        let origin =
            bounds.origin + point(side * (i % columns) as f32, side * (i / columns) as f32);
        window.paint_quad(fill(
            Bounds::new(origin, size(side, side)),
            vector_colour(vectors::scaled(value, clip), theme),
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
    if let Some(i) = hovered {
        let origin =
            bounds.origin + point(side * (i % columns) as f32, side * (i / columns) as f32);
        window.paint_quad(quad(
            Bounds::new(origin, size(side, side)),
            px(0.),
            with_alpha(theme.text, 0.),
            px(1.),
            theme.text,
            BorderStyle::Solid,
        ));
    }
}

/// The quilt panel: the type line, Copy and Close, the badges, the grid, and
/// the readout of the hovered cell.
#[derive(IntoElement)]
pub struct VectorQuilt {
    id: ElementId,
    picture: Rc<Picture>,
    state: Entity<VectorState>,
}

impl VectorQuilt {
    pub fn new(id: impl Into<ElementId>, picture: Rc<Picture>, state: Entity<VectorState>) -> Self {
        Self {
            id: id.into(),
            picture,
            state,
        }
    }
}

impl RenderOnce for VectorQuilt {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let n = self.picture.data.dimension();
        let (columns, rows) = vectors::quilt_grid(n);
        let cell = quilt_cell(columns);
        let grid = (cell * columns as f32, cell * rows as f32);
        let hovered = self.state.read(cx).quilt_hovered;
        let readout = match hovered.and_then(|i| Some((i, *self.picture.data.values.get(i)?))) {
            Some((i, value)) => vectors::readout(i, value),
            None => format!("{columns} × {rows} · hover a cell to read it"),
        };
        let drawn: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::default();
        let painted = drawn.clone();
        let picture = self.picture.clone();
        let paint_theme = theme.clone();
        let paint = canvas(
            move |bounds, _, _| painted.set(Some(bounds)),
            move |bounds, _, window, _| {
                paint_quilt(
                    bounds,
                    &picture,
                    columns,
                    cell,
                    hovered,
                    &paint_theme,
                    window,
                )
            },
        )
        .size_full();
        let on_move = self.state.clone();
        let on_leave = self.state.clone();
        let close = self.state.clone();
        let badges = vectors::badges(&self.picture.summary, None);
        popover_panel(&theme)
            .id(self.id.clone())
            .debug_selector(|| "vector-quilt".into())
            .w(px((grid.0 + 20.).max(PANEL_WIDTH)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(type_line_view(self.picture.type_line(), &theme)),
                    )
                    .child(copy_button(
                        child_id(&self.id, "copy"),
                        self.picture.clone(),
                    ))
                    .child(
                        Button::icon_only(child_id(&self.id, "close"), Icon::Close, "Close")
                            .on_click(move |_, _, cx| {
                                close.update(cx, |state, cx| {
                                    state.quilt_open = false;
                                    state.quilt_hovered = None;
                                    cx.notify();
                                })
                            }),
                    ),
            )
            .when(!badges.is_empty(), |this| {
                this.child(
                    div().flex().flex_wrap().gap(px(6.)).children(
                        badges.iter().enumerate().map(|(i, badge)| {
                            badge_pill(ElementId::named_usize("badge", i), badge)
                        }),
                    ),
                )
            })
            .child(
                div()
                    .id(child_id(&self.id, "grid"))
                    .flex_none()
                    .w(px(grid.0))
                    .h(px(grid.1))
                    .child(paint)
                    .on_mouse_move(move |event, _, cx| {
                        let Some(bounds) = drawn.get() else { return };
                        let offset = event.position - bounds.origin;
                        let index =
                            quilt_index_at(offset.x / px(1.), offset.y / px(1.), cell, columns, n);
                        on_move.update(cx, |state, cx| {
                            if state.quilt_hovered != index {
                                state.quilt_hovered = index;
                                cx.notify();
                            }
                        });
                    })
                    .on_hover(move |hovered, _, cx| {
                        if !hovered {
                            on_leave.update(cx, |state, cx| {
                                state.quilt_hovered = None;
                                cx.notify();
                            });
                        }
                    }),
            )
            .child(
                SMALL
                    .apply(div())
                    .font_family(MONO.face.family())
                    .text_color(theme.muted)
                    .child(readout),
            )
    }
}
