//! A bulk proposal belongs to a single writer lease. Resolve its target
//! ids before showing a count and refuse to stage against a changed source.

use gpui::{AppContext as _, Context, Entity, Task, actions, div, prelude::*, px};
use relatitor_core::edit::GroupId;
use relatitor_core::edit::bulk::{BulkEdit, BulkError, Targets};
use relatitor_core::explore::filter::Filter;
use relatitor_core::query::{ParamKind, param_row, parse_param};
use relatitor_core::session::{CancelToken, RunOptions};
use relatitor_core::shell::{DatabaseId, DatabaseTab, OpenDatabase, Selected, SelectedElements};

use super::{Lease, impact::Preview};
use crate::shell::Shell;
use crate::shell::registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError};
use crate::theme::ActiveTheme;
use crate::typography::SMALL;
use crate::ui::button::{Button, ButtonKind};
use crate::ui::segmented::{Segment, SegmentedControl};
use crate::ui::switch::Switch;
use crate::ui::text_input::TextInput;

actions!(edit, [BulkSelection, BulkFilter]);

pub fn register_actions(registry: &mut ActionRegistry) -> Result<(), RegistryError> {
    registry.register(ActionEntry::new::<BulkSelection>(
        "edit.bulk_selection",
        "Bulk edit selected elements",
        ActionScope::Database,
        MapsTo::AppOnly,
    ))?;
    registry.register(ActionEntry::new::<BulkFilter>(
        "edit.bulk_filter",
        "Bulk edit all Explore matches",
        ActionScope::Database,
        MapsTo::Relate("RETURN DISTINCT id(n)"),
    ))
}

fn selection(db: &OpenDatabase) -> bool {
    !db.selected_elements().is_empty()
        && db
            .selected_elements()
            .items()
            .iter()
            .all(|e| matches!(e, Selected::Node(_) | Selected::Relationship(_)))
}

fn filter(db: &OpenDatabase) -> Option<&Filter> {
    if db.tab() != DatabaseTab::Explore {
        return None;
    }
    db.explore().frame.filter()
}

/// Both inputs belong to the preview. Neither may silently change while it is open.
struct Source {
    selection: SelectedElements,
    filter: Option<Filter>,
    all: bool,
}

impl Source {
    fn current(&self, db: &OpenDatabase) -> bool {
        &self.selection == db.selected_elements() && self.filter.as_ref() == filter(db)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Set,
    Remove,
    AddLabel,
    RemoveLabel,
    Delete,
}

const ACTIONS: [(Action, &str); 5] = [
    (Action::Set, "Set property"),
    (Action::Remove, "Remove property"),
    (Action::AddLabel, "Add label"),
    (Action::RemoveLabel, "Remove label"),
    (Action::Delete, "Delete"),
];

const KINDS: &[ParamKind] = &[
    ParamKind::String,
    ParamKind::Integer,
    ParamKind::Float,
    ParamKind::Boolean,
    ParamKind::Date,
    ParamKind::Datetime,
    ParamKind::Time,
    ParamKind::Duration,
    ParamKind::Json,
];

struct Reading {
    cancel: CancelToken,
    _task: Task<()>,
}

impl Drop for Reading {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

pub(super) struct Panel {
    source: Source,
    reading: Option<Reading>,
    targets: Option<Targets>,
    name: Entity<TextInput>,
    value: Entity<TextInput>,
    kind: ParamKind,
    action: Action,
    detach: bool,
    error: Option<String>,
    confirm: Option<BulkEdit>,
    impact: Option<Preview>,
    staged: Option<(GroupId, String)>,
}

impl Panel {
    fn proposal(&self, cx: &gpui::App) -> Result<BulkEdit, String> {
        let key = self.name.read(cx).text().trim().to_owned();
        Ok(match self.action {
            Action::Set => BulkEdit::SetProperty {
                key,
                value: parse_param(self.kind, self.value.read(cx).text())
                    .map_err(|e| e.to_string())?,
            },
            Action::Remove => BulkEdit::RemoveProperty { key },
            Action::AddLabel => BulkEdit::AddLabel { label: key },
            Action::RemoveLabel => BulkEdit::RemoveLabel { label: key },
            Action::Delete => BulkEdit::Delete {
                detach: self.detach,
            },
        })
    }
}

pub(super) fn prepare(
    lease: &mut Lease,
    db: &OpenDatabase,
    options: RunOptions,
    cx: &mut Context<Shell>,
) {
    let Some(panel) = &mut lease.bulk else { return };
    if !matches!(panel.confirm, Some(BulkEdit::Delete { detach: true }))
        || !panel.source.current(db)
    {
        panel.impact = None;
        return;
    }
    if panel
        .impact
        .as_ref()
        .is_some_and(|preview| preview.revision == lease.stage.revision())
    {
        return;
    }
    panel.impact = Preview::start(
        db,
        &lease.stage,
        panel.targets.as_ref(),
        options,
        |lease| lease.bulk.as_mut()?.impact.as_mut(),
        cx,
    );
}

impl Shell {
    pub(in crate::shell) fn open_bulk(&mut self, all: bool, cx: &mut Context<Self>) {
        let Some(db) = self.route.workspace().active() else {
            return;
        };
        let id = db.id();
        if self.edits.busy(id) {
            return;
        }
        if self.edits.stage(id).is_none() {
            self.edit_warning(id, "Enter edit mode to make a bulk edit.", cx);
            return;
        }
        let mut targets = None;
        let mut reading = None;
        let source = Source {
            selection: db.selected_elements().clone(),
            filter: filter(db).cloned(),
            all,
        };
        if all {
            let Some(filter) = &source.filter else {
                self.edit_warning(id, "Choose a label and filter in Explore first.", cx);
                return;
            };
            let Some(session) = db.session() else {
                return;
            };
            let pending = Targets::from_filter(
                session,
                filter.clone(),
                RunOptions::for_profile(&self.default_guardrails()),
            );
            let cancel = pending.cancel_token();
            let request = cancel.clone();
            let wait = cx.background_spawn(async move { pending.wait() });
            let task = cx.spawn(async move |this, cx| {
                let result = wait.await;
                this.update(cx, |shell, cx| {
                    // Dropping or replacing the panel cancels its request, even
                    // when the session has already returned the old ids.
                    if request.is_cancelled() {
                        return;
                    }
                    shell.update_bulk(id, cx, |panel| {
                        panel.reading = None;
                        match result {
                            Ok(targets) if targets.count() > 0 => panel.targets = Some(targets),
                            Ok(_) => panel.error = Some(BulkError::NoElements.to_string()),
                            Err(e) => panel.error = Some(e.to_string()),
                        }
                    });
                })
                .ok();
            });
            reading = Some(Reading {
                cancel,
                _task: task,
            });
        } else if selection(db) {
            match Targets::from_selection(&source.selection) {
                Ok(held) => targets = Some(held),
                Err(e) => {
                    self.edit_warning(id, e.to_string(), cx);
                    return;
                }
            }
        } else if source.filter.is_none() {
            self.edit_warning(id, "Select a node or relationship to edit.", cx);
            return;
        }
        let panel = Panel {
            source,
            targets,
            reading,
            name: cx.new(|cx| TextInput::new(cx).placeholder("Property or label name")),
            value: cx.new(|cx| TextInput::new(cx).placeholder("Value")),
            kind: ParamKind::String,
            action: Action::Set,
            detach: false,
            error: None,
            confirm: None,
            impact: None,
            staged: None,
        };
        if let Some(lease) = self.edits.0.get_mut(&id) {
            lease.bulk = Some(panel);
            cx.notify();
        }
    }

    fn update_bulk(
        &mut self,
        id: DatabaseId,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut Panel),
    ) {
        if let Some(panel) = self
            .edits
            .0
            .get_mut(&id)
            .and_then(|lease| lease.bulk.as_mut())
        {
            update(panel);
            cx.notify();
        }
    }

    fn stage_bulk(&mut self, id: DatabaseId, confirm: bool, cx: &mut Context<Self>) {
        if self.edits.busy(id) {
            return;
        }
        let Some(db) = self.route.workspace().active().filter(|db| db.id() == id) else {
            return;
        };
        let Some(lease) = self.edits.0.get_mut(&id) else {
            return;
        };
        let Some(panel) = &mut lease.bulk else { return };
        let Some(targets) = &panel.targets else {
            return;
        };
        if !panel.source.current(db) || panel.staged.is_some() {
            return;
        }
        cx.notify();
        let edit = if confirm {
            if matches!(panel.confirm, Some(BulkEdit::Delete { detach: true }))
                && panel.impact.as_ref().is_none_or(|impact| {
                    impact.loading() || impact.revision != lease.stage.revision()
                })
            {
                return;
            }
            let Some(edit) = panel.confirm.take() else {
                return;
            };
            edit
        } else {
            match panel.proposal(cx) {
                Ok(edit) => edit,
                Err(error) => {
                    panel.error = Some(error);
                    return;
                }
            }
        };
        panel.error = None;
        match targets.stage(&mut lease.stage, &edit, confirm) {
            Ok(group) => panel.staged = Some((group, edit.title())),
            Err(BulkError::Confirm(_)) => panel.confirm = Some(edit),
            Err(error) => panel.error = Some(error.to_string()),
        }
    }

    fn close_bulk(&mut self, id: DatabaseId, remove: bool, cx: &mut Context<Self>) {
        if self.edits.busy(id) {
            return;
        }
        let Some(lease) = self.edits.0.get_mut(&id) else {
            return;
        };
        if let Some(panel) = lease.bulk.take()
            && remove
            && let Some((group, _)) = panel.staged
        {
            lease.stage.remove_group(group);
        }
        cx.notify();
    }
}

fn row() -> gpui::Div {
    div().flex().flex_wrap().items_center().gap(px(8.))
}

fn tagged(name: &'static str, button: Button) -> gpui::Div {
    div().debug_selector(move || name.into()).child(button)
}

pub(in crate::shell) fn control(shell: &Shell, cx: &mut Context<Shell>) -> Option<gpui::Div> {
    let db = shell.route.workspace().active()?;
    shell.edits.stage(db.id())?;
    if shell.edits.busy(db.id()) {
        return None;
    }
    if !selection(db) && filter(db).is_none() {
        return None;
    }
    Some(tagged(
        "bulk-open",
        Button::new("bulk-open", "Bulk edit…")
            .on_click(cx.listener(|shell, _, _, cx| shell.open_bulk(false, cx))),
    ))
}

pub(in crate::shell) fn panel(
    shell: &Shell,
    cx: &mut Context<Shell>,
) -> Option<gpui::Stateful<gpui::Div>> {
    let db = shell.route.workspace().active()?;
    let id = db.id();
    let lease = shell.edits.0.get(&id)?;
    if shell.edits.busy(id) {
        return None;
    }
    let panel = lease.bulk.as_ref()?;
    let theme = cx.theme().clone();
    let mut body = SMALL
        .apply(div())
        .id("bulk-panel")
        .debug_selector(|| "bulk-panel".into())
        .flex()
        .flex_col()
        .gap(px(6.))
        .px(px(16.))
        .py(px(8.))
        .max_h(gpui::relative(0.5))
        .overflow_y_scroll()
        .bg(theme.ground)
        .border_b_1()
        .border_color(theme.line);
    let close = |label: &'static str, cx: &mut Context<Shell>| {
        tagged(
            "bulk-cancel",
            Button::new("bulk-cancel", label).on_click(cx.listener(move |s, _, window, cx| {
                window.focus(&s.focus_handle, cx);
                s.close_bulk(id, false, cx);
            })),
        )
    };
    if let Some((group, summary)) = &panel.staged {
        let remaining = (0..lease.stage.len())
            .filter(|&i| lease.stage.group(i) == Some(*group))
            .count();
        if remaining == 0 {
            return None;
        }
        return Some(
            body.child(
                row()
                    .child(format!("{summary} · {remaining} staged"))
                    .child(tagged(
                        "bulk-remove-group",
                        Button::new("bulk-remove-group", "Remove group").on_click(cx.listener(
                            move |s, _, window, cx| {
                                window.focus(&s.focus_handle, cx);
                                s.close_bulk(id, true, cx);
                            },
                        )),
                    ))
                    .child(close("Done", cx)),
            ),
        );
    }
    if !panel.source.current(db) {
        return Some(
            body.child(
                row()
                    .child(
                        "The selection or filter changed. Reopen Bulk edit to use the new targets.",
                    )
                    .child(close("Cancel", cx)),
            ),
        );
    }
    let all = panel.source.all;
    let selected = if !all {
        panel.targets.as_ref().map_or(0, Targets::count)
    } else if selection(db) {
        panel.source.selection.len()
    } else {
        0
    };
    let mut scope = SegmentedControl::new("bulk-scope")
        .wrap()
        .option(Segment::new(format!("Selected ({selected})")).disabled(selected == 0))
        .selected(usize::from(all));
    if panel.source.filter.is_some() {
        let count = if all {
            panel.targets.as_ref().map(|targets| targets.count() as u64)
        } else {
            shell.explore_match_count(id, cx)
        };
        let label = count.map_or_else(
            || "All filtered".to_owned(),
            |n| format!("All filtered ({n})"),
        );
        scope = scope.option(Segment::new(label));
    }
    let mut head = row().child(scope.on_select(cx.listener(move |s, ix: &usize, _, cx| {
        let filtered = *ix == 1;
        if filtered != all {
            s.open_bulk(filtered, cx);
        }
    })));
    if let Some(targets) = &panel.targets {
        let nodes = targets.node_count();
        if nodes > 0 && nodes < targets.count() {
            head = head.child(format!(
                "Nodes {nodes} · Relationships {}",
                targets.count() - nodes
            ));
        }
        head = head.child(
            div()
                .debug_selector(|| "bulk-sample".into())
                .child(targets.sample(db.graph(db.tab()))),
        );
    } else if !all {
        head = head.child("Select an element or choose All filtered.");
    }
    body = body.child(head.child(close("Cancel", cx)));
    if panel.reading.is_some() {
        return Some(body.child("Reading all matching node ids…"));
    }
    if let Some(error) = &panel.error {
        body = body.child(div().text_color(theme.danger).child(error.clone()));
    }
    let Some(targets) = &panel.targets else {
        return Some(body);
    };
    let changes = match targets.count() {
        1 => "1 change".to_owned(),
        count => format!("{count} changes"),
    };
    if let Some(edit) = &panel.confirm {
        if let Some(impact) = &panel.impact {
            body = body.child(impact.row(false, cx));
        }
        let mut summary = edit.title();
        if let BulkEdit::SetProperty { key, value } = edit {
            let param = param_row(key, value);
            summary.push_str(&format!(" to {} ({})", param.text, param.kind.title()));
        }
        return Some(
            body.child(
                row()
                    .child(format!("{summary} · Stage {changes}?"))
                    .child(tagged(
                        "bulk-confirm",
                        Button::new("bulk-confirm", "Confirm and stage")
                            .disabled(panel.impact.as_ref().is_some_and(Preview::loading))
                            .kind(ButtonKind::Primary)
                            .on_click(cx.listener(move |s, _, _, cx| s.stage_bulk(id, true, cx))),
                    ))
                    .child(Button::new("bulk-back", "Back").on_click(
                        cx.listener(move |s, _, _, cx| s.update_bulk(id, cx, |p| p.confirm = None)),
                    )),
            ),
        );
    }
    let mut actions = SegmentedControl::new("bulk-action").wrap();
    for (ix, (action, title)) in ACTIONS.iter().enumerate() {
        let nodes_only = matches!(action, Action::AddLabel | Action::RemoveLabel);
        actions = actions.option(
            Segment::new(*title).disabled(nodes_only && targets.node_count() != targets.count()),
        );
        if *action == panel.action {
            actions = actions.selected(ix);
        }
    }
    body = body.child(actions.on_select(cx.listener(move |s, ix: &usize, _, cx| {
        s.update_bulk(id, cx, |p| {
            p.action = ACTIONS[*ix].0;
            p.error = None;
        })
    })));
    if panel.action == Action::Set {
        let mut types = SegmentedControl::new("bulk-kind").wrap();
        for (ix, kind) in KINDS.iter().enumerate() {
            types = types.option(Segment::new(kind.title()));
            if *kind == panel.kind {
                types = types.selected(ix);
            }
        }
        body =
            body.child(types.on_select(cx.listener(move |s, ix: &usize, _, cx| {
                s.update_bulk(id, cx, |p| p.kind = KINDS[*ix])
            })));
    }
    let fields = row()
        .when(panel.action != Action::Delete, |row| {
            row.child(
                div()
                    .w(px(170.))
                    .debug_selector(|| "bulk-name".into())
                    .child(panel.name.clone()),
            )
        })
        .when(panel.action == Action::Set, |row| {
            row.child(
                div()
                    .w(px(205.))
                    .debug_selector(|| "bulk-value".into())
                    .child(panel.value.clone()),
            )
        })
        .when(
            panel.action == Action::Delete && targets.node_count() > 0,
            |row| {
                row.child(
                    Switch::new("bulk-detach", panel.detach)
                        .label("Also delete incident relationships")
                        .on_change(cx.listener(move |s, on: &bool, _, cx| {
                            s.update_bulk(id, cx, |p| p.detach = *on)
                        })),
                )
            },
        )
        .child(tagged(
            "bulk-stage",
            Button::new("bulk-stage", format!("Stage {changes}"))
                .kind(ButtonKind::Primary)
                .on_click(cx.listener(move |s, _, _, cx| s.stage_bulk(id, false, cx))),
        ));
    Some(body.child(fields))
}
