//! The date picker in the Explore tab (issue #44, ADR-0026): the filter
//! bar's date control and its popover, and the Time lens's right panel. Both
//! are the one [`DatePicker`] component, shaded by the Time lens's day
//! counts, and both set the shared date filter, so the same chip shows on
//! every lens.
//!
//! - The filter bar's control is a pill after the label pill: the range
//!   chosen in words, or "Any date". It works on the shared range's property
//!   when that is a date property of the filter's label, else on the label's
//!   first date property; with none it is disabled and says why.
//! - Its popover reads the day counts of the year it shows with the Time
//!   lens's own statements and cache ([`TimeLensState`] and
//!   [`Ask`](relatitor_core::explore::time::Ask)), on its own runner, with
//!   the session's safe mode and the default timeout (ADR-0048). Stepping
//!   into another year reads that year.
//! - In the Time lens the panel uses the lens's property and the counts of
//!   the year the lens shows; stepping the panel into another year steps the
//!   lens (provisional: the picker follows the lens's year).
//! - Choosing days sets `frame.filter.dates` to the half-open range
//!   ([`calendar::date_range`]).
//! - Under the grid, the summary: the range in words, how many nodes it
//!   holds (the sum of the day counts, so it matches the shading), and the
//!   top values of a property the person picks, counted by one bounded
//!   statement ([`calendar::summary_statement`]).

use std::sync::Arc;
use std::time::SystemTime;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, Focusable, Subscription, Window, div, prelude::*,
    px,
};
use relatitor_core::catalog::CatalogState;
use relatitor_core::explore::calendar::{
    self, SUMMARY_TOP, chosen_of, range_count, range_words, summary_properties, summary_rows,
    summary_statement,
};
use relatitor_core::explore::filter::{CompiledFilter, Filter};
use relatitor_core::explore::frame::{CHECKING, filter_error_words};
use relatitor_core::explore::time::{
    Ask, Basis, DayCounts, TimeLensState, TimeProperty, count_words, lens_filter, time_properties,
};
use relatitor_core::explore::{ProfileState, TypeProfile};
use relatitor_core::query::param_row;
use relatitor_core::result::{Date, ResultSet, Value};
use relatitor_core::settings::Lens;
use relatitor_core::shell::{DatabaseId, OpenState};

use super::state::{ExplorePopover, profile_run_options};
use crate::icons::{Icon, icon};
use crate::query_runner::{QueryRunner, RunEvent, RunState, run_statement};
use crate::shell::Shell;
use crate::theme::{ActiveTheme, Theme};
use crate::typography::{BODY, MONO, SMALL};
use crate::ui::date_picker::{DatePicker, DatePickerEvent};
use crate::ui::list_row::ListRow;
use crate::ui::pill::Pill;
use crate::ui::progress::InlineProgress;
use crate::ui::section_caption::SectionCaption;

/// What the date control says when no range is set.
pub const ANY_DATE: &str = "Any date";
/// Why the date control is disabled before a label is chosen.
pub const NO_LABEL: &str = "Choose a label to filter by date.";
/// What the summary says before days are chosen.
pub const CHOOSE_DAYS: &str = "Choose a day, a week, a month or a range to see what it holds.";

/// The name, and the prefix of every selector, of the filter bar's picker.
pub const POPOVER_PICKER: &str = "explore-dates-picker";
/// The name, and the prefix of every selector, of the Time lens's picker.
pub const PANEL_PICKER: &str = "explore-time-picker";

/// Where a picker is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Surface {
    /// The filter bar's popover.
    Popover,
    /// The Time lens's right panel.
    Panel,
}

impl Surface {
    fn prefix(self) -> &'static str {
        match self {
            Self::Popover => POPOVER_PICKER,
            Self::Panel => PANEL_PICKER,
        }
    }
}

/// The summary's result: the values and their counts, or why they failed.
type Summary = Result<Vec<(Value, u64)>, String>;

/// The date pickers of one database's Explore tab and what they read.
pub struct DatesPopover {
    /// The filter bar's picker.
    pub(crate) picker: Entity<DatePicker>,
    /// The Time lens's picker.
    pub(crate) panel: Entity<DatePicker>,
    /// The popover's day counts: the Time lens's state, reused to read and
    /// cache a year's counts.
    counts: TimeLensState,
    runner: Entity<QueryRunner<ResultSet>>,
    running: Option<(Ask, CompiledFilter, Basis)>,
    summary_runner: Entity<QueryRunner<ResultSet>>,
    /// The summary statement running, and the snapshot it runs on.
    summary_running: Option<(CompiledFilter, SystemTime)>,
    /// The last summary read: its statement, snapshot and result.
    summary: Option<(CompiledFilter, SystemTime, Summary)>,
    /// The property the summary groups by, once picked.
    by: Option<String>,
    by_open: bool,
    /// The popover's picker has been put on the range or the data since it
    /// opened.
    placed: bool,
    /// The lens year the panel was last put on.
    panel_year: Option<i32>,
    _subscriptions: Vec<Subscription>,
}

impl DatesPopover {
    pub(super) fn new(id: DatabaseId, cx: &mut Context<Shell>) -> Self {
        let today = calendar::today();
        let first = super::time::system_first_weekday();
        let picker = cx.new(|cx| DatePicker::new(POPOVER_PICKER, today, first, cx));
        let panel = cx.new(|cx| DatePicker::new(PANEL_PICKER, today, first, cx));
        let runner = cx.new(|_| QueryRunner::<ResultSet>::new());
        let summary_runner = cx.new(|_| QueryRunner::<ResultSet>::new());
        let subscriptions = vec![
            cx.subscribe(&picker, move |shell, _, event: &DatePickerEvent, cx| {
                picker_event(shell, id, Surface::Popover, *event, cx);
            }),
            cx.subscribe(&panel, move |shell, _, event: &DatePickerEvent, cx| {
                picker_event(shell, id, Surface::Panel, *event, cx);
            }),
            cx.observe(&runner, |_, _, cx| cx.notify()),
            cx.subscribe(&runner, move |shell, _, event: &RunEvent, cx| {
                if *event == RunEvent::Done {
                    count_done(shell, id, cx);
                }
            }),
            cx.observe(&summary_runner, |_, _, cx| cx.notify()),
            cx.subscribe(&summary_runner, move |shell, _, event: &RunEvent, cx| {
                if *event == RunEvent::Done {
                    summary_done(shell, id, cx);
                }
            }),
        ];
        Self {
            picker,
            panel,
            counts: TimeLensState::new(),
            runner,
            running: None,
            summary_runner,
            summary_running: None,
            summary: None,
            by: None,
            by_open: false,
            placed: false,
            panel_year: None,
            _subscriptions: subscriptions,
        }
    }

    /// The popover's day counts.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn counts(&self) -> &TimeLensState {
        &self.counts
    }

    /// Whether a count or the summary is being read.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn is_busy(&self, cx: &gpui::App) -> bool {
        self.runner.read(cx).is_busy() || self.summary_runner.read(cx).is_busy()
    }
}

/// What the filter bar draws for the date control.
pub struct DateControl {
    /// The range in words, or [`ANY_DATE`].
    pub words: String,
    /// Why the control is disabled.
    pub disabled: Option<String>,
    /// Whether the popover is open.
    pub open: bool,
    /// The popover's body, while it is open.
    pub body: Option<AnyElement>,
}

fn profile_of(shell: &Shell, id: DatabaseId) -> Option<Arc<TypeProfile>> {
    match shell.route().workspace().get(id)?.explore().profile_state() {
        ProfileState::Loaded(_, profile) => Some(profile.clone()),
        _ => None,
    }
}

fn frame_filter(shell: &Shell, id: DatabaseId) -> Option<&Filter> {
    shell.explore_frame(id)?.filter.as_ref()
}

/// The brush's property when a path is selected, otherwise the range's
/// property on the filter label or that label's first real date.
pub(crate) fn control_property(shell: &Shell, id: DatabaseId) -> Result<TimeProperty, String> {
    let filter = frame_filter(shell, id).ok_or_else(|| NO_LABEL.to_owned())?;
    let profile = profile_of(shell, id).ok_or_else(|| CHECKING.to_owned())?;
    if let Some(path) = &filter.date_path {
        return Ok(path.date.clone());
    }
    let own: Vec<TimeProperty> = time_properties(&profile, Some(&filter.label))
        .into_iter()
        .filter(|p| p.label == filter.label)
        .collect();
    let shared = filter
        .dates
        .as_ref()
        .and_then(|range| own.iter().find(|p| p.property == range.property));
    shared
        .or(own.first())
        .cloned()
        .ok_or_else(|| format!("No date property on {}", filter.label))
}

/// The property a surface works on: the control's for the popover, the
/// lens's for the panel.
fn surface_property(shell: &Shell, id: DatabaseId, surface: Surface) -> Option<TimeProperty> {
    match surface {
        Surface::Popover => control_property(shell, id).ok(),
        Surface::Panel => shell
            .explore
            .get(id)
            .and_then(|tab| tab.time.state.property.clone()),
    }
}

/// The days of the shared range, half-open, when it is on `property` and the
/// filter is on its label.
fn chosen_on(shell: &Shell, id: DatabaseId, property: &TimeProperty) -> Option<(Date, Date)> {
    let filter = frame_filter(shell, id).filter(|f| f.uses_date(property))?;
    chosen_of(filter.dates.as_ref()?, &property.property)
}

/// The day counts a surface shades with.
fn surface_days(shell: &Shell, id: DatabaseId, surface: Surface) -> Option<Arc<DayCounts>> {
    let tab = shell.explore.get(id)?;
    match surface {
        Surface::Popover => tab.dates.counts.days().cloned(),
        Surface::Panel => tab.time.state.days().cloned(),
    }
}

/// The filter bar's date control for `id`, with its popover's body while it
/// is open. Starts what the pickers need after the frame.
pub(super) fn date_control(
    shell: &Shell,
    id: DatabaseId,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> DateControl {
    let open = shell
        .explore
        .get(id)
        .is_some_and(|tab| tab.popover == Some(ExplorePopover::Dates));
    let time = shell
        .explore_frame(id)
        .is_some_and(|f| f.lens == Lens::Time);
    // GPUI drops this state when we switch tabs or databases, so returning
    // to a calendar also picks up a change in the system's week start.
    let previous = window
        .use_keyed_state(("explore-calendars", id.get()), cx, |_, _| (false, false))
        .update(cx, |last, _| std::mem::replace(last, (open, time)));
    cx.defer_in(window, move |shell, window, cx| {
        ensure(shell, id, previous, window, cx)
    });
    match control_property(shell, id) {
        Ok(property) => {
            let words =
                chosen_on(shell, id, &property).map_or_else(|| ANY_DATE.to_owned(), range_words);
            let body = open.then(|| popover_body(shell, id, &property, cx));
            DateControl {
                words,
                disabled: None,
                open,
                body,
            }
        }
        Err(why) => DateControl {
            words: ANY_DATE.to_owned(),
            disabled: Some(why),
            open: false,
            body: None,
        },
    }
}

/// The popover's body: the property, the picker and the summary.
fn popover_body(
    shell: &Shell,
    id: DatabaseId,
    property: &TimeProperty,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let Some(tab) = shell.explore.get(id) else {
        return div().into_any_element();
    };
    let failure = tab.dates.counts.failure().map(|why| {
        SMALL
            .apply(div())
            .flex()
            .gap(px(6.))
            .child(
                div()
                    .text_color(theme.warn)
                    .child(icon(Icon::Warning).size(px(14.))),
            )
            .child(format!("The counts could not be read: {why}"))
    });
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(SectionCaption::new(format!(
            "{} · {}",
            property.name(),
            property.kind_words()
        )))
        .child(tab.dates.picker.clone())
        .children(failure)
        .child(summary(shell, id, Surface::Popover, &theme, cx))
        .into_any_element()
}

/// The Time lens's right panel: the picker on the lens's property and year,
/// and the summary. Nothing while the lens shows no property.
pub(super) fn time_panel(shell: &Shell, id: DatabaseId, cx: &mut Context<Shell>) -> AnyElement {
    let theme = cx.theme().clone();
    let Some(tab) = shell.explore.get(id) else {
        return div().into_any_element();
    };
    let filter = frame_filter(shell, id);
    let showing = tab
        .time
        .state
        .property
        .as_ref()
        .is_some_and(|p| filter.is_some_and(|f| f.uses_date(p)));
    if !showing {
        return div().into_any_element();
    }
    div()
        .id("explore-time-panel")
        .debug_selector(|| "explore-time-panel".into())
        .flex_none()
        .w(px(300.))
        .h_full()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(12.))
        .p(px(16.))
        .border_l_1()
        .border_color(theme.line)
        .child(SectionCaption::new("Date picker"))
        .child(tab.dates.panel.clone())
        .child(summary(shell, id, Surface::Panel, &theme, cx))
        .into_any_element()
}

/// What the chosen days hold: the range in words, the count from the day
/// counts, and the top values of the property picked.
fn summary(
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
    let dates = &tab.dates;
    let choices = by_choices(shell, id, &property);
    let by = chosen_by(dates.by.as_deref(), &choices);
    let wanted = summary_wanted(shell, id, surface);
    let top: AnyElement = match (&wanted, &dates.summary) {
        (Some((compiled, snapshot)), Some((ran, at, result)))
            if ran == compiled && at == snapshot =>
        {
            match result {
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
            }
        }
        (None, _) => SMALL
            .apply(div())
            .text_color(theme.muted)
            .child("No property to group by.")
            .into_any_element(),
        _ => InlineProgress::new(format!("{prefix}-summary-progress"), "Counting…")
            .into_any_element(),
    };
    let by_open = dates.by_open;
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
fn summary_wanted(
    shell: &Shell,
    id: DatabaseId,
    surface: Surface,
) -> Option<(CompiledFilter, SystemTime)> {
    let property = surface_property(shell, id, surface)?;
    let filter = frame_filter(shell, id).filter(|f| f.uses_date(&property))?;
    let range = filter
        .dates
        .as_ref()
        .filter(|r| r.property == property.property)?;
    let choices = by_choices(shell, id, &property);
    let by = chosen_by(shell.explore.get(id)?.dates.by.as_deref(), &choices)?;
    let compiled = summary_statement(
        &lens_filter(Some(filter), &property),
        range,
        &by,
        SUMMARY_TOP,
    )
    .ok()?;
    let snapshot = shell
        .route()
        .workspace()
        .get(id)?
        .session()?
        .snapshot_time();
    Some((compiled, snapshot))
}

/// Before the next frame: when the popover opens, puts the focus in its
/// picker; reads the popover's day counts; keeps both pickers on their
/// counts, the range and the year; and reads the summary of the surface
/// showing.
fn ensure(
    shell: &mut Shell,
    id: DatabaseId,
    (was_open, was_time): (bool, bool),
    window: &mut Window,
    cx: &mut Context<Shell>,
) {
    let Some(db) = shell.route().workspace().get(id) else {
        return;
    };
    if db.state() != &OpenState::Open {
        return;
    }
    let lens = db.explore().frame.lens;
    let Some(tab) = shell.explore.get_mut(id) else {
        return;
    };
    let open = tab.popover == Some(ExplorePopover::Dates);
    let opened = open && !was_open;
    if opened || (lens == Lens::Time && !was_time) {
        tab.time.refresh_weekday(cx);
    }
    if opened {
        tab.dates.placed = false;
        tab.dates.by_open = false;
        let focus = tab.dates.picker.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    }
    if open {
        ensure_counts(shell, id, cx);
        sync_popover(shell, id, cx);
    }
    if lens == Lens::Time {
        sync_panel(shell, id, cx);
    }
    let surface = if open {
        Some(Surface::Popover)
    } else if lens == Lens::Time {
        Some(Surface::Panel)
    } else {
        None
    };
    if let Some(surface) = surface {
        ensure_summary(shell, id, surface, cx);
    }
}

/// Reads the popover's day counts: the years with data, then the days of
/// the year shown, over the frame's filter without its range. A count still
/// running for something else is stopped first.
fn ensure_counts(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let defaults = shell.default_guardrails();
    let Ok(property) = control_property(shell, id) else {
        return;
    };
    let Some(db) = shell.route().workspace().get(id) else {
        return;
    };
    let Some(session) = db.session() else {
        return;
    };
    let basis = Basis {
        snapshot: session.snapshot_time(),
        filter: lens_filter(db.explore().frame.filter.as_ref(), &property),
    };
    let options = profile_run_options(&defaults);
    let Some(tab) = shell.explore.get_mut(id) else {
        return;
    };
    let dates = &mut tab.dates;
    if dates.counts.property.as_ref() != Some(&property) {
        dates.counts.set_property(property);
        dates.placed = false;
    }
    dates.counts.rebase(basis.clone());
    let wanted = dates
        .counts
        .next_ask()
        .and_then(|ask| match ask.statement(&basis.filter) {
            Ok(compiled) => Some((ask, compiled, basis.clone())),
            Err(err) => {
                dates.counts.fail(ask, filter_error_words(&err));
                None
            }
        });
    let runner = dates.runner.clone();
    if runner.read(cx).is_busy() {
        if dates.running != wanted {
            runner.update(cx, |r, cx| r.stop(cx));
        }
        return;
    }
    let Some((ask, compiled, basis)) = wanted else {
        return;
    };
    let Some(session) = shell
        .route()
        .workspace()
        .get(id)
        .and_then(|db| db.session())
    else {
        return;
    };
    let (statement, params) = (compiled.statement.clone(), compiled.params.clone());
    let started = runner.update(cx, |r, cx| {
        run_statement(r, session, statement, params, options, cx)
    });
    if started.is_ok()
        && let Some(tab) = shell.explore.get_mut(id)
    {
        tab.dates.running = Some((ask, compiled, basis));
        cx.notify();
    }
}

/// A count ended: keep its rows, or why it failed, while it is still for the
/// popover's basis.
fn count_done(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(tab) = shell.explore.get_mut(id) else {
        return;
    };
    let dates = &mut tab.dates;
    let (state, result) = dates
        .runner
        .update(cx, |r, _| (r.state().clone(), r.take_result()));
    let Some((ask, _, basis)) = dates.running.take() else {
        return;
    };
    if dates.counts.basis() == Some(&basis) {
        match (state, result) {
            (RunState::Finished { .. }, Some(rows)) => dates.counts.store(&ask, &rows.rows),
            (RunState::Failed(err), _) => dates.counts.fail(ask, err.to_string()),
            (RunState::TimedOut { limit }, _) => dates.counts.fail(
                ask,
                format!(
                    "The count ran past the statement timeout ({} s).",
                    limit.as_secs()
                ),
            ),
            _ => {}
        }
    }
    cx.notify();
}

/// Keeps the popover's picker on its counts and the shared range, and, once
/// after it opens, puts it on the range or on the last day with data.
fn sync_popover(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let property = control_property(shell, id).ok();
    let chosen = property.as_ref().and_then(|p| chosen_on(shell, id, p));
    let Some(tab) = shell.explore.get_mut(id) else {
        return;
    };
    let first = tab.time.first_weekday();
    let dates = &mut tab.dates;
    let days = dates.counts.days().cloned();
    let picker = dates.picker.clone();
    picker.update(cx, |p, cx| {
        p.set_first(first, cx);
        p.set_counts(days.clone(), cx);
        p.show(chosen, cx);
    });
    if dates.placed {
        return;
    }
    let target = match (chosen, &days) {
        (Some((from, _)), _) => Some(from),
        (None, Some(days)) => Some(last_day_of(days)),
        (None, None) if dates.counts.years().is_some_and(|y| y.is_empty()) => None,
        (None, None) => return,
    };
    dates.placed = true;
    if let Some(day) = target {
        if let Ok(year) = i32::try_from(day.year) {
            dates.counts.year = Some(year);
        }
        picker.update(cx, |p, cx| p.move_to(day, cx));
    }
}

/// The last day with data in `days`, or 1 January of its year.
fn last_day_of(days: &DayCounts) -> Date {
    days.by_day.keys().next_back().copied().unwrap_or(Date {
        year: i64::from(days.year),
        month: 1,
        day: 1,
    })
}

/// Keeps the Time lens's picker on the lens's counts, its year and the
/// shared range.
fn sync_panel(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let property = surface_property(shell, id, Surface::Panel);
    let chosen = property.as_ref().and_then(|p| chosen_on(shell, id, p));
    let Some(tab) = shell.explore.get_mut(id) else {
        return;
    };
    let first = tab.time.first_weekday();
    let days = tab.time.state.days().cloned();
    let year = tab.time.state.year_shown();
    let panel = tab.dates.panel.clone();
    panel.update(cx, |p, cx| {
        p.set_first(first, cx);
        p.set_counts(days.clone(), cx);
        p.show(chosen, cx);
    });
    // When the lens shows another year, the panel follows once its counts
    // are read.
    let Some(year) = year else {
        return;
    };
    if tab.dates.panel_year == Some(year) {
        return;
    }
    let Some(days) = days.filter(|d| d.year == year) else {
        return;
    };
    tab.dates.panel_year = Some(year);
    let day = match chosen {
        Some((from, _)) if from.year == i64::from(year) => from,
        _ => last_day_of(&days),
    };
    if panel.read(cx).state().shown.0 != year {
        panel.update(cx, |p, cx| p.move_to(day, cx));
    }
}

/// Reads the summary of `surface` when the statement it needs changed.
fn ensure_summary(shell: &mut Shell, id: DatabaseId, surface: Surface, cx: &mut Context<Shell>) {
    let defaults = shell.default_guardrails();
    let Some(wanted) = summary_wanted(shell, id, surface) else {
        return;
    };
    let Some(session) = shell
        .route()
        .workspace()
        .get(id)
        .and_then(|db| db.session())
    else {
        return;
    };
    let options = profile_run_options(&defaults);
    let Some(tab) = shell.explore.get(id) else {
        return;
    };
    let dates = &tab.dates;
    let done = dates
        .summary
        .as_ref()
        .is_some_and(|(c, at, _)| (c, at) == (&wanted.0, &wanted.1));
    if done || dates.summary_running.as_ref() == Some(&wanted) {
        return;
    }
    let runner = dates.summary_runner.clone();
    if runner.read(cx).is_busy() {
        runner.update(cx, |r, cx| r.stop(cx));
        return;
    }
    let (statement, params) = (wanted.0.statement.clone(), wanted.0.params.clone());
    let started = runner.update(cx, |r, cx| {
        run_statement(r, session, statement, params, options, cx)
    });
    if started.is_ok()
        && let Some(tab) = shell.explore.get_mut(id)
    {
        tab.dates.summary_running = Some(wanted);
        cx.notify();
    }
}

/// The summary ended: keep its rows, or why it failed.
fn summary_done(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(tab) = shell.explore.get_mut(id) else {
        return;
    };
    let dates = &mut tab.dates;
    let (state, result) = dates
        .summary_runner
        .update(cx, |r, _| (r.state().clone(), r.take_result()));
    let Some((compiled, at)) = dates.summary_running.take() else {
        return;
    };
    let outcome = match (state, result) {
        (RunState::Finished { .. }, Some(rows)) => Ok(summary_rows(&rows.rows)),
        (RunState::Failed(err), _) => Err(format!("{err}.")),
        (RunState::TimedOut { limit }, _) => Err(format!(
            "The summary ran past the statement timeout ({} s).",
            limit.as_secs().max(1)
        )),
        _ => {
            cx.notify();
            return;
        }
    };
    dates.summary = Some((compiled, at, outcome));
    cx.notify();
}

/// A picker chose days, or showed another month.
fn picker_event(
    shell: &mut Shell,
    id: DatabaseId,
    surface: Surface,
    event: DatePickerEvent,
    cx: &mut Context<Shell>,
) {
    match event {
        DatePickerEvent::Chosen(chosen) => {
            if let Err(why) = shell.set_explore_dates(id, surface, chosen, cx) {
                log::warn!("explore: the days were not chosen: {why}");
            }
        }
        DatePickerEvent::MonthShown(year, _) => match surface {
            Surface::Popover => {
                if let Some(tab) = shell.explore.get_mut(id) {
                    tab.dates.counts.year = Some(year);
                }
                cx.notify();
            }
            Surface::Panel => {
                let shown = shell
                    .explore
                    .get(id)
                    .and_then(|tab| tab.time.state.year_shown());
                if let Some(tab) = shell.explore.get_mut(id) {
                    tab.dates.panel_year = Some(year);
                }
                if shown != Some(year) {
                    shell.set_time_year(id, year, cx);
                }
            }
        },
    }
}

/// What the date pickers do, for their controls, the start words and the
/// tests.
impl Shell {
    /// The date pickers of `id`, once its Explore tab exists.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn explore_dates(&self, id: DatabaseId) -> Option<&DatesPopover> {
        self.explore.get(id).map(|tab| &tab.dates)
    }

    /// Sets the shared date filter to the days `chosen` (half-open) on the
    /// property of `surface`.
    pub(crate) fn set_explore_dates(
        &mut self,
        id: DatabaseId,
        surface: Surface,
        chosen: (Date, Date),
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let property =
            surface_property(self, id, surface).ok_or("the picker has no date property")?;
        self.select_date_range(id, &property, chosen, cx)
    }

    /// The picker and brush both select a half-open range.
    pub(super) fn select_date_range(
        &mut self,
        id: DatabaseId,
        property: &TimeProperty,
        chosen: (Date, Date),
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if property.is_inferred() {
            return Err("inferred dates cannot be filtered in the engine");
        }
        let range = calendar::date_range(&property.property, &property.kind, chosen);
        let filter = self
            .route
            .workspace_mut()
            .get_mut(id)
            .and_then(|db| db.explore_mut().frame.filter.as_mut())
            .filter(|f| f.uses_date(property))
            .ok_or("the filter is not on the property's label")?;
        filter.dates = Some(range);
        // A brush or popover choice may be outside the year now in view.
        if filter.date_path.is_some()
            && let Some(tab) = self.explore.get_mut(id)
        {
            tab.time.state.year = i32::try_from(chosen.0.year).ok();
            tab.dates.panel.update(cx, |p, cx| p.move_to(chosen.0, cx));
        }
        cx.notify();
        Ok(())
    }

    /// Opens the filter bar's date popover of `id`, or says why it cannot.
    pub(crate) fn open_explore_dates(
        &mut self,
        id: DatabaseId,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        control_property(self, id)?;
        let tab = self
            .explore
            .get_mut(id)
            .ok_or("the Explore tab is not open")?;
        tab.popover = Some(ExplorePopover::Dates);
        cx.notify();
        Ok(())
    }

    /// Chooses in a picker as the keyboard does: `mode`, then the cursor on
    /// `from` and Enter; in Range mode, then the cursor on `to` and Enter.
    /// The Time lens's panel when the lens shows, else the filter bar's
    /// popover, opened first.
    pub(crate) fn date_pick(
        &mut self,
        id: DatabaseId,
        mode: calendar::PickMode,
        from: Date,
        to: Date,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let lens = self
            .explore_frame(id)
            .map(|f| f.lens)
            .ok_or("no database is open")?;
        let picker = if lens == Lens::Time {
            surface_property(self, id, Surface::Panel)
                .ok_or("the Time lens shows no date property")?;
            self.explore.get(id).map(|tab| tab.dates.panel.clone())
        } else {
            self.open_explore_dates(id, cx)?;
            self.explore.get(id).map(|tab| tab.dates.picker.clone())
        }
        .ok_or("the Explore tab is not open")?;
        picker.update(cx, |p, cx| {
            p.set_mode(mode, cx);
            p.move_to(from, cx);
            p.choose(cx);
            if mode == calendar::PickMode::Range {
                p.move_to(to, cx);
                p.choose(cx);
            }
        });
        Ok(())
    }

    /// The shared date range of `id` in words, when one is set.
    pub(crate) fn explore_dates_words(&self, id: DatabaseId) -> Option<String> {
        let range = frame_filter(self, id)?.dates.as_ref()?;
        chosen_of(range, &range.property).map(range_words)
    }

    fn toggle_dates_summary_by(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        if let Some(tab) = self.explore.get_mut(id) {
            tab.dates.by_open = !tab.dates.by_open;
        }
        cx.notify();
    }

    fn set_dates_summary_by(&mut self, id: DatabaseId, by: &str, cx: &mut Context<Self>) {
        if let Some(tab) = self.explore.get_mut(id) {
            tab.dates.by = Some(by.to_owned());
            tab.dates.by_open = false;
        }
        cx.notify();
    }
}
