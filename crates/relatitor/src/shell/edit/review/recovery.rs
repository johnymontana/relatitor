//! Review a backup separately from Commit. The engine may finish a clone
//! after cancellation, even after another attempt at the same revision.
use std::{path::PathBuf, sync::Arc};

use super::{Summary, view::row};
use crate::{theme::ActiveTheme, ui::button::Button};
use gpui::{
    AppContext as _, Context, Div, FocusHandle, InteractiveElement, actions, div, prelude::*, px,
};
use relatitor_core::edit::recovery::{RecoveryCopy, RecoveryPlan};

use super::{
    ActionEntry, ActionRegistry, ActionScope, DatabaseId, Lease, MapsTo, Op, OpenDatabase,
    RegistryError, Shell,
};

actions!(
    edit,
    [
        ReviewBackup,
        CreateBackup,
        CancelBackup,
        SkipBackup,
        OpenBackup
    ]
);

pub fn register_actions(registry: &mut ActionRegistry) -> Result<(), RegistryError> {
    use ActionScope::Database;
    use MapsTo::{AppOnly, Relate};
    registry.register(ActionEntry::new::<ReviewBackup>(
        "edit.review_backup",
        "Review backup destination",
        Database,
        AppOnly,
    ))?;
    registry.register(ActionEntry::new::<CreateBackup>(
        "edit.create_backup",
        "Create verified backup",
        Database,
        Relate("relate clone"),
    ))?;
    registry.register(ActionEntry::new::<CancelBackup>(
        "edit.cancel_backup",
        "Cancel backup request",
        Database,
        AppOnly,
    ))?;
    registry.register(ActionEntry::new::<SkipBackup>(
        "edit.skip_backup",
        "Continue review without a backup",
        Database,
        AppOnly,
    ))?;
    registry.register(ActionEntry::new::<OpenBackup>(
        "edit.open_backup",
        "Open backup from the commit receipt",
        Database,
        Relate("OpenMode::ReadOnly"),
    ))
}

pub(in crate::shell) fn on_actions<E: InteractiveElement>(
    this: E,
    shell: &Shell,
    cx: &mut Context<Shell>,
) -> E {
    let Some(db) = shell.workspace().active() else {
        return this;
    };
    let id = db.id();
    if shell
        .commit_receipt(id)
        .is_some_and(|receipt| receipt.backup.is_some())
    {
        return this.on_action(cx.listener(move |s, _: &OpenBackup, _, cx| s.open_backup(id, cx)));
    }
    let Some(lease) = shell.edits.0.get(&id) else {
        return this;
    };
    let revision = lease.stage.revision();
    lease.backup_actions(db).iter().fold(this, |this, &action| {
        let op = Op::Backup(action);
        match action {
            BackupAction::Review => {
                this.on_action(cx.listener(move |s, _: &ReviewBackup, w, cx| {
                    s.review_action(id, revision, op, w, cx)
                }))
            }
            BackupAction::Create => {
                this.on_action(cx.listener(move |s, _: &CreateBackup, w, cx| {
                    s.review_action(id, revision, op, w, cx)
                }))
            }
            BackupAction::Cancel => {
                this.on_action(cx.listener(move |s, _: &CancelBackup, w, cx| {
                    s.review_action(id, revision, op, w, cx)
                }))
            }
            BackupAction::Skip => this.on_action(cx.listener(move |s, _: &SkipBackup, w, cx| {
                s.review_action(id, revision, op, w, cx)
            })),
        }
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum BackupAction {
    Review,
    Create,
    Cancel,
    Skip,
}

impl Lease {
    /// Buttons, palette handlers and dispatch use the same transition table.
    pub(super) fn backup_actions(&self, db: &OpenDatabase) -> &'static [BackupAction] {
        use BackupAction::*;
        let review = &self.review;
        if !review.open
            || review.busy()
            || review.discarding
            || !review
                .summary
                .as_ref()
                .is_some_and(|s| s.revision == self.stage.revision() && s.counts.deletes > 0)
            || !db.session().is_some_and(RecoveryPlan::supported)
        {
            return &[];
        }
        match review.backup {
            Backup::Optional => &[Review],
            Backup::Failed(_) => &[Review, Skip],
            Backup::Review(_) => &[Create, Skip],
            Backup::Running { .. } => &[Cancel],
            Backup::Verified(_) => &[],
        }
    }

    pub(super) fn backup_action(
        &mut self,
        db: &OpenDatabase,
        action: BackupAction,
        cx: &mut Context<Shell>,
    ) -> Option<&FocusHandle> {
        if !self.backup_actions(db).contains(&action) {
            return None;
        }
        let summary = self.review.summary.as_ref()?;
        let backup = &mut self.review.backup;
        match action {
            BackupAction::Review => {
                *backup = match RecoveryPlan::review(db.session()?, summary.revision) {
                    Ok(plan) => Backup::Review(plan),
                    Err(reason) => Backup::Failed(reason),
                };
            }
            BackupAction::Create => {
                return backup
                    .start(db.id(), summary.revision, cx)
                    .then_some(&summary.list_focus);
            }
            BackupAction::Cancel => backup.cancel(),
            BackupAction::Skip => *backup = Backup::Optional,
        }
        Some(&summary.backup_focus)
    }
}

pub(super) fn options(
    db: &OpenDatabase,
    lease: &Lease,
    summary: &Summary,
    cx: &Context<Shell>,
) -> Div {
    let id = db.id();
    let revision = summary.revision;
    let review = &lease.review;
    let theme = cx.theme();
    let explanation = "A checkpoint saves committed data in this database. A backup makes a separate copy you can reopen.";
    let mut options = row().child(div().w_full().whitespace_normal().child(explanation));
    if !db.session().is_some_and(RecoveryPlan::supported) {
        let reason = "Edit locks this .rl file. Copy as script keeps the changes staged. Save the script before discarding, then leave Edit, use Operate → Back up and convert and recheck IDs before restaging.";
        options = options.child(
            div()
                .id("backup-locked")
                .debug_selector(|| "backup-locked".into())
                .role(gpui::Role::Status)
                .aria_label(reason)
                .w_full()
                .whitespace_normal()
                .text_color(theme.warn)
                .child(reason),
        );
    } else {
        for &action in lease.backup_actions(db) {
            let (name, label) = match action {
                BackupAction::Review => ("backup-review", "Review backup…"),
                BackupAction::Create => ("backup-create", "Create verified backup"),
                BackupAction::Cancel => ("backup-cancel", "Cancel request"),
                BackupAction::Skip => ("backup-skip", "Continue without backup"),
            };
            let mut button = Button::new(name, label);
            if matches!(action, BackupAction::Review | BackupAction::Create) {
                button = button.track_focus(&summary.backup_focus);
            }
            options = options.child(div().debug_selector(move || name.into()).child(
                button.on_click(cx.listener(move |s, _, window, cx| {
                    s.review_action(id, revision, Op::Backup(action), window, cx)
                })),
            ));
        }
        let status = match &review.backup {
            Backup::Optional => None,
            Backup::Failed(reason) => Some(("backup-failed", reason.clone(), theme.danger)),
            Backup::Review(plan) => Some((
                "backup-path",
                format!("New file · {}", plan.destination().display()),
                theme.text,
            )),
            Backup::Running { path, .. } => Some((
                "backup-running",
                format!(
                    "Copying and checking counts · {} · Cancellation cannot stop the copy.",
                    path.display()
                ),
                theme.text,
            )),
            Backup::Verified(copy) => Some((
                "backup-verified",
                format!(
                    "Counts verified · {} · {}",
                    copy.counts(),
                    copy.path().display()
                ),
                theme.ok,
            )),
        };
        if let Some((name, text, color)) = status {
            options = options.child(
                div()
                    .id("recovery-status")
                    .debug_selector(move || name.into())
                    .role(gpui::Role::Status)
                    .aria_label(text.clone())
                    .max_h(px(60.))
                    .overflow_y_scroll()
                    .w_full()
                    .whitespace_normal()
                    .text_color(color)
                    .child(text),
            );
        }
    }
    options
}

#[derive(Default)]
pub(super) enum Backup {
    #[default]
    Optional,
    Review(RecoveryPlan),
    Running {
        path: PathBuf,
        attempt: Arc<()>,
    },
    Failed(String),
    Verified(Arc<RecoveryCopy>),
}

impl Backup {
    pub(super) fn blocks_commit(&self) -> bool {
        !matches!(self, Self::Optional | Self::Verified(_))
    }

    pub(super) fn verified(&self) -> Option<Arc<RecoveryCopy>> {
        match self {
            Self::Verified(copy) => Some(copy.clone()),
            _ => None,
        }
    }

    /// Keep the request across undo/redo, but never carry over permission
    /// to commit based on a different stage.
    pub(super) fn invalidate(&mut self) {
        if !matches!(self, Self::Optional) {
            *self = Self::Failed("The stage changed. Review a new backup.".into());
        }
    }

    pub(super) fn commit_failed(&mut self) {
        if matches!(self, Self::Verified(_)) {
            *self = Self::Failed("Commit failed. Review a fresh backup before retrying.".into());
        }
    }

    fn cancel(&mut self) {
        *self =
            Self::Failed("Cancelled. The copy may still finish. It will stay unverified.".into());
    }

    fn start(&mut self, id: DatabaseId, revision: u64, cx: &mut Context<Shell>) -> bool {
        let plan = match std::mem::take(self) {
            Self::Review(plan) => plan,
            other => {
                *self = other;
                return false;
            }
        };
        let attempt = Arc::new(());
        *self = Self::Running {
            path: plan.destination().to_owned(),
            attempt: attempt.clone(),
        };
        let job = cx.background_spawn(async move { plan.create() });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |s, cx| {
                if let Some(lease) = s.edits.0.get_mut(&id)
                    && lease.stage.revision() == revision
                    && lease.review.backup.finish(&attempt, result)
                {
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        true
    }

    fn finish(&mut self, token: &Arc<()>, result: Result<RecoveryCopy, String>) -> bool {
        if !matches!(self, Self::Running { attempt, .. } if Arc::ptr_eq(attempt, token)) {
            return false;
        }
        *self = match result {
            Ok(copy) => Self::Verified(Arc::new(copy)),
            Err(reason) => Self::Failed(format!("Backup unverified · {reason}")),
        };
        true
    }
}

#[test]
fn recovery_copy_cancellation_rejects_late_completion_and_io_errors_block_commit() {
    let running = |attempt: &Arc<()>| Backup::Running {
        attempt: attempt.clone(),
        path: "example.rl".into(),
    };
    let cancelled = Arc::new(());
    let mut request = running(&cancelled);
    request.cancel();
    assert!(!request.finish(&cancelled, Err("late".into())));
    assert!(request.blocks_commit());
    for reason in ["Permission denied", "No space left on device"] {
        let current = Arc::new(());
        request = running(&current);
        assert!(request.blocks_commit());
        assert!(!request.finish(&cancelled, Err("late".into())));
        assert!(request.finish(&current, Err(reason.into())));
        assert!(request.blocks_commit() && request.verified().is_none());
        assert!(matches!(&request, Backup::Failed(text) if text.contains(reason)));
    }
}
