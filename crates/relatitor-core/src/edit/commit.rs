//! One reviewed batch submitted to the writer's own thread. The first
//! failure ends the transaction. The stage stays available for correction.

use std::collections::BTreeMap;
use std::fmt;

use super::{Change, CompiledChange, ElementId, Stage, Target, TempId};
use crate::engine::EngineSession;
use crate::result::Value;
use crate::session::{
    CancelToken, DEFAULT_TIMEOUT, Namespace, Pending, RunOptions, Session, SessionError,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeResult {
    /// The database id affected by this change.
    pub id: i64,
    pub created: Option<TempId>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CommitFailure {
    /// Zero-based index in the reviewed stage. None for a batch failure
    /// before the first statement or at the final commit.
    pub index: Option<usize>,
    pub error: SessionError,
}

impl From<SessionError> for CommitFailure {
    fn from(error: SessionError) -> Self {
        Self { index: None, error }
    }
}

impl fmt::Display for CommitFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(index) = self.index {
            write!(f, "Change {}: ", index + 1)?;
        }
        self.error.fmt(f)
    }
}

impl std::error::Error for CommitFailure {}

type Outcome = Result<Vec<ChangeResult>, CommitFailure>;

pub struct Commit(Pending<Outcome>);

impl Commit {
    pub fn wait(self) -> Outcome {
        self.0.wait()?
    }

    pub fn try_take(&mut self) -> Option<Outcome> {
        self.0
            .try_take()
            .map(|result| result.unwrap_or_else(|err| Err(err.into())))
    }

    pub fn cancel(&self) {
        self.0.cancel();
    }
}

impl Stage {
    /// Commit a snapshot of this stage. Only an interactive editor can do
    /// this. Callers keep the reviewed stage unchanged while the commit
    /// runs and clear it on success. Options retain the statement timeout
    /// and follow the editor's safe mode. Graph edits always target data.
    pub fn commit(&self, session: &Session, checkpoint: bool, options: RunOptions) -> Commit {
        self.commit_reviewed(session, checkpoint, options, None)
    }

    /// Supply a report only after the user has explicitly acknowledged
    /// the ontology warnings on that exact stage. Constraints always block.
    pub fn commit_reviewed(
        &self,
        session: &Session,
        checkpoint: bool,
        options: RunOptions,
        acknowledged: Option<super::Validation>,
    ) -> Commit {
        self.commit_with_recovery(session, checkpoint, options, acknowledged, None)
    }

    /// Recheck a requested copy on the writer immediately before the
    /// optional checkpoint and transaction. A failed check keeps the stage.
    pub fn commit_with_recovery(
        &self,
        session: &Session,
        checkpoint: bool,
        mut options: RunOptions,
        acknowledged: Option<super::Validation>,
        recovery: Option<std::sync::Arc<super::recovery::RecoveryCopy>>,
    ) -> Commit {
        let draft = self.changes().cloned().collect();
        let revision = self.revision();
        let changes = self.checked_plan();
        let editing = session.is_editor();
        let checks = self.precommit_checks();
        options.namespace = Namespace::Data;
        options.safe_mode = None;
        options.timeout = Some(
            options
                .timeout
                .filter(|d| !d.is_zero())
                .unwrap_or(DEFAULT_TIMEOUT),
        );
        Commit(session.submit(move |engine, cancel| {
            if !editing {
                return Err(SessionError::Unsupported {
                    message: "Enter edit mode before committing changes.".into(),
                });
            }
            let changes = match changes {
                Ok(changes) => changes,
                Err(failure) => return Ok(Err(failure)),
            };
            for check in checks? {
                check.check(engine, cancel)?;
            }
            let report = super::validation::check(engine, draft, revision, &options, cancel)?;
            if let Some(problem) = report.problems().first()
                && (report.blocked()
                    || !acknowledged
                        .as_ref()
                        .is_some_and(|prior| report.acknowledged_by(prior)))
            {
                return Ok(Err(CommitFailure {
                    index: Some(problem.index),
                    error: invalid(&problem.description()),
                }));
            }
            if let Some(copy) = recovery {
                copy.check_before_commit(revision).map_err(invalid)?;
            }
            Ok(apply(engine, changes, checkpoint, &options, cancel))
        }))
    }

    fn precommit_checks(&self) -> Result<Vec<std::sync::Arc<dyn super::Precommit>>, SessionError> {
        let mut checks = Vec::new();
        for members in self.entries.chunk_by(|a, b| a.group_id() == b.group_id()) {
            let Some(group) = &members[0].group else {
                continue;
            };
            if group.policy.exclusive && members.len() != self.len() {
                return Err(invalid("Commit this group on its own."));
            }
            if let Some(check) = &group.policy.precommit {
                checks.push(check.clone());
            }
        }
        Ok(checks)
    }

    /// Node and relationship ids have distinct domains in Relate. Reject
    /// stale, duplicate, forward or wrongly typed references before opening
    /// the transaction, even when their eventual integer ids might coincide.
    fn checked_plan(&self) -> Result<Vec<CompiledChange>, CommitFailure> {
        let mut created = BTreeMap::new();
        for (index, change) in self.changes().enumerate() {
            let invalid_reference = || CommitFailure {
                index: Some(index),
                error: invalid("Use a temporary id only after creating that kind of element."),
            };
            let check = |target| match target {
                Target::Node(ElementId::Temporary(temp))
                | Target::Relationship(ElementId::Temporary(temp))
                    if created.get(&temp) != Some(&target) =>
                {
                    Err(invalid_reference())
                }
                _ => Ok(()),
            };
            let new = match change {
                Change::CreateNode { temporary, .. } => {
                    Some((*temporary, Target::Node(ElementId::Temporary(*temporary))))
                }
                Change::CreateRelationship {
                    temporary,
                    start,
                    end,
                    ..
                } => {
                    check(Target::Node(*start))?;
                    check(Target::Node(*end))?;
                    Some((
                        *temporary,
                        Target::Relationship(ElementId::Temporary(*temporary)),
                    ))
                }
                Change::SetProperty { target, .. } | Change::RemoveProperty { target, .. } => {
                    check(*target)?;
                    None
                }
                Change::AddLabel { id, .. }
                | Change::RemoveLabel { id, .. }
                | Change::DeleteNode { id, .. } => {
                    check(Target::Node(*id))?;
                    None
                }
                Change::DeleteRelationship { id } => {
                    check(Target::Relationship(*id))?;
                    None
                }
            };
            if let Some((temp, target)) = new
                && created.insert(temp, target).is_some()
            {
                return Err(invalid_reference());
            }
        }
        Ok(self.compile())
    }
}

fn apply(
    engine: &mut dyn EngineSession,
    changes: Vec<CompiledChange>,
    checkpoint: bool,
    options: &RunOptions,
    cancel: &CancelToken,
) -> Outcome {
    if changes.is_empty() {
        return Ok(Vec::new());
    }
    let mut ids = BTreeMap::new();
    let mut results = Vec::with_capacity(changes.len());
    let mut transaction = engine.begin_write(options, checkpoint, cancel)?;
    for (index, mut change) in changes.into_iter().enumerate() {
        let at = |error| CommitFailure {
            index: Some(index),
            error,
        };
        if cancel.is_cancelled() {
            return Err(at(SessionError::Cancelled));
        }
        for (name, temporary) in change.bindings {
            let Some(id) = ids.get(&temporary) else {
                return Err(at(invalid(
                    "A new element must be created before it is used.",
                )));
            };
            change.params.insert(name, Value::Integer(*id));
        }
        let result = transaction
            .run(&change.statement, &change.params)
            .map_err(at)?;
        let id = match result.rows.first().and_then(|row| row.first()) {
            Some(Value::Integer(id)) if result.total_rows == 1 => *id,
            _ => return Err(at(invalid("The target element was not found."))),
        };
        if let Some(temp) = change.creates {
            ids.insert(temp, id);
        }
        results.push(ChangeResult {
            id,
            created: change.creates,
        });
    }
    if cancel.is_cancelled() {
        return Err(SessionError::Cancelled.into());
    }
    transaction.commit()?;
    Ok(results)
}

fn invalid(message: &str) -> SessionError {
    SessionError::Unsupported {
        message: message.into(),
    }
}
