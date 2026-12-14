//! Selected range, counts and grouping options shared by both date pickers.

use gpui::{AnyElement, Context, div, prelude::*, px};
use relatitor_core::catalog::CatalogState;
use relatitor_core::explore::calendar::{
    SUMMARY_TOP, range_count, range_words, summary_properties,
};
use relatitor_core::explore::time::{TimeProperty, count_words};
use relatitor_core::query::param_row;
use relatitor_core::result::{Date, Value};
use relatitor_core::session::RunOptions;
use relatitor_core::shell::DatabaseId;

use super::super::value_counts::{Request, ValueCounts};
use super::{Surface, chosen_on, profile_of, surface_days, surface_property};
use crate::icons::{Icon, icon};
use crate::shell::Shell;
use crate::theme::Theme;
use crate::typography::{BODY, MONO, SMALL};
use crate::ui::list_row::ListRow;
use crate::ui::pill::Pill;
use crate::ui::progress::InlineProgress;
use crate::ui::section_caption::SectionCaption;

const CHOOSE_DAYS: &str = "Choose a day, a week, a month or a range to see what it holds.";

pub(super) struct Summary {
    values: ValueCounts,
    by: Option<String>,
    by_open: bool,
}

impl Summary {
    pub(super) fn new(id: DatabaseId, cx: &mut Context<Shell>) -> Self {
        Self {
            values: ValueCounts::new(id, |tab| &mut tab.dates.summary.values, "summary", cx),
            by: None,
            by_open: false,
        }
    }

    pub(super) fn close_menu(&mut self) {
        self.by_open = false;
    }

    pub(super) fn is_busy(&self, cx: &gpui::App) -> bool {
        self.values.is_busy(cx)
    }
}

pub(super) fn ensure(shell: &mut Shell, id: DatabaseId, surface: Surface, cx: &mut Context<Shell>) {
    let wanted = summary_wanted(shell, id, surface);
    let options = RunOptions::for_profile(&shell.default_guardrails());
    let Some(tab) = shell.explore.get_mut(id) else {
        return;
    };
    let values = &mut tab.dates.summary.values;
    let session = shell.route.workspace().get(id).and_then(|db| db.session());
    values.ensure(wanted, session, options, cx);
}

/// What the chosen days hold: the range in words, the count from the day
/// counts, and the top values of the property picked.
pub(super) fn render(
    shell: &Shell,
    id: DatabaseId,
    surface: Surface,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let prefix = surface.prefix();
    let Some(property) = surface_property(shell, id, surface) else {
        return div().into_any_element();
    };
    let Some(chosen) = chosen_on(shell, id, &property) else {
        return SMALL
            .apply(div())
            .debug_selector(move || format!("{prefix}-summary-empty"))
            .text_color(theme.muted)
            .child(CHOOSE_DAYS)
            .into_any_element();
    };
    let days = surface_days(shell, id, surface);
    let count = match &days {
        Some(days) => {
            let n = count_words(range_count(days, chosen));
            let year = i64::from(days.year);
            if chosen.0.year == year && calendar_last(chosen).year == year {
                n
            } else {
                format!("{n} in {}", days.year)
            }
        }
        None => "Counting…".to_owned(),
    };
    let Some(tab) = shell.explore.get(id) else {
        return div().into_any_element();
    };
    let summary = &tab.dates.summary;
    let choices = by_choices(shell, id, &property);
    let by = chosen_by(summary.by.as_deref(), &choices);
    let wanted = summary_wanted(shell, id, surface);
    let result = wanted
        .as_ref()
        .and_then(|key| summary.values.result_for(key));
    let top: AnyElement = match (wanted, result) {
        (_, Some(result)) => match result {
            Ok(rows) if rows.is_empty() => SMALL
                .apply(div())
                .text_color(theme.muted)
                .child("No node in these days.")
                .into_any_element(),
            Ok(rows) => div()
                .debug_selector(move || format!("{prefix}-summary-top"))
                .flex()
                .flex_col()
                .gap(px(2.))
                .children(rows.iter().map(|(value, count)| {
                    let text = match value {
                        Value::Null => "(no value)".to_owned(),
                        other => param_row("", other).text,
                    };
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(
                            SMALL
                                .apply(div())
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .text_color(theme.text)
                                .child(text),
                        )
                        .child(
                            MONO.apply(div())
                                .flex_none()
                                .text_color(theme.muted)
                                .child(count_words(*count)),
                        )
                }))
                .into_any_element(),
            Err(why) => SMALL
                .apply(div())
                .flex()
                .gap(px(6.))
                .child(
                    div()
                        .text_color(theme.warn)
                        .child(icon(Icon::Warning).size(px(14.))),
                )
                .child(why.clone())
                .into_any_element(),
        },
        (None, _) => SMALL
            .apply(div())
            .text_color(theme.muted)
            .child("No property to group by.")
            .into_any_element(),
        _ => InlineProgress::new(format!("{prefix}-summary-progress"), "Counting…")
            .into_any_element(),
    };
    let by_open = summary.by_open;
    let rows: Vec<AnyElement> = if by_open {
        choices
            .iter()
            .enumerate()
            .map(|(at, name)| {
                let pick = name.clone();
                ListRow::new((prefix, at), name.clone())
                    .selected(by.as_deref() == Some(name.as_str()))
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        shell.set_dates_summary_by(id, &pick, cx);
                    }))
                    .into_any_element()
            })
            .collect()
    } else {
        Vec::new()
    };
    div()
        .debug_selector(move || format!("{prefix}-summary"))
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            BODY.apply(div())
                .debug_selector(move || format!("{prefix}-summary-range"))
                .text_color(theme.text)
                .child(range_words(chosen)),
        )
        .child(
            MONO.apply(div())
                .debug_selector(move || format!("{prefix}-summary-count"))
                .text_color(theme.muted)
                .child(count),
        )
        .when_some(by, |this, by| {
            this.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(SectionCaption::new("Top by"))
                    .child(
                        div()
                            .debug_selector(move || format!("{prefix}-summary-by"))
                            .child(
                                Pill::new(format!("{prefix}-summary-by"), by)
                                    .icon(Icon::ChevronDown)
                                    .on_click(cx.listener(move |shell, _, _, cx| {
                                        shell.toggle_dates_summary_by(id, cx);
                                    })),
                            ),
                    ),
            )
        })
        .children(rows)
        .child(top)
        .into_any_element()
}

/// The last day of `chosen`, a half-open range.
fn calendar_last(chosen: (Date, Date)) -> Date {
    relatitor_core::explore::time::add_days(chosen.1, -1).max(chosen.0)
}

/// The properties the summary can group by.
fn by_choices(shell: &Shell, id: DatabaseId, property: &TimeProperty) -> Vec<String> {
    let names: Vec<String> = match shell.route().workspace().get(id).map(|db| db.catalog()) {
        Some(CatalogState::Loaded(catalog)) => catalog
            .label(&property.label)
            .map(|l| l.properties.iter().map(|p| p.name.clone()).collect())
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    let profile = profile_of(shell, id);
    summary_properties(
        &names,
        profile.as_deref(),
        &property.label,
        &property.property,
    )
}

/// The property picked, while it can be grouped by, else the first.
fn chosen_by(picked: Option<&str>, choices: &[String]) -> Option<String> {
    picked
        .and_then(|p| choices.iter().find(|c| c.as_str() == p))
        .or(choices.first())
        .cloned()
}

/// The summary statement a surface needs now, and the snapshot it is for.
fn summary_wanted(shell: &Shell, id: DatabaseId, surface: Surface) -> Option<Request> {
    let property = surface_property(shell, id, surface)?;
    let frame = shell
        .explore_frame(id)
        .filter(|frame| frame.uses_date(&property))?;
    let range = frame.filter()?.dates.as_ref()?;
    let choices = by_choices(shell, id, &property);
    let by = chosen_by(shell.explore.get(id)?.dates.summary.by.as_deref(), &choices)?;
    let snapshot = shell
        .route()
        .workspace()
        .get(id)?
        .session()?
        .snapshot_time();
    let point = super::super::state::date_point(shell, id);
    let basis = frame.time_basis(snapshot, &property, point.as_deref());
    let compiled = basis.summary_statement(range, &by, SUMMARY_TOP).ok()?;
    Some((compiled, snapshot))
}

impl Shell {
    fn toggle_dates_summary_by(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        if let Some(tab) = self.explore.get_mut(id) {
            tab.dates.summary.by_open = !tab.dates.summary.by_open;
        }
        cx.notify();
    }

    fn set_dates_summary_by(&mut self, id: DatabaseId, by: &str, cx: &mut Context<Self>) {
        if let Some(tab) = self.explore.get_mut(id) {
            tab.dates.summary.by = Some(by.to_owned());
            tab.dates.summary.by_open = false;
        }
        cx.notify();
    }
}
