//! One review belongs to the writer lease. Keep a submitted batch frozen
//! until its transaction ends, even if the user switches tabs or databases.

pub(in crate::shell) mod committed;
mod receipt;
pub(in crate::shell) mod recovery;
mod view;
use recovery::Backup;
pub(in crate::shell) use view::panel;

use super::{EditModes, Lease, Shell, impact::Preview as Impact};
use crate::{
    icons::Icon,
    shell::{
        StatusMessage,
        registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError},
        tabs,
    },
    ui::pill::PillTone,
};
use gpui::{
    AppContext as _, ClipboardItem, Context, FocusHandle, ListAlignment, ListOffset, ListState,
    Window, actions, px,
};
use relatitor_core::{
    ask::Draft,
    edit::{CommitFailure, Counts, GroupId, Stage, recovery::RecoveryPlan},
    fleet::{clarification::Preview, references::RecordRef},
    graph::GraphModel,
    session::RunOptions,
    shell::{DatabaseId, DatabaseTab, OpenDatabase, ResultSlot},
};

actions!(
    edit,
    [
        Review,
        ExpandReview,
        ReviewStatement,
        HideReview,
        UndoChange,
        RedoChange,
        CopyScript,
        DiscardChanges,
        CommitChanges
    ]
);

pub fn register_actions(registry: &mut ActionRegistry) -> Result<(), RegistryError> {
    use ActionScope::Database;
    use MapsTo::{AppOnly, Relate};
    registry.register(ActionEntry::new::<Review>(
        "edit.review",
        "Review staged changes",
        Database,
        AppOnly,
    ))?;
    registry.register(ActionEntry::new::<UndoChange>(
        "edit.undo",
        "Undo the last staged edit",
        Database,
        AppOnly,
    ))?;
    registry.register(ActionEntry::new::<RedoChange>(
        "edit.redo",
        "Redo the last staged edit",
        Database,
        AppOnly,
    ))?;
    registry.register(ActionEntry::new::<CopyScript>(
        "edit.copy_script",
        "Copy staged changes as a script",
        Database,
        AppOnly,
    ))?;
    registry.register(ActionEntry::new::<DiscardChanges>(
        "edit.discard",
        "Discard staged changes…",
        Database,
        AppOnly,
    ))?;
    registry.register(ActionEntry::new::<CommitChanges>(
        "edit.commit",
        "Commit reviewed changes",
        Database,
        Relate(".begin · .commit · .rollback · .checkpoint"),
    ))
}

pub fn register_list_actions(registry: &mut ActionRegistry) -> Result<(), RegistryError> {
    registry.register(ActionEntry::new::<ExpandReview>(
        "edit.expand_review",
        "Expand or restore staged review",
        ActionScope::Database,
        MapsTo::AppOnly,
    ))?;
    registry.register(
        ActionEntry::new::<ReviewStatement>(
            "edit.review_statement",
            "Show or hide the selected staged statement",
            ActionScope::Database,
            MapsTo::AppOnly,
        )
        .shortcut("enter", Some("StagedReview > VirtualList"), "Enter"),
    )?;
    registry.register(
        ActionEntry::new::<HideReview>(
            "edit.hide_review",
            "Hide staged review",
            ActionScope::Database,
            MapsTo::AppOnly,
        )
        .shortcut("escape", Some("StagedReview"), "Esc"),
    )
}

pub(in crate::shell) fn on_actions<E: gpui::InteractiveElement>(
    this: E,
    cx: &mut Context<Shell>,
) -> E {
    this.on_action(cx.listener(|s, _: &Review, w, cx| s.active_review(Op::Open, w, cx)))
        .on_action(cx.listener(|s, _: &ExpandReview, w, cx| s.active_review(Op::Resize, w, cx)))
        .on_action(cx.listener(|s, _: &HideReview, w, cx| s.active_review(Op::Close, w, cx)))
        .on_action(cx.listener(|s, _: &ReviewStatement, w, cx| {
            let Some(summary) = s
                .workspace()
                .active_id()
                .and_then(|id| s.edits.0.get(&id))
                .filter(|lease| lease.review.open && !lease.stage.is_empty())
                .and_then(|lease| lease.review.summary.as_ref())
            else {
                return;
            };
            // Retain Enter's normal activation on a button within a row.
            if summary.list_focus.contains_focused(w, cx) && !summary.list_focus.is_focused(w) {
                cx.propagate();
            } else {
                s.active_review(Op::Details(summary.cursor), w, cx);
            }
        }))
        .on_action(cx.listener(|s, _: &UndoChange, w, cx| s.active_review(Op::Undo, w, cx)))
        .on_action(cx.listener(|s, _: &RedoChange, w, cx| s.active_review(Op::Redo, w, cx)))
        .on_action(cx.listener(|s, _: &CopyScript, w, cx| s.active_review(Op::Copy, w, cx)))
        .on_action(cx.listener(|s, _: &DiscardChanges, w, cx| s.active_review(Op::Discard, w, cx)))
        .on_action(cx.listener(|s, _: &CommitChanges, w, cx| s.active_review(Op::Commit, w, cx)))
}

pub(in crate::shell) enum Proposal {
    Ask(Draft, RunOptions),
    Clarification {
        preview: Box<Preview>,
        source: Box<RecordRef>,
        owner: gpui::EntityId,
    },
}

#[derive(Default)]
pub(super) struct State {
    open: bool,
    pub(super) busy: bool,
    ask: bool,
    clarification: Option<(GroupId, Box<receipt::Evidence>)>,
    receipt: Option<Box<receipt::Receipt>>,
    error: Option<CommitFailure>,
    summary: Option<Summary>,
    discarding: bool,
    backup: Backup,
}

struct Summary {
    revision: u64,
    counts: Counts,
    rows: ListState,
    cursor: usize,
    expanded: Option<usize>,
    expanded_values: Option<usize>,
    large: bool,
    list_focus: FocusHandle,
    open_focus: FocusHandle,
    undo_focus: FocusHandle,
    backup_focus: FocusHandle,
    previous: Option<FocusHandle>,
    checkpoint: bool,
    impact: Option<Impact>,
}

const LARGE_HEIGHT: f32 = 380.;

impl Summary {
    /// Navigation only changes the review of this revision. GPUI anchors
    /// the viewport to a row index, including across changes of width.
    fn reveal(&mut self, index: usize) {
        self.cursor = index.min(self.rows.item_count().saturating_sub(1));
        self.rows.scroll_to(ListOffset {
            item_ix: self.cursor,
            offset_in_item: px(0.),
        });
    }

    fn page(&mut self, direction: f32) {
        // Leave one line of overlap for a wrapped parameter block taller
        // than the viewport.
        let height = self.rows.viewport_bounds().size.height;
        self.rows
            .scroll_by((height - px(20.)).max(px(1.)) * direction);
        self.follow_scroll();
    }

    fn follow_scroll(&mut self) {
        let top = self.rows.logical_scroll_top();
        self.cursor = top.item_ix.min(self.rows.item_count().saturating_sub(1));
    }
}

impl Lease {
    /// Keep revision and temporary id counters for the life of this writer.
    fn finish_stage(&mut self) {
        let mut stage = std::mem::take(&mut self.stage);
        stage.clear();
        *self = Self {
            stage,
            ..Self::default()
        };
    }
}

impl EditModes {
    pub(in crate::shell) fn busy(&self, id: DatabaseId) -> bool {
        self.0.get(&id).is_some_and(|lease| lease.review.busy)
    }

    fn can_commit(&self, id: DatabaseId) -> bool {
        if self.0.get(&id).is_some_and(|lease| {
            lease.review.backup.blocks_commit() && lease.stage.checkpoint_by_default()
        }) {
            return false;
        }
        if self
            .0
            .get(&id)
            .and_then(|lease| lease.review.summary.as_ref())
            .and_then(|summary| summary.impact.as_ref())
            .is_some_and(Impact::loading)
        {
            return false;
        }
        self.validation(id)
            .is_some_and(|v| !v.blocked() && (v.problems().is_empty() || self.approved(id)))
    }

    /// A fresh report positions an open list. Explicit issue navigation also
    /// opens the affected statement without taking focus from the button.
    pub(super) fn reveal_problem(&mut self, id: DatabaseId, expand: bool) {
        if let Some(index) = self.selected_problem(id).map(|p| p.index)
            && let Some(lease) = self.0.get_mut(&id)
            && (lease.review.open || expand)
            && let Some(summary) = &mut lease.review.summary
            && summary.revision == lease.stage.revision()
            && index < lease.stage.len()
        {
            if expand {
                lease.review.open = true;
                summary.expanded = Some(index);
            }
            summary.reveal(index);
        }
    }
}

pub(super) fn prepare(
    lease: &mut Lease,
    db: &OpenDatabase,
    options: RunOptions,
    cx: &mut Context<Shell>,
) {
    let stage = &lease.stage;
    let review = &mut lease.review;
    let revision = stage.revision();
    if review
        .summary
        .as_ref()
        .is_some_and(|s| s.revision == revision)
    {
        return;
    }
    if review.summary.is_some() {
        review.backup.invalidate();
        review.error = None;
    }
    review.discarding = false;
    // Measure a page on either side as well. Page Up after End otherwise
    // has no height information for the preceding rows in a fresh list.
    let rows = ListState::new(stage.len(), ListAlignment::Top, px(LARGE_HEIGHT));
    let id = db.id();
    rows.set_scroll_handler(cx.listener(move |_, _, window, cx| {
        // The list holds its mutable borrow during the wheel handler.
        cx.defer_in(window, move |s, _, cx| {
            if let Some(summary) = s
                .edits
                .0
                .get_mut(&id)
                .and_then(|lease| lease.review.summary.as_mut())
                .filter(|summary| summary.revision == revision)
            {
                summary.follow_scroll();
                cx.notify();
            }
        });
    }));
    review.summary = Some(Summary {
        revision,
        counts: stage.counts(),
        rows,
        cursor: 0,
        expanded: None,
        expanded_values: None,
        large: false,
        list_focus: cx.focus_handle(),
        open_focus: cx.focus_handle(),
        backup_focus: cx.focus_handle(),
        // Removing the pair replaces this revision and unmounts its button.
        undo_focus: review
            .summary
            .as_ref()
            .map_or_else(|| cx.focus_handle(), |s| s.undo_focus.clone()),
        previous: None,
        checkpoint: stage.checkpoint_by_default(),
        impact: Impact::start(
            db,
            stage,
            None,
            options,
            |lease| lease.review.summary.as_mut()?.impact.as_mut(),
            cx,
        ),
    });
}

#[derive(Clone, Copy)]
enum Op {
    Open,
    Close,
    Resize,
    Select(usize),
    Page(f32),
    Details(usize),
    Values(usize),
    Copy,
    Undo,
    Redo,
    Remove(usize),
    RemoveGroup(GroupId),
    Checkpoint(bool),
    ReviewBackup,
    CreateBackup,
    CancelBackup,
    SkipBackup,
    Discard,
    Keep,
    ConfirmDiscard,
    Commit,
}

impl Shell {
    fn active_review(&mut self, op: Op, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.route.workspace().active_id() else {
            return;
        };
        if let Some(stage) = self.edits.stage(id) {
            self.review_action(id, stage.revision(), op, window, cx);
        } else {
            self.edit_warning(id, "Enter edit mode to review staged changes.", cx);
        }
    }

    pub(in crate::shell) fn open_review(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        if let Some(lease) = self.edits.0.get_mut(&id) {
            lease.review.open = true;
            self.edits.reveal_problem(id, false);
            cx.notify();
        }
    }

    fn review_action(
        &mut self,
        id: DatabaseId,
        revision: u64,
        op: Op,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.route.workspace().active_id() != Some(id) {
            return;
        }
        let Some(lease) = self.edits.0.get_mut(&id) else {
            return;
        };
        if lease.stage.revision() != revision || lease.review.busy {
            return;
        }
        let review = &mut lease.review;
        let Some(summary) = review.summary.as_mut().filter(|s| s.revision == revision) else {
            return;
        };
        cx.notify();
        match op {
            Op::Open | Op::Resize if !lease.stage.is_empty() => {
                if !review.open {
                    summary.previous = window.focused(cx);
                }
                if matches!(op, Op::Resize) {
                    summary.large = !summary.large;
                    summary.reveal(summary.cursor);
                }
                window.focus(&summary.list_focus, cx);
                if !review.open {
                    self.open_review(id, cx);
                }
            }
            Op::Close if review.open => {
                window.focus(
                    summary
                        .previous
                        .take()
                        .as_ref()
                        .unwrap_or(&summary.open_focus),
                    cx,
                );
                summary.large = false;
                review.open = false;
                review.discarding = false;
            }
            Op::Select(index) | Op::Details(index) | Op::Values(index) => {
                if matches!(op, Op::Details(_)) {
                    summary.expanded = (summary.expanded != Some(index)).then_some(index);
                }
                if matches!(op, Op::Values(_)) {
                    summary.expanded_values =
                        (summary.expanded_values != Some(index)).then_some(index);
                }
                if matches!(op, Op::Select(_))
                    && let Some(bounds) = summary.rows.bounds_for_item(index)
                    && bounds.top() >= summary.rows.viewport_bounds().top()
                    && bounds.bottom() <= summary.rows.viewport_bounds().bottom()
                {
                    summary.cursor = index;
                } else {
                    summary.reveal(index);
                }
                window.focus(&summary.list_focus, cx);
            }
            Op::Page(direction) => {
                summary.page(direction);
                window.focus(&summary.list_focus, cx);
            }
            Op::Copy => {
                if !lease.stage.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(lease.stage.script()));
                }
            }
            Op::Undo => {
                lease.stage.undo();
            }
            Op::Redo => {
                if lease.stage.redo() && !matches!(review.backup, Backup::Optional) {
                    // The last Redo loses its tab stop. Undo survives this
                    // revision change, so the backup options remain reachable.
                    window.focus(&summary.undo_focus, cx);
                }
            }
            Op::Remove(i) => {
                lease.stage.remove(i);
            }
            Op::RemoveGroup(group) => {
                if lease.stage.remove_group(group) && lease.stage.is_empty() {
                    window.focus(&summary.undo_focus, cx);
                }
            }
            Op::Checkpoint(on) => summary.checkpoint = on,
            Op::ReviewBackup
                if review.open
                    && summary.counts.deletes > 0
                    && matches!(review.backup, Backup::Optional | Backup::Failed(_)) =>
            {
                let Some(session) = self
                    .route
                    .workspace()
                    .get(id)
                    .and_then(|db| db.session())
                    .filter(|s| RecoveryPlan::supported(s))
                else {
                    return;
                };
                review.backup = match RecoveryPlan::review(session, revision) {
                    Ok(plan) => Backup::Review(plan),
                    Err(reason) => Backup::Failed(reason),
                };
                window.focus(&summary.backup_focus, cx);
            }
            Op::CreateBackup if review.open && !review.discarding => {
                review.backup.start(id, revision, cx);
                window.focus(&summary.list_focus, cx);
            }
            Op::CancelBackup if matches!(review.backup, Backup::Running { .. }) => {
                review.backup.cancel();
                window.focus(&summary.backup_focus, cx);
            }
            Op::SkipBackup if matches!(review.backup, Backup::Review(_) | Backup::Failed(_)) => {
                review.backup = Backup::Optional;
                window.focus(&summary.backup_focus, cx);
            }
            Op::Discard => {
                review.open = true;
                review.discarding = true;
            }
            Op::Keep => review.discarding = false,
            Op::ConfirmDiscard if review.discarding => {
                lease.finish_stage();
                self.clear_reader_correction(id);
                self.keep_editing(id, cx);
            }
            Op::Commit if !review.open => self.open_review(id, cx),
            Op::Commit if !review.discarding && !lease.stage.is_empty() => {
                let checkpoint = summary.checkpoint;
                self.commit_review(id, checkpoint, cx);
                if self.edits.busy(id) {
                    // The Commit button and list are about to disappear.
                    window.focus(&self.focus_handle, cx);
                }
            }
            _ => {}
        }
    }

    /// Called only after a successful transition to the writer. A draft
    /// travels with that transition, never with whichever tab is now active.
    pub(super) fn resolve_write(
        &mut self,
        id: DatabaseId,
        proposal: Proposal,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.route.workspace().get(id).and_then(|db| db.session()) else {
            return;
        };
        let Some(lease) = self.edits.0.get_mut(&id) else {
            return;
        };
        if !lease.stage.is_empty()
            || lease.stage.can_undo()
            || lease.stage.can_redo()
            || lease.review.busy
        {
            self.edit_warning(
                id,
                "Finish the current stage before reviewing this proposal.",
                cx,
            );
            return;
        }
        lease.review.open = true;
        lease.review.ask = matches!(proposal, Proposal::Ask(..));
        lease.review.busy = true;
        let job = match proposal {
            Proposal::Ask(draft, options) => {
                let pending = Stage::from_ask(session, draft, options);
                cx.background_spawn(async move { (pending.wait(), None) })
            }
            Proposal::Clarification {
                preview,
                source,
                owner,
            } => {
                let pending = preview.stage(session);
                cx.background_spawn(async move {
                    let result = pending.wait().and_then(|stage| {
                        stage.map_err(|issue| relatitor_core::session::SessionError::Unsupported {
                            message: crate::shell::home::investigation::clarification::problem(
                                issue,
                            )
                            .into(),
                        })
                    });
                    let evidence = result.as_ref().ok().and_then(|stage| {
                        Some((
                            owner,
                            stage.group(0)?,
                            receipt::Evidence::new(&preview, *source)?,
                        ))
                    });
                    (result, evidence)
                })
            }
        };
        cx.spawn(async move |this, cx| {
            let (result, evidence) = job.await;
            this.update(cx, |s, cx| {
                let Some(lease) = s.edits.0.get_mut(&id) else {
                    return;
                };
                lease.review.busy = false;
                let owner = evidence.map(|(owner, group, evidence)| {
                    lease.review.clarification = Some((group, evidence));
                    owner
                });
                match result {
                    Ok(stage) => lease.stage = stage,
                    Err(error) => {
                        lease.review.ask = false;
                        lease.review.error = Some(error.into());
                    }
                }
                if let Some(owner) = owner {
                    s.clarification_staged(owner);
                }
                s.resume_quit(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn commit_review(&mut self, id: DatabaseId, checkpoint: bool, cx: &mut Context<Self>) {
        if !self.edits.can_commit(id) {
            return;
        }
        if self.query.get(id).is_some_and(|tab| tab.is_busy(cx)) {
            self.edit_warning(id, "Wait for Query to finish before committing.", cx);
            return;
        }
        let Some(session) = self.route.workspace().get(id).and_then(|db| db.session()) else {
            return;
        };
        let options = self.ask_guardrails(id).run_options();
        let approval = self.edits.approval(id);
        let Some(lease) = self.edits.0.get_mut(&id) else {
            return;
        };
        let backup = lease.review.backup.verified();
        let commit = lease.stage.commit_with_recovery(
            session,
            checkpoint,
            options,
            approval,
            backup.clone(),
        );
        lease.review.busy = true;
        lease.review.error = None;
        let op = self
            .begin_notice(id, cx)
            .expect("committing an open database");
        let job = cx.background_spawn(async move { commit.wait() });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |s, cx| {
                let Some(lease) = s.edits.0.get_mut(&id) else {
                    return;
                };
                match result {
                    Ok(changes) => {
                        let receipt = lease
                            .review
                            .clarification
                            .take()
                            .filter(|(group, _)| lease.stage.group(0) == Some(*group))
                            .and_then(|(_, evidence)| evidence.committed(&changes));
                        let count = changes.len();
                        let noun = if count == 1 { "change" } else { "changes" };
                        let summary = format!("Committed {count} {noun}");
                        let targets = receipt.is_none().then(|| {
                            let impact = lease
                                .review
                                .summary
                                .as_ref()
                                .and_then(|review| review.impact.as_ref())
                                .and_then(Impact::known);
                            lease.stage.committed_targets(&changes, impact)
                        });
                        lease.finish_stage();
                        lease.review.receipt = receipt;
                        if let Some(targets) = targets {
                            s.show_commit_receipt(id, summary.clone(), targets, backup, cx);
                        } else {
                            s.receipts.remove(&id);
                        }
                        s.keep_editing(id, cx);
                        s.refresh_committed(id, cx);
                        s.check_receipt_source(id, cx);
                        s.set_notice(
                            op,
                            Some(StatusMessage {
                                text: format!("{summary}.").into(),
                                icon: Icon::Check,
                                tone: PillTone::Confirmed,
                            }),
                            cx,
                        );
                    }
                    Err(error) => {
                        lease.review.busy = false;
                        if let (Some(index), Some(summary)) =
                            (error.index, lease.review.summary.as_mut())
                        {
                            summary.reveal(index);
                        }
                        if backup.is_some() {
                            lease.review.backup = Backup::Failed(
                                "Commit failed. Review a fresh backup before retrying.".into(),
                            );
                        }
                        lease.review.error = Some(error);
                    }
                }
                s.resume_quit(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn refresh_committed(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        // Do not silently rerun a user query, or replace the text they
        // are editing. Pinned results remain historical snapshots.
        if let Some(db) = self.route.workspace_mut().get_mut(id) {
            db.select(None);
            db.set_result(ResultSlot::Empty);
            let frame = db.explore().frame.clone();
            *db.explore_mut() = Default::default();
            db.explore_mut().frame = frame;
        }
        if let Some(tab) = self.query.get_mut(id) {
            for pin in &mut tab.history.pins {
                pin.before_commit = true;
            }
            tab.cleared_by_commit = true;
            tab.summary = None;
            tab.last_request = None;
            tab.views = Default::default();
        }
        self.inspector.drop_for(id);
        self.similar.drop_for(id);
        self.explore.drop_for(id);
        self.schema.drop_for(id);
        self.ask.drop_for(id);
        for tab in [
            DatabaseTab::Query,
            DatabaseTab::Overview,
            DatabaseTab::Explore,
            DatabaseTab::Ask,
        ] {
            self.set_graph(id, tab, GraphModel::new(), cx);
        }
        tabs::reload_overview(self, id, cx);
    }
}
#[cfg(test)]
impl EditModes {
    pub(in crate::shell) fn checkpoint_for_test(&self, id: DatabaseId) -> bool {
        self.0[&id].review.summary.as_ref().unwrap().checkpoint
    }
}
