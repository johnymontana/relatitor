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
use relatitor_core::explore::map::{DatePath, MAX_DATE_PATHS, date_paths};
use relatitor_core::explore::time::{MonthCount, all_months, count_words};
use relatitor_core::result::Date;
use relatitor_core::shell::DatabaseId;

use super::super::state::profile;
use super::{MapPopover, schema};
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

fn pick(shell: &mut Shell, id: DatabaseId, path: DatePath, cx: &mut Context<Shell>) {
    if let Some(frame) = shell.explore_frame_mut(id) {
        frame.set_date_path(path);
        shell.close_map_popover(id, cx);
    }
}

fn date_picker(
    shell: &Shell,
    id: DatabaseId,
    label: &str,
    chosen: Option<&DatePath>,
    open: bool,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let profile = profile(shell, id)?;
    let schema = schema::patterns(shell, id);
    // Direct dates come from the profile even before we know which
    // relationships exist, or if the schema could not be read.
    let patterns = schema.and_then(Result::ok).unwrap_or_default();
    let mut paths = date_paths(profile, patterns, label).peekable();
    if chosen.is_none() && !matches!(schema, Some(Err(_))) && paths.peek().is_none() {
        return None;
    }
    // The closed picker only needs to know whether any choice exists.
    let offered: Vec<_> = paths
        .by_ref()
        .take(if open { MAX_DATE_PATHS } else { 0 })
        .collect();
    let truncated = open && paths.next().is_some();
    let schema_status = match schema {
        Some(Ok(_)) => None,
        Some(Err(why)) => Some(schema::failure(why, theme)),
        None => Some(
            ListRow::new("map-date-reading", "Reading related dates…")
                .disabled(true)
                .into_any_element(),
        ),
    };
    let trigger = chosen.map_or_else(|| "Choose a date path".to_owned(), |p| p.date.name());
    let rows = offered.into_iter().enumerate().map(|(at, path)| {
        let label = match &path.step {
            Some(step) => {
                let route = CandidatePath {
                    from: label.to_owned(),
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
    let picker = Popover::new("map-date-path", open)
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
                .children(schema_status)
                .when(truncated, |this| {
                    this.child(
                        div().debug_selector(|| "map-date-limit".into()).child(
                            ListRow::new(
                                "map-date-limit",
                                format!("Showing the first {MAX_DATE_PATHS} date paths"),
                            )
                            .disabled(true),
                        ),
                    )
                })
                .children(rows),
        )
        .on_dismiss(move |_, cx| {
            entity
                .update(cx, |shell, cx| shell.close_map_popover(id, cx))
                .ok();
        });
    Some(picker.into_any_element())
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
    let frame = shell.explore_frame(id)?;
    let chosen = frame.date_path();
    let picker = date_picker(
        shell,
        id,
        &filter.label,
        chosen.as_ref(),
        tab.map.popover == Some(MapPopover::Dates),
        theme,
        cx,
    )?;
    let selected = tab
        .map
        .brush_drag
        .map(bounds)
        .map(|(a, b)| span(a, b))
        .or_else(|| chosen_of(filter.dates.as_ref()?, &chosen.as_ref()?.date.property));
    let months = chosen.as_ref().and_then(|path| {
        let snapshot = shell.route.workspace().get(id)?.session()?.snapshot_time();
        let basis = frame.time_basis(snapshot, &path.date, Some(point));
        tab.time.state.months_for(&basis)
    });
    let caption = match (&chosen, months) {
        (None, _) => "Filter the map by date".to_owned(),
        (_, None) => "Counting…".to_owned(),
        (_, Some(Err(why))) => why.to_owned(),
        (_, Some(Ok([]))) => "No dates for these places".to_owned(),
        (_, Some(Ok(data))) => selected.map_or_else(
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
                    .and_then(Result::ok)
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
