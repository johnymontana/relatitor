//! Review a backup separately from Commit. The engine may finish a clone
//! after cancellation, even after another attempt at the same revision.
use std::{path::PathBuf, sync::Arc};

use gpui::{AppContext as _, Context, InteractiveElement, actions};
use relatitor_core::edit::recovery::{RecoveryCopy, RecoveryPlan};

use super::{
    ActionEntry, ActionRegistry, ActionScope, DatabaseId, MapsTo, Op, RegistryError, Shell,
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
    let Some(lease) = shell.edits.0.get(&id).filter(|lease| {
        lease.review.open
            && !lease.review.busy
            && !lease.review.discarding
            && lease
                .review
                .summary
                .as_ref()
                .is_some_and(|summary| summary.counts.deletes > 0)
            && db.session().is_some_and(RecoveryPlan::supported)
    }) else {
        return this;
    };
    let this = match lease.review.backup {
        Backup::Optional | Backup::Failed(_) => this.on_action(
            cx.listener(|s, _: &ReviewBackup, w, cx| s.active_review(Op::ReviewBackup, w, cx)),
        ),
        Backup::Review(_) => this.on_action(
            cx.listener(|s, _: &CreateBackup, w, cx| s.active_review(Op::CreateBackup, w, cx)),
        ),
        Backup::Running { .. } => this.on_action(
            cx.listener(|s, _: &CancelBackup, w, cx| s.active_review(Op::CancelBackup, w, cx)),
        ),
        Backup::Verified(_) => this,
    };
    if matches!(lease.review.backup, Backup::Review(_) | Backup::Failed(_)) {
        this.on_action(
            cx.listener(|s, _: &SkipBackup, w, cx| s.active_review(Op::SkipBackup, w, cx)),
        )
    } else {
        this
    }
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

    pub(super) fn cancel(&mut self) {
        *self =
            Self::Failed("Cancelled. The copy may still finish. It will stay unverified.".into());
    }

    pub(super) fn start(&mut self, id: DatabaseId, revision: u64, cx: &mut Context<Shell>) {
        if !matches!(self, Self::Review(_)) {
            return;
        }
        let Self::Review(plan) = std::mem::take(self) else {
            unreachable!()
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
