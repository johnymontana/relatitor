//! An optional, independently reopenable copy of the committed data (#721).
//! A directory writer excludes other writers. Its worker and the revision
//! identify the review, and the file handle and Fleet stamps catch moves,
//! replacements and changes to the checkpoint or WAL while it is open.

use std::{path::Path, sync::Arc, thread::ThreadId};

use crate::{
    engine::{Engine, RelateEngine},
    fleet::{Kind, Stamp},
    operate::clone::{
        ClonePlan, CloneReport, StoreCounts, TargetForm, check_target, default_target,
        run_clone_with_stamp,
    },
    session::{Session, StoreForm},
};

const CHANGED: &str = "The database or staged changes changed. Review a new backup.";
const UNAVAILABLE: &str = "The backup changed or is unavailable.";

pub struct RecoveryPlan {
    plan: ClonePlan,
    original: Arc<same_file::Handle>,
    worker: ThreadId,
    revision: u64,
}

impl RecoveryPlan {
    /// A writer-held bundle cannot grant the second reader that clone needs.
    pub fn supported(session: &Session) -> bool {
        session.is_editor()
            && matches!(
                session.store().form,
                StoreForm::Directory | StoreForm::MarkdownVault
            )
    }

    /// Freeze the exact destination for review. Never silently substitute
    /// another name if it becomes occupied before creation.
    pub fn review(session: &Session, revision: u64) -> Result<Self, String> {
        if !Self::supported(session) {
            return Err("A backup in Edit mode needs a directory database.".into());
        }
        let source = session
            .store()
            .location
            .as_path()
            .ok_or(CHANGED)?
            .to_owned();
        let plan = ClonePlan {
            target: default_target(&source, TargetForm::Bundle),
            source,
            format: None,
        };
        if let Some(reason) = check_target(&plan).notice() {
            return Err(reason.into());
        }
        Ok(Self {
            plan,
            original: session.original_file().ok_or(CHANGED)?,
            worker: session.worker_id(),
            revision,
        })
    }

    pub fn destination(&self) -> &Path {
        &self.plan.target
    }

    fn source(&self) -> Result<Stamp, &'static str> {
        let path = &self.plan.source;
        if same_file::Handle::from_path(path).ok().as_ref() != Some(&*self.original) {
            return Err(CHANGED);
        }
        Ok(Stamp::read(path, Kind::Directory))
    }

    /// Blocking. A cancelled caller must ignore the result, since the
    /// embedded engine cannot interrupt the clone.
    pub fn create(self) -> Result<RecoveryCopy, String> {
        self.create_with(&RelateEngine)
    }

    pub(super) fn create_with(self, engine: &dyn Engine) -> Result<RecoveryCopy, String> {
        let source = self.source()?;
        let (report, target) =
            run_clone_with_stamp(engine, &self.plan, |path| Stamp::read(path, Kind::Bundle))
                .map_err(|e| e.to_string())?;
        let counts = verified_counts(report)?;
        if self.source()? != source {
            return Err(CHANGED.into());
        }
        if target.file_id.is_none() {
            return Err(UNAVAILABLE.into());
        }
        let copy = RecoveryCopy {
            review: self,
            source,
            target,
            counts,
        };
        copy.check_backup()?;
        Ok(copy)
    }
}

fn verified_counts(report: CloneReport) -> Result<StoreCounts, String> {
    if !report.matches() {
        return Err(format!(
            "Counts differ. Source has {}. Copy has {}.",
            report.source, report.target
        ));
    }
    Ok(report.target)
}

pub struct RecoveryCopy {
    review: RecoveryPlan,
    source: Stamp,
    target: Stamp,
    counts: StoreCounts,
}

impl RecoveryCopy {
    pub fn path(&self) -> &Path {
        self.review.destination()
    }

    pub fn counts(&self) -> StoreCounts {
        self.counts
    }

    /// The source will have changed by the time the receipt is used.
    pub fn check_backup(&self) -> Result<(), &'static str> {
        if Stamp::read(self.path(), Kind::Bundle) != self.target {
            return Err(UNAVAILABLE);
        }
        Ok(())
    }

    pub(super) fn check_before_commit(&self, revision: u64) -> Result<(), &'static str> {
        if std::thread::current().id() != self.review.worker
            || revision != self.review.revision
            || self.review.source()? != self.source
        {
            return Err(CHANGED);
        }
        self.check_backup()
    }
}

#[test]
fn recovery_copy_requires_both_counts_to_match() {
    let source = StoreCounts {
        nodes: 5,
        relationships: 7,
    };
    for target in [
        StoreCounts { nodes: 4, ..source },
        StoreCounts {
            relationships: 6,
            ..source
        },
    ] {
        assert!(
            verified_counts(CloneReport {
                source,
                target,
                elapsed: Default::default()
            })
            .is_err()
        );
    }
}
