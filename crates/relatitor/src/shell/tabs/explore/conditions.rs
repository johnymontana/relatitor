//! The filter bar's Add control (issue #396): a pill after the date control
//! that opens a popover with four rows, Text, Equals, Date and Area.
//!
//! - Text and Equals open a second step in the same popover: the label's
//!   properties that the condition can name
//!   ([`relatitor_core::explore::conditions::condition_properties`]), a field
//!   for the text or the value, and Add. A value that does not read as the
//!   property's kind shows the core's words under the field and adds
//!   nothing. Equals also lists the property's commonest values, at most
//!   [`EQUALS_CHOICES`], read by one statement from the core on the tab's own
//!   runner with the session's safe mode and the default timeout
//!   (ADR-0048), stopped when the popover closes; clicking one adds it.
//! - Date opens the date control's own popover ([`super::dates`]).
//! - Area shows the Map lens with its Box or Circle tool (issue #50): there
//!   is no second way to draw an area.
//!
//! Each condition shows as a chip with an ×, drawn by the filter bar from
//! the core's chips. The text match uses a fulltext index when one covers
//! the property, else `CONTAINS` (provisional, issue #396).

use std::sync::Arc;
use std::time::SystemTime;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, Focusable, Subscription, Window, div, prelude::*,
    px,
};
use relatitor_core::catalog::CatalogState;
use relatitor_core::explore::calendar::summary_rows;
use relatitor_core::explore::conditions::{
    self, ConditionError, ConditionProperty, EQUALS_CHOICES, condition_properties,
    equals_choices_statement, equals_condition, equals_value, text_condition,
};
use relatitor_core::explore::filter::CompiledFilter;
use relatitor_core::explore::frame::{CHECKING, availability_in};
use relatitor_core::explore::{ProfileState, TypeProfile};
use relatitor_core::query::param_row;
use relatitor_core::result::{ResultSet, Value};
use relatitor_core::settings::Lens;
use relatitor_core::shell::{DatabaseId, OpenState};

use super::state::{ExplorePopover, profile_run_options};
use crate::icons::{Icon, icon};
use crate::query_runner::{QueryRunner, RunEvent, RunState, run_statement};
use crate::shell::Shell;
use crate::theme::{ActiveTheme, Theme};
use crate::typography::{MONO, SMALL};
use crate::ui::button::{Button, ButtonKind};
use crate::ui::list_row::ListRow;
use crate::ui::map::MapTool;
use crate::ui::pill::Pill;
use crate::ui::popover::{Popover, popover_panel};
use crate::ui::progress::InlineProgress;
use crate::ui::section_caption::SectionCaption;
use crate::ui::text_input::{InputEvent, TextInput};
use crate::ui::tooltip::Tooltip;

/// What the Add control says.
pub const ADD: &str = "Add";
/// Why the Add control is disabled before a label is chosen.
pub const NO_LABEL: &str = "Choose a label to add a condition.";

/// The commonest values read for the value picker: their statement and
/// snapshot, and the values with their counts, or why they failed.
type Choices = (
    CompiledFilter,
    SystemTime,
    Result<Vec<(Value, u64)>, String>,
);

/// The Add control's state for one database's Explore tab.
pub struct AddCondition {
    /// The field for the text to match or the value to equal.
    pub(crate) input: Entity<TextInput>,
    /// The property picked in the step showing.
    property: Option<String>,
    /// Why the last Add was refused.
    error: Option<String>,
    runner: Entity<QueryRunner<ResultSet>>,
    /// The choices statement running, and its snapshot.
    running: Option<(CompiledFilter, SystemTime)>,
    choices: Option<Choices>,
    /// The step shown at the last frame.
    step: Option<ExplorePopover>,
    _subscriptions: Vec<Subscription>,
}

impl AddCondition {
    pub(super) fn new(id: DatabaseId, cx: &mut Context<Shell>) -> Self {
        let input = cx.new(TextInput::new);
        let runner = cx.new(|_| QueryRunner::<ResultSet>::new());
        let subscriptions = vec![
            cx.subscribe(
                &input,
                move |shell, _, event: &InputEvent, cx| match event {
                    InputEvent::Submitted => shell.submit_add_condition(id, cx),
                    InputEvent::Changed => {
                        if let Some(tab) = shell.explore.get_mut(id)
                            && tab.add.error.take().is_some()
                        {
                            cx.notify();
                        }
                    }
                },
            ),
            cx.observe(&runner, |_, _, cx| cx.notify()),
            cx.subscribe(&runner, move |shell, _, event: &RunEvent, cx| {
                if *event == RunEvent::Done {
                    choices_done(shell, id, cx);
                }
            }),
        ];
        Self {
            input,
            property: None,
            error: None,
            runner,
            running: None,
            choices: None,
            step: None,
            _subscriptions: subscriptions,
        }
    }

    /// Whether the value choices are being read.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn is_busy(&self, cx: &gpui::App) -> bool {
        self.runner.read(cx).is_busy()
    }

    /// The value choices read for the property picked, once read.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn choices(&self) -> Option<&Result<Vec<(Value, u64)>, String>> {
        self.choices.as_ref().map(|(_, _, result)| result)
    }

    /// Why the last Add was refused.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
}

/// Whether `popover` is one of the Add control's steps.
fn is_add_step(popover: Option<ExplorePopover>) -> bool {
    matches!(
        popover,
        Some(ExplorePopover::AddCondition | ExplorePopover::AddText | ExplorePopover::AddEquals)
    )
}

fn profile_of(shell: &Shell, id: DatabaseId) -> Option<Arc<TypeProfile>> {
    match shell.route().workspace().get(id)?.explore().profile_state() {
        ProfileState::Loaded(_, profile) => Some(profile.clone()),
        _ => None,
    }
}

/// The filter's label and the properties of it that a condition can name;
/// else why there are none to show yet.
fn label_properties(
    shell: &Shell,
    id: DatabaseId,
) -> Result<(String, Vec<ConditionProperty>), String> {
    let label = shell
        .explore_frame(id)
        .and_then(|frame| frame.filter.as_ref())
        .map(|filter| filter.label.clone())
        .ok_or_else(|| NO_LABEL.to_owned())?;
    let db = shell
        .route()
        .workspace()
        .get(id)
        .ok_or_else(|| NO_LABEL.to_owned())?;
    let CatalogState::Loaded(catalog) = db.catalog() else {
        return Err(CHECKING.to_owned());
    };
    let profile = profile_of(shell, id);
    let properties = condition_properties(catalog, profile.as_deref(), &label);
    Ok((label, properties))
}

/// The properties a step lists: strings for Text, the rest that can be
/// matched for Equals.
fn step_properties(all: &[ConditionProperty], step: ExplorePopover) -> Vec<ConditionProperty> {
    all.iter()
        .filter(|p| match step {
            ExplorePopover::AddText => p.text,
            _ => p.equals,
        })
        .cloned()
        .collect()
}

/// The property picked in `step`, while it is listed, else the first.
fn picked(shell: &Shell, id: DatabaseId, step: ExplorePopover) -> Option<ConditionProperty> {
    let (_, all) = label_properties(shell, id).ok()?;
    let listed = step_properties(&all, step);
    let chosen = shell.explore.get(id)?.add.property.as_deref();
    chosen
        .and_then(|name| listed.iter().find(|p| p.name == name))
        .or(listed.first())
        .cloned()
}

/// Use the same property and kind as submission, including the default pick.
fn equals_placeholder(shell: &Shell, id: DatabaseId) -> &'static str {
    picked(shell, id, ExplorePopover::AddEquals)
        .and_then(|property| property.kind.example())
        .unwrap_or("Value")
}

/// The filter bar's Add control for `id`, with its popover while open.
/// Starts what the popover needs after the frame.
pub(super) fn add_control(
    shell: &Shell,
    id: DatabaseId,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    cx.defer_in(window, move |shell, window, cx| {
        ensure(shell, id, window, cx)
    });
    let theme = cx.theme().clone();
    let popover = shell.explore.get(id).and_then(|tab| tab.popover);
    let no_label = shell
        .explore_frame(id)
        .is_none_or(|frame| frame.filter.is_none());
    let open = is_add_step(popover) && !no_label;
    let pill = Pill::new("explore-add-condition", ADD)
        .icon(Icon::Plus)
        .disabled(no_label)
        .on_click(cx.listener(move |shell, _, _, cx| shell.toggle_add_condition(id, cx)));
    let trigger = div()
        .id("explore-add-condition-trigger")
        .debug_selector(|| "explore-add-condition".into())
        .child(pill)
        .when(no_label, |this| {
            this.relative()
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .debug_selector(|| "explore-add-condition-disabled".into()),
                )
                .tooltip(Tooltip::text(NO_LABEL, None))
        });
    let body = match popover {
        Some(step @ (ExplorePopover::AddText | ExplorePopover::AddEquals)) if open => {
            step_body(shell, id, step, &theme, cx)
        }
        _ if open => menu_body(shell, id, &theme, cx),
        _ => div().into_any_element(),
    };
    let entity = cx.entity().downgrade();
    div()
        .flex_none()
        .child(
            Popover::new("explore-add-popover", open)
                .trigger(trigger)
                .content(
                    popover_panel(&theme)
                        .id("explore-add-popover")
                        .debug_selector(|| "explore-add-popover".into())
                        .w(px(288.))
                        .max_h(px(560.))
                        .overflow_y_scroll()
                        .gap(px(6.))
                        .child(body),
                )
                .on_dismiss(move |_, cx| {
                    entity
                        .update(cx, |shell, cx| shell.close_explore_popover(id, cx))
                        .ok();
                }),
        )
        .into_any_element()
}

/// A row of the menu, with its selector, and the reason under it when it is
/// disabled.
fn menu_row(
    selector: &'static str,
    row: ListRow,
    why: Option<String>,
    theme: &Theme,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .debug_selector(move || selector.into())
                .child(row.disabled(why.is_some())),
        )
        .when_some(why, |this, why| {
            this.child(
                SMALL
                    .apply(div())
                    .debug_selector(move || format!("{selector}-reason"))
                    .pl(px(34.))
                    .text_color(theme.muted)
                    .child(why),
            )
        })
        .into_any_element()
}

/// The first step: Text, Equals, Date and the two Area rows.
fn menu_body(shell: &Shell, id: DatabaseId, theme: &Theme, cx: &mut Context<Shell>) -> AnyElement {
    let (text_why, equals_why) = match label_properties(shell, id) {
        Ok((label, all)) => (
            (!all.iter().any(|p| p.text)).then(|| format!("No text property on {label}")),
            (!all.iter().any(|p| p.equals))
                .then(|| format!("No property on {label} to match a value")),
        ),
        Err(why) => (Some(why.clone()), Some(why)),
    };
    let date_why = super::dates::control_property(shell, id).err();
    let area_why = availability_in(&shell.explore_lenses(id), Lens::Map)
        .reason()
        .map(str::to_owned)
        .or_else(|| {
            let filter = shell.explore_frame(id)?.filter.as_ref()?;
            super::map::target(shell, id)
                .is_none()
                .then(|| format!("No point property on {}", filter.label))
        });

    let text = ListRow::new("explore-add-text", "Text")
        .icon(Icon::Search)
        .on_click(cx.listener(move |shell, _, _, cx| {
            shell.open_add_condition_step(id, ExplorePopover::AddText, cx)
        }));
    let equals = ListRow::new("explore-add-equals", "Equals")
        .icon(Icon::Tag)
        .on_click(cx.listener(move |shell, _, _, cx| {
            shell.open_add_condition_step(id, ExplorePopover::AddEquals, cx)
        }));
    let date = ListRow::new("explore-add-date", "Date")
        .icon(Icon::Calendar)
        .on_click(cx.listener(move |shell, _, _, cx| {
            shell.toggle_explore_popover(id, ExplorePopover::Dates, cx)
        }));
    let draw_box = ListRow::new("explore-add-box", "Draw a box on the map")
        .icon(Icon::BoxSelect)
        .on_click(cx.listener(move |shell, _, _, cx| {
            shell.close_explore_popover(id, cx);
            shell.draw_on_map(MapTool::Box, cx);
        }));
    let draw_circle = ListRow::new("explore-add-circle", "Draw a circle on the map")
        .icon(Icon::CircleSelect)
        .on_click(cx.listener(move |shell, _, _, cx| {
            shell.close_explore_popover(id, cx);
            shell.draw_on_map(MapTool::Circle, cx);
        }));
    div()
        .debug_selector(|| "explore-add-menu".into())
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(SectionCaption::new("Add a condition"))
        .child(menu_row("explore-add-text", text, text_why, theme))
        .child(menu_row("explore-add-equals", equals, equals_why, theme))
        .child(menu_row("explore-add-date", date, date_why, theme))
        .child(SectionCaption::new("Area"))
        .child(menu_row(
            "explore-add-box",
            draw_box,
            area_why.clone(),
            theme,
        ))
        .child(menu_row("explore-add-circle", draw_circle, area_why, theme))
        .into_any_element()
}

/// The second step of Text or Equals: the properties, the field, why the
/// last Add was refused, the value choices for Equals, then Back and Add.
fn step_body(
    shell: &Shell,
    id: DatabaseId,
    step: ExplorePopover,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let Some(tab) = shell.explore.get(id) else {
        return div().into_any_element();
    };
    let add = &tab.add;
    let listed = label_properties(shell, id)
        .map(|(_, all)| step_properties(&all, step))
        .unwrap_or_default();
    let chosen = picked(shell, id, step);
    let rows: Vec<AnyElement> = listed
        .iter()
        .enumerate()
        .map(|(at, property)| {
            let name = property.name.clone();
            let selector = format!("explore-add-property-{name}");
            div()
                .debug_selector(move || selector.clone())
                .child(
                    ListRow::new(("explore-add-property", at), name.clone())
                        .selected(chosen.as_ref().is_some_and(|c| c.name == name))
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            shell.choose_condition_property(id, &name, cx)
                        })),
                )
                .into_any_element()
        })
        .collect();
    let error = add.error.clone().map(|why| {
        SMALL
            .apply(div())
            .debug_selector(|| "explore-add-error".into())
            .flex()
            .items_center()
            .gap(px(6.))
            // A warning carries its icon and its words, not colour alone.
            .child(
                div()
                    .text_color(theme.warn)
                    .child(icon(Icon::Warning).size(px(14.))),
            )
            .child(why)
    });
    let title = match step {
        ExplorePopover::AddText => "Text contains or matches",
        _ => "Equals",
    };
    let choices = (step == ExplorePopover::AddEquals)
        .then(|| {
            chosen
                .as_ref()
                .map(|p| choices_view(shell, id, p, theme, cx))
        })
        .flatten();
    div()
        .debug_selector(|| "explore-add-step".into())
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(SectionCaption::new(title))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .max_h(px(180.))
                .children(rows),
        )
        .child(
            div()
                .debug_selector(|| "explore-add-input".into())
                .child(add.input.clone()),
        )
        .children(error)
        .children(choices)
        .child(
            div()
                .flex()
                .gap(px(8.))
                .justify_end()
                .child(div().debug_selector(|| "explore-add-back".into()).child(
                    Button::new("explore-add-back", "Back").on_click(cx.listener(
                        move |shell, _, _, cx| {
                            shell.open_add_condition_step(id, ExplorePopover::AddCondition, cx)
                        },
                    )),
                ))
                .child(
                    div().debug_selector(|| "explore-add-submit".into()).child(
                        Button::new("explore-add-submit", ADD)
                            .kind(ButtonKind::Primary)
                            .on_click(cx.listener(move |shell, _, _, cx| {
                                shell.submit_add_condition(id, cx)
                            })),
                    ),
                ),
        )
        .into_any_element()
}

/// The property's commonest values, each with its count; clicking one adds
/// it.
fn choices_view(
    shell: &Shell,
    id: DatabaseId,
    property: &ConditionProperty,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let caption = SectionCaption::new(format!("The {EQUALS_CHOICES} commonest values"));
    let wanted = choices_wanted(shell, id, &property.name);
    let read = shell
        .explore
        .get(id)
        .and_then(|tab| tab.add.choices.as_ref());
    let body: AnyElement = match (&wanted, read) {
        (Some((compiled, snapshot)), Some((ran, at, result)))
            if ran == compiled && at == snapshot =>
        {
            match result {
                Ok(rows) if rows.is_empty() => SMALL
                    .apply(div())
                    .text_color(theme.muted)
                    .child("No node has a value here.")
                    .into_any_element(),
                Ok(rows) => div()
                    .debug_selector(|| "explore-add-choices".into())
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .children(rows.iter().enumerate().map(|(at, (value, count))| {
                        let text = match value {
                            Value::Null => "(no value)".to_owned(),
                            other => param_row("", other).text,
                        };
                        let name = property.name.clone();
                        let picked = value.clone();
                        div()
                            .debug_selector(move || format!("explore-add-choice-{at}"))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div().flex_1().min_w_0().child(
                                    ListRow::new(("explore-add-choice", at), text)
                                        .disabled(*value == Value::Null)
                                        .on_click(cx.listener(move |shell, _, _, cx| {
                                            if let Err(why) = shell.add_explore_equals_value(
                                                id,
                                                &name,
                                                picked.clone(),
                                                cx,
                                            ) {
                                                shell.set_add_condition_error(id, why, cx);
                                            }
                                        })),
                                ),
                            )
                            .child(
                                MONO.apply(div())
                                    .flex_none()
                                    .text_color(theme.muted)
                                    .child(count.to_string()),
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
        (None, _) => div().into_any_element(),
        _ => InlineProgress::new("explore-add-choices-progress", "Counting…").into_any_element(),
    };
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(caption)
        .child(body)
        .into_any_element()
}

/// The choices statement for `property` over the frame's filter, and the
/// snapshot it is for.
fn choices_wanted(
    shell: &Shell,
    id: DatabaseId,
    property: &str,
) -> Option<(CompiledFilter, SystemTime)> {
    let filter = shell.explore_frame(id)?.filter.as_ref()?;
    let compiled = equals_choices_statement(filter, property).ok()?;
    let snapshot = shell
        .route()
        .workspace()
        .get(id)?
        .session()?
        .snapshot_time();
    Some((compiled, snapshot))
}

/// Before the next frame: when a step opens, empties the field and puts the
/// focus in it; while Equals shows, reads its value choices; otherwise stops
/// a read still running.
fn ensure(shell: &mut Shell, id: DatabaseId, window: &mut Window, cx: &mut Context<Shell>) {
    let Some(db) = shell.route().workspace().get(id) else {
        return;
    };
    if db.state() != &OpenState::Open {
        return;
    }
    let Some(tab) = shell.explore.get_mut(id) else {
        return;
    };
    let step = tab.popover.filter(|p| is_add_step(Some(*p)));
    if tab.add.step != step {
        tab.add.step = step;
        if matches!(
            step,
            Some(ExplorePopover::AddText | ExplorePopover::AddEquals)
        ) {
            let input = tab.add.input.clone();
            let placeholder = match step {
                Some(ExplorePopover::AddText) => "Text to find",
                _ => equals_placeholder(shell, id),
            };
            input.update(cx, |i, cx| {
                i.set_text("", cx);
                i.set_placeholder(placeholder, cx);
            });
            let focus = input.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        }
    }
    if step == Some(ExplorePopover::AddEquals) {
        ensure_choices(shell, id, cx);
    } else {
        let runner = tab_runner(shell, id);
        if let Some(runner) = runner
            && runner.read(cx).is_busy()
        {
            runner.update(cx, |r, cx| r.stop(cx));
        }
    }
}

fn tab_runner(shell: &Shell, id: DatabaseId) -> Option<Entity<QueryRunner<ResultSet>>> {
    shell.explore.get(id).map(|tab| tab.add.runner.clone())
}

/// Reads the value choices of the property picked, when the statement they
/// need changed. A read still running for something else is stopped first.
fn ensure_choices(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let defaults = shell.default_guardrails();
    let Some(property) = picked(shell, id, ExplorePopover::AddEquals) else {
        return;
    };
    let Some(wanted) = choices_wanted(shell, id, &property.name) else {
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
    let add = &tab.add;
    let done = add
        .choices
        .as_ref()
        .is_some_and(|(c, at, _)| (c, at) == (&wanted.0, &wanted.1));
    if done || add.running.as_ref() == Some(&wanted) {
        return;
    }
    let runner = add.runner.clone();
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
        tab.add.running = Some(wanted);
        cx.notify();
    }
}

/// The value choices ended: keep them, or why they failed.
fn choices_done(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(tab) = shell.explore.get_mut(id) else {
        return;
    };
    let add = &mut tab.add;
    let (state, result) = add
        .runner
        .update(cx, |r, _| (r.state().clone(), r.take_result()));
    let Some((compiled, at)) = add.running.take() else {
        return;
    };
    let outcome = match (state, result) {
        (RunState::Finished { .. }, Some(rows)) => Ok(summary_rows(&rows.rows)),
        (RunState::Failed(err), _) => Err(format!("{err}.")),
        (RunState::TimedOut { limit }, _) => Err(format!(
            "The values ran past the statement timeout ({} s).",
            limit.as_secs().max(1)
        )),
        _ => {
            cx.notify();
            return;
        }
    };
    add.choices = Some((compiled, at, outcome));
    cx.notify();
}

/// What the Add control does, for its rows, the start words and the tests.
impl Shell {
    /// Opens the Add control's popover on its first step, or closes it when
    /// one of its steps is open.
    pub(crate) fn toggle_add_condition(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        let no_label = self
            .explore_frame(id)
            .is_none_or(|frame| frame.filter.is_none());
        if let Some(tab) = self.explore.get_mut(id) {
            tab.popover = if is_add_step(tab.popover) || no_label {
                None
            } else {
                Some(ExplorePopover::AddCondition)
            };
        }
        cx.notify();
    }

    /// Opens the Add control's popover on its menu, as a click on Add does.
    /// Refused while no label is chosen.
    pub(crate) fn open_add_condition(
        &mut self,
        id: DatabaseId,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if self
            .explore_frame(id)
            .is_none_or(|frame| frame.filter.is_none())
        {
            return Err("no label is chosen in the Explore filter");
        }
        self.open_add_condition_step(id, ExplorePopover::AddCondition, cx);
        Ok(())
    }

    /// Shows `step` of the Add control: its menu, Text or Equals.
    pub(crate) fn open_add_condition_step(
        &mut self,
        id: DatabaseId,
        step: ExplorePopover,
        cx: &mut Context<Self>,
    ) {
        if !is_add_step(Some(step)) {
            return;
        }
        if let Some(tab) = self.explore.get_mut(id) {
            tab.popover = Some(step);
            tab.add.property = None;
            tab.add.error = None;
        }
        cx.notify();
    }

    /// Picks the property the step showing names.
    pub(crate) fn choose_condition_property(
        &mut self,
        id: DatabaseId,
        name: &str,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self.explore.get_mut(id) {
            tab.add.property = Some(name.to_owned());
            tab.add.error = None;
            if tab.popover == Some(ExplorePopover::AddEquals) {
                let input = tab.add.input.clone();
                let placeholder = equals_placeholder(self, id);
                input.update(cx, |i, cx| i.set_placeholder(placeholder, cx));
            }
        }
        cx.notify();
    }

    fn set_add_condition_error(&mut self, id: DatabaseId, why: String, cx: &mut Context<Self>) {
        if let Some(tab) = self.explore.get_mut(id) {
            tab.add.error = Some(why);
        }
        cx.notify();
    }

    /// Adds the condition of the step showing from its property and field,
    /// or keeps why it was refused to show under the field.
    pub(crate) fn submit_add_condition(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        let Some(tab) = self.explore.get(id) else {
            return;
        };
        let Some(step) = tab
            .popover
            .filter(|p| matches!(p, ExplorePopover::AddText | ExplorePopover::AddEquals))
        else {
            return;
        };
        let text = tab.add.input.read(cx).text().to_owned();
        let property = picked(self, id, step).map(|p| p.name).unwrap_or_default();
        let added = match step {
            ExplorePopover::AddText => self.add_explore_text(id, &property, &text, cx),
            _ => self.add_explore_equals(id, &property, &text, cx),
        };
        if let Err(why) = added {
            self.set_add_condition_error(id, why, cx);
        }
    }

    /// Adds a text match on `property` for `text`, as the Text step's Add
    /// does, and closes the popover; else the words of why not.
    pub(crate) fn add_explore_text(
        &mut self,
        id: DatabaseId,
        property: &str,
        text: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let (label, all) = label_properties(self, id)?;
        if !property.is_empty() && !all.iter().any(|p| p.text && p.name == property) {
            return Err(ConditionError::UnknownProperty(property.to_owned()).to_string());
        }
        let condition = {
            let db = self.route().workspace().get(id).ok_or(NO_LABEL)?;
            let CatalogState::Loaded(catalog) = db.catalog() else {
                return Err(CHECKING.to_owned());
            };
            text_condition(catalog, &label, property, text).map_err(|e| e.to_string())?
        };
        let frame = self.explore_frame_mut(id).ok_or(NO_LABEL)?;
        conditions::add_text(frame, condition).map_err(|e| e.to_string())?;
        self.condition_added(id, cx);
        Ok(())
    }

    /// Adds `property` equal to `text` read as its kind, as the Equals
    /// step's Add does, and closes the popover; else the words of why not.
    pub(crate) fn add_explore_equals(
        &mut self,
        id: DatabaseId,
        property: &str,
        text: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let target = self.equals_target(id, property)?;
        let condition = equals_condition(&target, text).map_err(|e| e.to_string())?;
        let frame = self.explore_frame_mut(id).ok_or(NO_LABEL)?;
        conditions::add_equals(frame, condition).map_err(|e| e.to_string())?;
        self.condition_added(id, cx);
        Ok(())
    }

    /// Adds `property` equal to `value`, as a click on one of the value
    /// choices does.
    pub(crate) fn add_explore_equals_value(
        &mut self,
        id: DatabaseId,
        property: &str,
        value: Value,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let target = self.equals_target(id, property)?;
        let condition = equals_value(&target, value).map_err(|e| e.to_string())?;
        let frame = self.explore_frame_mut(id).ok_or(NO_LABEL)?;
        conditions::add_equals(frame, condition).map_err(|e| e.to_string())?;
        self.condition_added(id, cx);
        Ok(())
    }

    /// The property an equality on `id` can name, by name.
    fn equals_target(&self, id: DatabaseId, property: &str) -> Result<ConditionProperty, String> {
        if property.is_empty() {
            return Err(ConditionError::NoProperty.to_string());
        }
        let (_, all) = label_properties(self, id)?;
        all.into_iter()
            .find(|p| p.equals && p.name == property)
            .ok_or_else(|| ConditionError::UnknownProperty(property.to_owned()).to_string())
    }

    /// A condition was added: the popover closes and its field empties.
    fn condition_added(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        if let Some(tab) = self.explore.get_mut(id) {
            tab.add.error = None;
            tab.add.property = None;
            if is_add_step(tab.popover) {
                tab.popover = None;
            }
            let input = tab.add.input.clone();
            input.update(cx, |i, cx| i.set_text("", cx));
        }
        cx.notify();
    }
}
