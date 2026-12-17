//! One review belongs to the writer lease. Keep a submitted batch frozen
//! until its transaction ends, even if the user switches tabs or databases.

mod receipt;
mod view;
pub(in crate::shell) use view::panel;

use super::{EditModes, Lease, Shell, impact::Preview as Impact};
use crate::{
    icons::Icon,
    shell::{
        StatusMessage,
        registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError},
        tabs,
    },
    ui::{pill::PillTone, virtual_list::VirtualListState},
};
use gpui::{AppContext as _, ClipboardItem, Context, actions};
use relatitor_core::{
    ask::Draft,
    edit::{CommitFailure, Counts, GroupId, Stage},
    fleet::{clarification::Preview, references::RecordRef},
    graph::GraphModel,
    session::RunOptions,
    shell::{DatabaseId, DatabaseTab, OpenDatabase, ResultSlot},
};

actions!(
    edit,
    [
        Review,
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

pub(in crate::shell) fn on_actions<E: gpui::InteractiveElement>(
    this: E,
    cx: &mut Context<Shell>,
) -> E {
    this.on_action(cx.listener(|s, _: &Review, _, cx| s.active_review(Op::Open, cx)))
        .on_action(cx.listener(|s, _: &UndoChange, _, cx| s.active_review(Op::Undo, cx)))
        .on_action(cx.listener(|s, _: &RedoChange, _, cx| s.active_review(Op::Redo, cx)))
        .on_action(cx.listener(|s, _: &CopyScript, _, cx| s.active_review(Op::Copy, cx)))
        .on_action(cx.listener(|s, _: &DiscardChanges, _, cx| s.active_review(Op::Discard, cx)))
        .on_action(cx.listener(|s, _: &CommitChanges, _, cx| s.active_review(Op::Commit, cx)))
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
}

struct Summary {
    revision: u64,
    counts: Counts,
    rows: VirtualListState,
    checkpoint: bool,
    impact: Option<Impact>,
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

    pub(super) fn reveal_missing_field(&self, id: DatabaseId) {
        if let Some(problem) = self.selected_problem(id)
            && problem.missing_property.is_some()
            && let Some(lease) = self.0.get(&id)
            && lease.review.open
            && let Some(summary) = &lease.review.summary
        {
            summary.rows.scroll_to(problem.index);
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
        review.error = None;
    }
    review.discarding = false;
    review.summary = Some(Summary {
        revision,
        counts: stage.counts(),
        rows: VirtualListState::measured(stage.len()),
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
    Copy,
    Undo,
    Redo,
    Remove(usize),
    RemoveGroup(GroupId),
    Checkpoint(bool),
    Discard,
    Keep,
    ConfirmDiscard,
    Commit,
}

impl Shell {
    fn active_review(&mut self, op: Op, cx: &mut Context<Self>) {
        let Some(id) = self.route.workspace().active_id() else {
            return;
        };
        if let Some(stage) = self.edits.stage(id) {
            self.review_action(id, stage.revision(), op, cx);
        } else {
            self.edit_warning(id, "Enter edit mode to review staged changes.", cx);
        }
    }

    pub(in crate::shell) fn open_review(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        if let Some(lease) = self.edits.0.get_mut(&id) {
            lease.review.open = true;
            self.edits.reveal_missing_field(id);
            cx.notify();
        }
    }

    fn review_action(&mut self, id: DatabaseId, revision: u64, op: Op, cx: &mut Context<Self>) {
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
            Op::Open => self.open_review(id, cx),
            Op::Close => {
                review.open = false;
                review.discarding = false;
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
                lease.stage.redo();
            }
            Op::Remove(i) => {
                lease.stage.remove(i);
            }
            Op::RemoveGroup(group) => {
                lease.stage.remove_group(group);
            }
            Op::Checkpoint(on) => summary.checkpoint = on,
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
        let commit = lease
            .stage
            .commit_reviewed(session, checkpoint, options, approval);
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
                        lease.finish_stage();
                        lease.review.receipt = receipt;
                        s.keep_editing(id, cx);
                        s.refresh_committed(id, cx);
                        s.check_receipt_source(id, cx);
                        s.set_notice(
                            op,
                            Some(StatusMessage {
                                text: format!("Committed {} changes.", changes.len()).into(),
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
                            summary.rows = VirtualListState::measured(lease.stage.len());
                            summary.rows.scroll_to(index);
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
