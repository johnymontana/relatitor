//! The map's time brush (#415). The Time lens owns the month counts,
//! the frame owns the date path and selected range. Only the two months
//! under a drag live on the map.

use gpui::{
    AnyElement, Context, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, div,
    prelude::*, px,
};
use relatitor_core::explore::calendar::{chosen_of, range_words, span};
use relatitor_core::explore::filter::Filter;
use relatitor_core::explore::frame::ChipKind;
use relatitor_core::explore::lines::CandidatePath;
use relatitor_core::explore::map::{DatePath, date_paths};
use relatitor_core::explore::time::{MonthCount, all_months, count_words};
use relatitor_core::result::Date;
use relatitor_core::shell::DatabaseId;

use super::{MapPopover, profile};
use crate::icons::Icon;
use crate::shell::Shell;
use crate::theme::Theme;
use crate::typography::MONO;
use crate::ui::button::Button;
use crate::ui::list_row::ListRow;
use crate::ui::pill::Pill;
use crate::ui::popover::{Popover, popover_panel};
use crate::ui::section_caption::SectionCaption;
use crate::ui::tooltip::Tooltip;

pub(super) type Drag = (MonthCount, MonthCount);

fn bounds((a, b): Drag) -> (Date, Date) {
    (a.min(b).first_day(), a.max(b).last_day())
}

/// Follow a direct range already chosen in Time. A related date always
/// starts with an explicit choice, since several paths can lead to it.
pub(super) fn prepare(
    shell: &mut Shell,
    id: DatabaseId,
    filter: &Filter,
    point: &str,
    cx: &mut Context<Shell>,
) {
    if let Some(path) = &filter.date_path {
        if path.point_property != point {
            let mut next = path.clone();
            next.point_property = point.to_owned();
            pick(shell, id, next, cx);
        }
        super::super::time::ensure(shell, id, cx);
    } else if let Some(range) = &filter.dates
        && let Some(profile) = profile(shell, id)
        && let Some(path) = date_paths(&profile, &[], &filter.label, point)
            .into_iter()
            .find(|p| p.date.property == range.property)
    {
        pick(shell, id, path, cx);
    }
}

fn pick(shell: &mut Shell, id: DatabaseId, path: DatePath, cx: &mut Context<Shell>) {
    let Some(filter) = shell.explore_frame_mut(id).and_then(|f| f.filter.as_mut()) else {
        return;
    };
    let same = filter.date_path.as_ref().map_or(
        path.step.is_none()
            && filter
                .dates
                .as_ref()
                .is_some_and(|r| r.property == path.date.property),
        |old| old.step == path.step && old.date == path.date,
    );
    if !same {
        filter.dates = None;
    }
    filter.date_path = Some(path);
    shell.close_map_popover(id, cx);
}

pub(super) fn render(
    shell: &Shell,
    id: DatabaseId,
    filter: &Filter,
    point: &str,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let tab = shell.explore.get(id)?;
    let paths = date_paths(
        profile(shell, id)?.as_ref(),
        tab.map.lines.patterns()?,
        &filter.label,
        point,
    );
    if paths.is_empty() {
        return None;
    }
    let chosen = filter.date_path.as_ref();
    let trigger = chosen.map_or_else(|| "Choose a date path".to_owned(), |p| p.date.name());
    let rows = paths.into_iter().enumerate().map(|(at, path)| {
        let label = match &path.step {
            Some(step) => {
                let route = CandidatePath {
                    from: filter.label.clone(),
                    steps: vec![step.clone()],
                };
                format!("{}.{}", route.words(), path.date.property)
            }
            None => path.date.name(),
        };
        div()
            .debug_selector(move || format!("map-date-path-{at}"))
            .child(
                ListRow::new(("map-date-path", at), label)
                    .selected(chosen == Some(&path))
                    .on_click(
                        cx.listener(move |shell, _, _, cx| pick(shell, id, path.clone(), cx)),
                    ),
            )
    });
    let entity = cx.entity().downgrade();
    let picker = Popover::new("map-date-path", tab.map.popover == Some(MapPopover::Dates))
        .trigger(
            Pill::new("map-date-trigger", trigger)
                .icon(Icon::Calendar)
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.toggle_map_popover(id, MapPopover::Dates, cx);
                })),
        )
        .content(
            popover_panel(theme)
                .id("map-date-paths")
                .w(px(360.))
                .max_h(px(300.))
                .overflow_y_scroll()
                .child(SectionCaption::new("Date path"))
                .children(rows),
        )
        .on_dismiss(move |_, cx| {
            entity
                .update(cx, |shell, cx| shell.close_map_popover(id, cx))
                .ok();
        });

    let selected = tab
        .map
        .brush_drag
        .map(bounds)
        .map(|(a, b)| span(a, b))
        .or_else(|| chosen_of(filter.dates.as_ref()?, &chosen?.date.property));
    let state = &tab.time.state;
    let months = chosen
        .filter(|path| {
            state
                .basis()
                .is_some_and(|b| b.filter.date_path.as_ref() == Some(*path))
        })
        .and_then(|_| state.months());
    let caption = match (chosen, months) {
        (None, _) => "Filter the map by date".to_owned(),
        (_, None) => state.months_failure().unwrap_or("Counting…").to_owned(),
        (_, Some(data)) if data.is_empty() => "No dates for these places".to_owned(),
        (_, Some(data)) => selected.map_or_else(
            || {
                format!(
                    "{} – {} · Drag to select months",
                    data[0].words(),
                    data[data.len() - 1].words()
                )
            },
            range_words,
        ),
    };
    let clear = filter.dates.is_some().then(|| {
        div().debug_selector(|| "map-brush-clear".into()).child(
            Button::icon_only("map-brush-clear", Icon::Close, "Clear dates").on_click(cx.listener(
                move |shell, _, _, cx| {
                    shell.remove_explore_chip(id, ChipKind::Dates, cx);
                },
            )),
        )
    });
    Some(
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(5.))
            .px(px(16.))
            .py(px(8.))
            .border_t_1()
            .border_color(theme.line)
            .bg(theme.ground)
            .child(
                MONO.apply(div())
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_color(theme.muted)
                    .child(
                        div()
                            .debug_selector(|| "map-date-picker".into())
                            .child(picker),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(caption))
                    .children(clear),
            )
            .children(
                months
                    .filter(|m| !m.is_empty())
                    .map(|m| bars(id, m, selected, theme, cx)),
            )
            .into_any_element(),
    )
}

fn bars(
    id: DatabaseId,
    months: &[MonthCount],
    selected: Option<(Date, Date)>,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let max = months.iter().map(|m| m.count).max().unwrap_or(1).max(1);
    let bars = all_months(months)
        .into_iter()
        .enumerate()
        .map(|(at, month)| {
            let active = selected
                .is_some_and(|(from, to)| month.first_day() < to && month.last_day() >= from);
            let fill = if active { theme.accent } else { theme.raised_2 };
            let label = (at == 0 || month.month == 1).then(|| month.year.to_string());
            let height = (44. * month.count as f32 / max as f32).max(2.);
            div()
                .id(("map-brush-month", at))
                .debug_selector(move || format!("map-brush-{}-{:02}", month.year, month.month))
                .flex_1()
                .min_w(px(8.))
                .flex()
                .flex_col()
                .cursor_pointer()
                .tooltip(Tooltip::text(
                    format!("{} · {}", month.words(), count_words(month.count)),
                    None,
                ))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |shell, _: &MouseDownEvent, _, cx| {
                        if let Some(map) = shell.map_lens_mut(id) {
                            map.brush_drag = Some((month, month));
                            cx.notify();
                        }
                    }),
                )
                .on_mouse_move(cx.listener(move |shell, event: &MouseMoveEvent, _, cx| {
                    if event.pressed_button == Some(MouseButton::Left)
                        && let Some((_, end)) = shell
                            .map_lens_mut(id)
                            .and_then(|map| map.brush_drag.as_mut())
                        && *end != month
                    {
                        *end = month;
                        cx.notify();
                    }
                }))
                .child(
                    div()
                        .h(px(44.))
                        .flex()
                        .flex_col()
                        .justify_end()
                        .pr(px(2.))
                        .child(div().h(px(height)).rounded_t(px(1.)).bg(fill).when(
                            active,
                            |this| {
                                this.debug_selector(move || {
                                    format!("map-selected-{}-{:02}", month.year, month.month)
                                })
                            },
                        )),
                )
                .child(div().h(px(16.)).whitespace_nowrap().children(label))
        });
    let finish = move |shell: &mut Shell,
                       _: &MouseUpEvent,
                       _: &mut gpui::Window,
                       cx: &mut Context<Shell>| {
        if let Some((from, to)) = shell
            .map_lens_mut(id)
            .and_then(|map| map.brush_drag.take())
            .map(bounds)
            && let Err(why) = shell.time_select_days(id, from, to, cx)
        {
            log::warn!("explore: the months were not selected: {why}");
        }
    };
    MONO.apply(div())
        .id("map-brush")
        .debug_selector(|| "map-brush".into())
        .flex()
        .w_full()
        .overflow_x_scroll()
        .text_size(px(10.))
        .text_color(theme.muted)
        .on_mouse_up(MouseButton::Left, cx.listener(finish))
        .on_mouse_up_out(MouseButton::Left, cx.listener(finish))
        .children(bars)
        .into_any_element()
}
