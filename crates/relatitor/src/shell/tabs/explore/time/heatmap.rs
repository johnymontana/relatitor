//! The year heatmap: one cell per day, a row per weekday in the system's
//! order and a column per week, with the months named above. Days are shaded
//! with the amounts scale in four bands (`h1` to `h4`, ADR-0018) and a day
//! with no nodes takes the empty step, `h0`. The strong end of the scale is
//! the one furthest from the canvas, so it reverses between themes.
//!
//! Hovering a day shows its date and count. Pressing a day and releasing it
//! selects it; dragging across days selects them all. The selected days take
//! the selection treatment: the selection ring, with its halo in the light
//! theme, the only yellow in the view.

use gpui::{
    AnyElement, BoxShadow, Context, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Rgba, div, point, prelude::*, px,
};
use relatitor_core::explore::time::{
    DayCounts, HeatCell, Weekday, busiest_words, cell_words, heatmap as cells, heatmap_columns,
    month_columns, month_name, weekday_order,
};
use relatitor_core::result::Date;
use relatitor_core::shell::DatabaseId;

use crate::shell::Shell;
use crate::theme::Theme;
use crate::typography::MONO;
use crate::ui::tooltip::Tooltip;

/// The side of a day's cell, in pixels.
pub const CELL: f32 = 12.;
/// The space between cells.
pub const GAP: f32 = 2.;
/// The width of the weekday names on the left.
const DAYS_WIDTH: f32 = 30.;

/// The colour of band `band` (0 to 3) of the amounts scale: `h1` to `h4`.
pub fn band_colour(theme: &Theme, band: u8) -> Rgba {
    match band {
        0 => theme.h1,
        1 => theme.h2,
        2 => theme.h3,
        _ => theme.h4,
    }
}

/// The fill of a day: its band's colour, or the empty step for none.
pub fn cell_colour(theme: &Theme, band: Option<u8>) -> Rgba {
    band.map_or(theme.h0, |b| band_colour(theme, b))
}

/// The debug selector of a day's cell: `time-cell-2024-03-01`.
pub fn cell_selector(day: Date) -> String {
    format!("time-cell-{day}")
}

/// The debug selector of the mark inside a selected day's cell:
/// `time-selected-2024-03-01`.
pub fn selected_selector(day: Date) -> String {
    format!("time-selected-{day}")
}

/// Whether `day` is within the selected days.
fn is_selected(day: Date, selected: Option<(Date, Date)>) -> bool {
    selected.is_some_and(|(first, last)| first <= day && day <= last)
}

/// The selection ring and, in the light theme, the yellow band around it.
pub(super) fn selection_halo(theme: &Theme) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: theme.select_halo.into(),
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(2.),
        inset: false,
    }]
}

/// Break at whole months, leaving at least 7 px per day plus the gap.
/// Each half occupies at most 28 weeks, each quarter at most 14.
fn months_per_row(width: f32, columns: usize) -> usize {
    let capacity = ((width - DAYS_WIDTH) / (7. + GAP)) as usize;
    if capacity >= columns {
        12
    } else if capacity >= 28 {
        6
    } else {
        3
    }
}

/// The heatmap of one year, with its legend.
pub fn heatmap(
    id: DatabaseId,
    days: &DayCounts,
    first: Weekday,
    selected: Option<(Date, Date)>,
    width: f32,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let columns = usize::from(heatmap_columns(days.year, first));
    let per_row = months_per_row(width, columns);
    let starts = month_columns(days.year, first);
    let order = weekday_order(first);
    let mut rows = vec![Vec::new(); 12 / per_row];
    for cell in cells(days, first) {
        rows[usize::from(cell.date.month - 1) / per_row].push(cell);
    }
    // Keep one drag target for the entire year, including across row breaks.
    let grid = div()
        .id("explore-time-heatmap")
        .debug_selector(|| "explore-time-heatmap".into())
        .flex()
        .flex_col()
        .gap(px(10.))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |shell, _: &MouseUpEvent, _, cx| shell.time_finish_drag(id, cx)),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(move |shell, _: &MouseUpEvent, _, cx| shell.time_finish_drag(id, cx)),
        )
        .children(rows.into_iter().enumerate().map(|(index, days)| {
            // A week spanning two rows has blanks in complementary positions.
            let start = index * per_row;
            let offset = starts[start];
            let column_count = days
                .last()
                .map_or(0, |day| usize::from(day.column - offset) + 1);
            let mut grid = vec![[None; 7]; column_count];
            for day in days {
                grid[usize::from(day.column - offset)][usize::from(day.row)] = Some(day);
            }
            let step = ((width - DAYS_WIDTH) / column_count.max(1) as f32)
                .floor()
                .clamp(9., CELL + GAP);
            let side = step - GAP;
            let width = column_count as f32 * step;

            let months =
                MONO.apply(div())
                    .relative()
                    .h(px(14.))
                    .ml(px(DAYS_WIDTH))
                    .w(px(width))
                    .text_color(theme.muted)
                    .text_size(px(10.))
                    .children(starts[start..start + per_row].iter().enumerate().map(
                        |(m, column)| {
                            div()
                                .absolute()
                                .left(px(f32::from(*column - offset) * step))
                                .child(month_name((start + m) as u8 + 1))
                        },
                    ));
            let weekdays = MONO
                .apply(div())
                .flex()
                .flex_col()
                .gap(px(GAP))
                .w(px(DAYS_WIDTH))
                .flex_none()
                .text_color(theme.muted)
                .text_size(px(9.))
                .children(order.iter().enumerate().map(|(row, day)| {
                    div()
                        .h(px(side))
                        .flex()
                        .items_center()
                        .child(if row % 2 == 0 { day.short() } else { "" })
                }));
            let weeks = div()
                .flex()
                .gap(px(GAP))
                .children(grid.into_iter().map(|column| {
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(GAP))
                        .children(column.into_iter().map(|cell| match cell {
                            Some(cell) => day_cell(
                                id,
                                cell,
                                side,
                                is_selected(cell.date, selected),
                                theme,
                                cx,
                            ),
                            None => div().size(px(side)).into_any_element(),
                        }))
                }));

            div()
                .flex()
                .flex_col()
                .child(months)
                .child(div().flex().child(weekdays).child(weeks))
        }));
    div()
        .debug_selector(|| "explore-time-year-view".into())
        .flex()
        .flex_col()
        .child(grid)
        .child(super::legend(
            theme,
            div()
                .debug_selector(|| "explore-time-busiest".into())
                .child(busiest_words(days)),
        ))
        .into_any_element()
}

/// One day's cell.
fn day_cell(
    id: DatabaseId,
    cell: HeatCell,
    side: f32,
    selected: bool,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let day = cell.date;
    let selector = cell_selector(day);
    let index = usize::from(cell.column) * 7 + usize::from(cell.row);
    div()
        .id(("time-cell", index))
        .debug_selector(move || selector.clone())
        .size(px(side))
        .rounded(px(2.))
        .bg(cell_colour(theme, cell.band))
        .when(selected, |this| {
            let marker = selected_selector(day);
            this.border_2()
                .border_color(theme.select)
                .shadow(selection_halo(theme))
                .child(div().size_full().debug_selector(move || marker))
        })
        .tooltip(Tooltip::text(cell_words(&cell), None))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |shell, _: &MouseDownEvent, _, cx| {
                shell.time_begin_drag(id, day, cx);
            }),
        )
        .on_mouse_move(cx.listener(move |shell, event: &MouseMoveEvent, _, cx| {
            if event.pressed_button == Some(MouseButton::Left) {
                shell.time_extend_drag(id, day, cx);
            }
        }))
        .into_any_element()
}
