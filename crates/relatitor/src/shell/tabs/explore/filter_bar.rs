//! The shared filter bar: the label pill with its list of labels, the date
//! control with its picker (issue #44, [`super::dates`]), the Add control
//! that adds a text, an equals, a date or an area condition (issue #396,
//! [`super::conditions`]), a chip for each condition with an × to remove
//! it, Clear, and on the right Show Cypher,
//! which opens the statement the filter compiler made for the lens showing,
//! its parameters, Copy and Open in Query.
//!
//! The statement and its parameters come from the core
//! ([`relatitor_core::explore::frame::show_cypher_for`]).

use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, HighlightStyle, ScrollHandle, SharedString,
    StyledText, Window, canvas, div, fill, point, prelude::*, px, size,
};
use relatitor_core::catalog::Catalog;
use relatitor_core::cypher::{TokenKind, tokenize};
use relatitor_core::explore::filter::{CompiledFilter, FilterError};
use relatitor_core::explore::frame::{ChipKind, ExploreFrame, chips, filter_error_words};
use relatitor_core::graph::style::label_slot;
use relatitor_core::query::param_row;
use relatitor_core::settings::LabelColours;
use relatitor_core::shell::DatabaseId;

use super::ShownQuery;
use super::dates::DateControl;
use super::state::ExplorePopover;
use crate::icons::{Icon, icon};
use crate::shell::Shell;
use crate::theme::{ActiveTheme, Theme};
use crate::typography::{MONO, SMALL};
use crate::ui::button::Button;
use crate::ui::code_editor::token_colour;
use crate::ui::list_row::ListRow;
use crate::ui::pill::Pill;
use crate::ui::popover::{Popover, popover_panel};
use crate::ui::section_caption::SectionCaption;
use crate::ui::tooltip::Tooltip;

/// What the label pill says before a label is chosen.
pub const CHOOSE_LABEL: &str = "Choose a label";

/// Why Show Cypher has nothing to show.
pub const NO_LABEL_YET: &str = "Choose a label to see the statement.";

/// The filter bar of database `id`.
#[allow(clippy::too_many_arguments)]
pub fn filter_bar(
    id: DatabaseId,
    frame: &ExploreFrame,
    catalog: Option<&Catalog>,
    colours: Option<&LabelColours>,
    popover: Option<ExplorePopover>,
    shown: Option<Result<ShownQuery, FilterError>>,
    dates: DateControl,
    add: AnyElement,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let dates = date_picker_control(id, dates, &theme, cx);
    let chips = frame.filter().map(chips).unwrap_or_default();
    let label = chips.first().map(|chip| chip.text.clone());

    let label_pill = label_picker(id, label.as_deref(), catalog, colours, popover, &theme, cx);
    let condition_chips = chips
        .iter()
        .filter(|chip| chip.kind.removable())
        .map(|chip| condition_chip(id, chip.kind, chip.text.clone(), &theme, cx))
        .collect::<Vec<_>>();
    let clear = frame.has_conditions().then(|| {
        div().debug_selector(|| "explore-clear".into()).child(
            Button::new("explore-clear", "Clear")
                .on_click(cx.listener(move |shell, _, _, cx| shell.clear_explore_filter(id, cx))),
        )
    });
    let cypher = show_cypher(
        id,
        popover == Some(ExplorePopover::Cypher),
        shown,
        &theme,
        cx,
    );

    div()
        .debug_selector(|| "explore-filter-bar".into())
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .px(px(12.))
        .py(px(8.))
        .border_b_1()
        .border_color(theme.line)
        .child(
            div()
                .text_color(theme.muted)
                .child(icon(Icon::Filter).size(px(14.))),
        )
        .child(label_pill)
        .child(dates)
        .child(add)
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .children(condition_chips)
                .children(clear),
        )
        .child(cypher)
        .into_any_element()
}

/// The label pill and, while open, the list of the catalog's labels, each
/// with its colour dot.
fn label_picker(
    id: DatabaseId,
    label: Option<&str>,
    catalog: Option<&Catalog>,
    colours: Option<&LabelColours>,
    popover: Option<ExplorePopover>,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let open = popover == Some(ExplorePopover::Label);
    let text = label.unwrap_or(CHOOSE_LABEL).to_owned();
    let labels: Vec<String> = catalog
        .map(|c| c.labels.iter().map(|l| l.name.clone()).collect())
        .unwrap_or_default();
    let rows: Vec<AnyElement> = labels
        .iter()
        .enumerate()
        .map(|(at, name)| {
            let slot = label_slot(colours, std::slice::from_ref(name));
            let chosen = name.clone();
            ListRow::new(("explore-label", at), name.clone())
                .dot(theme.label(slot as usize).fill)
                .selected(label == Some(name.as_str()))
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.set_explore_label(id, &chosen, cx);
                }))
                .into_any_element()
        })
        .collect();
    let empty = labels.is_empty().then(|| {
        SMALL
            .apply(div())
            .text_color(theme.muted)
            .child(if catalog.is_some() {
                "This database has no labels."
            } else {
                "Counting…"
            })
    });
    let entity = cx.entity().downgrade();
    div()
        .debug_selector(|| "explore-label-pill".into())
        .child(
            Popover::new("explore-label", open)
                .trigger(
                    Pill::new("explore-label-pill", text)
                        .icon(Icon::Tag)
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            shell.toggle_explore_popover(id, ExplorePopover::Label, cx)
                        })),
                )
                .content(
                    popover_panel(theme)
                        .id("explore-label-list")
                        .debug_selector(|| "explore-label-list".into())
                        .w(px(240.))
                        .max_h(px(360.))
                        .overflow_y_scroll()
                        .gap(px(4.))
                        .child(SectionCaption::new("Label"))
                        .children(rows)
                        .children(empty),
                )
                .on_dismiss(move |_, cx| {
                    entity
                        .update(cx, |shell, cx| shell.close_explore_popover(id, cx))
                        .ok();
                }),
        )
        .into_any_element()
}

/// The date control: a pill with the range in words, or "Any date", and
/// while open its popover with the picker and the summary. Disabled, with
/// the reason on hover, when the filter's label has no date property.
fn date_picker_control(
    id: DatabaseId,
    dates: DateControl,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let DateControl {
        words,
        disabled,
        open,
        body,
    } = dates;
    let pill = Pill::new("explore-dates", words)
        .icon(Icon::Calendar)
        .disabled(disabled.is_some())
        .on_click(cx.listener(move |shell, _, _, cx| {
            shell.toggle_explore_popover(id, ExplorePopover::Dates, cx)
        }));
    let trigger = div()
        .id("explore-dates-trigger")
        .debug_selector(|| "explore-dates".into())
        .child(pill)
        .when_some(disabled, |this, why| {
            this.relative()
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .debug_selector(|| "explore-dates-disabled".into()),
                )
                .tooltip(Tooltip::text(why, None))
        });
    let entity = cx.entity().downgrade();
    div()
        .flex_none()
        .child(
            Popover::new("explore-dates-popover", open)
                .trigger(trigger)
                .content(
                    popover_panel(theme)
                        .id("explore-dates-popover")
                        .debug_selector(|| "explore-dates-popover".into())
                        .w(px(296.))
                        .max_h(px(620.))
                        .overflow_y_scroll()
                        .gap(px(8.))
                        .children(body),
                )
                .on_dismiss(move |_, cx| {
                    entity
                        .update(cx, |shell, cx| shell.close_explore_popover(id, cx))
                        .ok();
                }),
        )
        .into_any_element()
}

/// The selector of a condition chip, and of its ×.
pub fn chip_selector(kind: ChipKind) -> (&'static str, &'static str) {
    match kind {
        ChipKind::Label => ("explore-chip-label", "explore-chip-label-remove"),
        ChipKind::Area => ("explore-chip-area", "explore-chip-area-remove"),
        ChipKind::Dates => ("explore-chip-dates", "explore-chip-dates-remove"),
        ChipKind::Text => ("explore-chip-text", "explore-chip-text-remove"),
        ChipKind::Equals => ("explore-chip-equals", "explore-chip-equals-remove"),
    }
}

/// One condition's chip, with an × that removes it.
fn condition_chip(
    id: DatabaseId,
    kind: ChipKind,
    text: String,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let (chip, remove) = chip_selector(kind);
    SMALL
        .apply(div())
        .debug_selector(move || chip.into())
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .h(px(22.))
        .pl(px(8.))
        .pr(px(2.))
        .rounded(px(11.))
        .border_1()
        .border_color(theme.line_strong)
        .bg(theme.raised)
        .text_color(theme.text)
        .child(text)
        .child(div().debug_selector(move || remove.into()).child(
            Button::icon_only(remove, Icon::Close, "Remove").on_click(
                cx.listener(move |shell, _, _, cx| shell.remove_explore_chip(id, kind, cx)),
            ),
        ))
        .into_any_element()
}

/// The Show Cypher button and, while open, its popover.
fn show_cypher(
    id: DatabaseId,
    open: bool,
    shown: Option<Result<ShownQuery, FilterError>>,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let content = match shown {
        None => SMALL
            .apply(div())
            .text_color(theme.muted)
            .child(NO_LABEL_YET)
            .into_any_element(),
        Some(Err(err)) => SMALL
            .apply(div())
            .debug_selector(|| "explore-cypher-error".into())
            .flex()
            .items_center()
            .gap(px(8.))
            // A warning carries its icon and its words, not colour alone.
            .child(
                div()
                    .text_color(theme.warn)
                    .child(icon(Icon::Warning).size(px(14.))),
            )
            .child(filter_error_words(&err))
            .into_any_element(),
        Some(Ok(query)) => compiled_view(id, query, theme, cx),
    };
    let entity = cx.entity().downgrade();
    div()
        .debug_selector(|| "explore-show-cypher".into())
        .flex_none()
        .child(
            Popover::new("explore-cypher", open)
                .trigger(
                    Button::new("explore-show-cypher", "Show Cypher")
                        .icon(Icon::Code)
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            shell.toggle_explore_popover(id, ExplorePopover::Cypher, cx)
                        })),
                )
                .content(
                    popover_panel(theme)
                        .id("explore-cypher-popover")
                        .debug_selector(|| "explore-cypher-popover".into())
                        .w(px(460.))
                        .max_h(px(480.))
                        .overflow_y_scroll()
                        .gap(px(8.))
                        .child(content),
                )
                .on_dismiss(move |_, cx| {
                    entity
                        .update(cx, |shell, cx| shell.close_explore_popover(id, cx))
                        .ok();
                }),
        )
        .into_any_element()
}

/// The statement, highlighted as the Query editor highlights it, then the
/// parameters as name, kind and value, then Copy and Open in Query.
fn compiled_view(
    id: DatabaseId,
    query: ShownQuery,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let copy_text = query.compiled.statement.clone();
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(compiled_details(&query.compiled, theme))
        .child(
            div()
                .flex_none()
                .border_t_1()
                .border_color(theme.line)
                .pt(px(8.))
                .flex()
                .gap(px(8.))
                .justify_end()
                .child(
                    div().debug_selector(|| "explore-cypher-copy".into()).child(
                        Button::new("explore-cypher-copy", "Copy")
                            .icon(Icon::Copy)
                            .on_click(cx.listener(move |shell, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                                shell.close_explore_popover(id, cx);
                            })),
                    ),
                )
                .child(
                    div()
                        .debug_selector(|| "explore-cypher-open-in-query".into())
                        .child(
                            Button::new("explore-cypher-open-in-query", "Open in Query")
                                .icon(Icon::Code)
                                .on_click(cx.listener(move |shell, _, _, cx| {
                                    query.open(shell, id, cx);
                                })),
                        ),
                ),
        )
        .into_any_element()
}

fn compiled_details(compiled: &CompiledFilter, theme: &Theme) -> QueryDetails {
    let lines = highlighted_lines(&compiled.statement, theme);
    let rows = compiled.params.iter().map(|(name, value)| {
        let row = param_row(name, value);
        div()
            .flex()
            .items_baseline()
            .gap(px(8.))
            .child(
                MONO.apply(div())
                    .w(px(130.))
                    .flex_none()
                    .overflow_hidden()
                    .text_color(theme.note)
                    .child(format!("${name}")),
            )
            .child(
                SMALL
                    .apply(div())
                    .w(px(64.))
                    .flex_none()
                    .text_color(theme.muted)
                    .child(row.kind.title()),
            )
            .child(
                MONO.apply(div())
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_color(theme.text)
                    .child(row.text),
            )
    });
    let details = div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(SectionCaption::new("Statement"))
        .when_some(compiled.exclusive_date_end.as_ref(), |this, to| {
            this.child(super::dates::exclusive_end(to, theme))
        })
        .when(compiled.second_step.is_some(),|d|d.child(SMALL.apply(div()).text_color(theme.muted)
            .child("This query returns one page of candidates. Explore checks the outline in the app before paging, ranking or counting.")))
        .child(
            MONO.apply(div())
                .debug_selector(|| "explore-cypher-statement".into())
                .flex()
                .flex_col()
                .p(px(8.))
                .rounded(px(5.))
                .bg(theme.deep)
                .border_1()
                .border_color(theme.line)
                .children(lines),
        )
        .child(SectionCaption::new("Parameters").count(compiled.params.len() as u64))
        .child(
            div()
                .debug_selector(|| "explore-cypher-params".into())
                .flex()
                .flex_col()
                .gap(px(2.))
                .children(rows),
        );
    QueryDetails(details.into_any_element())
}

/// Only the statement and parameter list scroll. The marker follows the
/// actual overflow, including wrapped lines, and disappears for short reads.
#[derive(IntoElement)]
struct QueryDetails(AnyElement);

impl RenderOnce for QueryDetails {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let scroll = window
            .use_state(cx, |_, _| ScrollHandle::new())
            .read(cx)
            .clone();
        let colour = cx.theme().muted;
        div()
            .relative()
            .child(
                div()
                    .id("explore-cypher-details")
                    .debug_selector(|| "explore-cypher-details".into())
                    .track_scroll(&scroll)
                    .overflow_y_scroll()
                    .max_h(px(390.))
                    .pr(px(8.))
                    .child(self.0),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        let overflow = f32::from(scroll.max_offset().y);
                        if overflow > 0. {
                            let height = f32::from(bounds.size.height);
                            let thumb = (height * height / (height + overflow)).max(16.);
                            let top = (height - thumb) * -f32::from(scroll.offset().y) / overflow;
                            window.paint_quad(
                                fill(
                                    Bounds::new(
                                        bounds.origin + point(px(0.), px(top)),
                                        size(bounds.size.width, px(thumb)),
                                    ),
                                    colour,
                                )
                                .corner_radii(px(2.)),
                            );
                        }
                    },
                )
                .absolute()
                .right_0()
                .top_0()
                .h_full()
                .w(px(4.)),
            )
    }
}

/// Each line of `statement`, coloured by token as the Query editor colours it.
pub(super) fn highlighted_lines(statement: &str, theme: &Theme) -> Vec<AnyElement> {
    let tokens = tokenize(statement);
    let mut lines = Vec::new();
    let mut start = 0;
    for line in statement.split('\n') {
        let end = start + line.len();
        let highlights: Vec<_> = tokens
            .iter()
            .filter(|t| t.kind != TokenKind::Whitespace)
            .filter(|t| t.range.start < end && t.range.end > start)
            .map(|t| {
                let range = t.range.start.max(start) - start..t.range.end.min(end) - start;
                let style = HighlightStyle {
                    color: Some(token_colour(t.kind, theme).into()),
                    ..HighlightStyle::default()
                };
                (range, style)
            })
            .collect();
        let text = SharedString::from(line.to_owned());
        lines.push(
            div()
                .min_h(px(18.))
                .child(StyledText::new(text).with_highlights(highlights))
                .into_any_element(),
        );
        start = end + 1;
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Render, TestAppContext};
    use relatitor_core::result::Value;
    use relatitor_core::settings::ThemeChoice;

    #[gpui::test]
    fn show_cypher_ordinary_to_parameter_has_no_date_annotation(cx: &mut TestAppContext) {
        struct Details(CompiledFilter);
        impl Render for Details {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                compiled_details(&self.0, cx.theme())
            }
        }

        for theme in [ThemeChoice::Light, ThemeChoice::Dark] {
            let mut app = cx.new_app();
            app.update(|cx| crate::theme::init_for_tests(theme, cx));
            let (_, window) = app.add_window_view(|_, _| {
                Details(CompiledFilter {
                    statement: "RETURN $to".into(),
                    params: [("to".into(), Value::Integer(123))].into(),
                    exclusive_date_end: None,
                    second_step: None,
                })
            });
            window.run_until_parked();
            assert!(window.debug_bounds("explore-cypher-params").is_some());
            assert!(window.debug_bounds("Exclusive end ($to) · 123").is_none());
        }
    }
}
