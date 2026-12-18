//! A fleet operation has a read-only preview and a separate confirmation.
//! Each entry owns what was shown to the user. Consume one entry at a time
//! so that there is never a second edit lease in the batch (ADR-0039).
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::{
    Row, Status,
    discover::{Kind, Stamp, is_settings},
    writers::Writers,
};
use crate::{
    engine::RelateEngine,
    ontology::{self, Document, Review},
    operate::clone::{
        ClonePlan, TargetForm, check_target, default_backup_name, next_free_name, run_clone,
    },
    session::{Location, RunOptions, Session, StoreForm},
    settings::{SettingsStore, StoreIdentity},
};
use chrono::Local;

pub enum Action {
    Backup(PathBuf),
    Checkpoint,
    /// Save the reviewed document only. Applying its constraints is a
    /// distinct change to the graph type.
    Ontology(Box<Document>),
}

#[derive(Default)]
pub struct InUse {
    pub open: Vec<PathBuf>,
    pub served: Vec<PathBuf>,
}

enum Operation {
    Clone(ClonePlan),
    Checkpoint,
    Set(Box<Review>),
}

pub struct Entry {
    path: PathBuf,
    task: Result<(Stamp, Operation), String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Completed(String),
    Skipped(String),
    Failed(String),
}

fn under_review(
    path: &Path,
    settings: &SettingsStore,
    busy: &InUse,
    write: bool,
) -> Result<Stamp, String> {
    if !path.is_absolute()
        || path.canonicalize().ok().as_deref() != Some(path)
        || is_settings(path, Some(&settings.store_path()))
    {
        return Err("The original path is unavailable or belongs to settings.".into());
    }
    let same = |p: &PathBuf| p == path || same_file::is_same_file(p, path).unwrap_or(false);
    if busy.served.iter().any(same) {
        return Err("Served by this app. Stop serving first.".into());
    }
    if write && busy.open.iter().any(same) {
        return Err("Open in a workspace. Close it before a fleet write.".into());
    }
    if Writers::read()
        .active(path, path.is_file())
        .map_err(|e| format!("Cannot check the writer lease. {e}"))?
    {
        return Err("Locked by a writer.".into());
    }
    let facts = crate::engine::store_metadata(path).map_err(|e| e.to_string())?;
    if facts.store.form == StoreForm::MarkdownVault
        || (path.is_dir() && facts.store.snapshot_format.is_none())
    {
        return Err("Vaults and folders without a checkpoint are excluded.".into());
    }
    Stamp::read(
        path,
        if path.is_file() {
            Kind::Bundle
        } else {
            Kind::Directory
        },
    )
    .map_err(|err| err.to_string())
}

/// Blocking. Run the entire preview off the UI thread. Never add newly
/// discovered targets, even when the watcher refreshes during preview.
pub fn preview(rows: &[Row], action: Action, settings: &SettingsStore, busy: &InUse) -> Vec<Entry> {
    let at = Local::now();
    let mut taken = BTreeSet::new();
    let mut seen = BTreeSet::<PathBuf>::new();
    let mut plan = |row: &Row| -> Result<(Stamp, Operation), String> {
        let path = &row.path;
        if !seen.insert(path.clone()) {
            return Err("Duplicate selection.".into());
        }
        if path.is_file()
            && seen.iter().any(|previous| {
                previous != path && same_file::is_same_file(previous, path).unwrap_or(false)
            })
        {
            return Err("Another selected path refers to this same database.".into());
        }
        match row.status {
            Status::Served { .. } => return Err("Served. Stop serving first.".into()),
            Status::WriterActive => return Err("Locked by a writer.".into()),
            Status::UnbootstrappedVault => {
                return Err("An unbootstrapped vault cannot be changed.".into());
            }
            Status::Unknown => return Err("Writer state is unavailable.".into()),
            Status::Idle => {}
        }
        let stamp = under_review(path, settings, busy, !matches!(action, Action::Backup(_)))?;
        let operation = match &action {
            Action::Backup(folder) => {
                let dir = folder
                    .canonicalize()
                    .map_err(|e| format!("Backup folder unavailable. {e}"))?;
                if rows.iter().any(|r| dir.starts_with(&r.path)) {
                    return Err("Choose a backup folder outside all selected stores.".into());
                }
                // Two selected stores can have exactly the same basename.
                let name = default_backup_name(path, TargetForm::of(path), at);
                let target = (1..=rows.len())
                    .map(|n| {
                        let name = if n == 1 {
                            name.clone()
                        } else {
                            format!("{n}-{name}")
                        };
                        next_free_name(&dir, &name)
                    })
                    .find(|p| taken.insert(p.clone()))
                    .ok_or("Could not reserve a unique backup path.")?;
                let copy = ClonePlan {
                    source: path.clone(),
                    target,
                    format: None,
                };
                if let Some(reason) = check_target(&copy).notice() {
                    return Err(reason.to_owned());
                }
                Operation::Clone(copy)
            }
            Action::Checkpoint => Operation::Checkpoint,
            Action::Ontology(doc) => {
                let session = Session::open_snapshot(&RelateEngine, &Location::path(path))
                    .map_err(|e| e.to_string())?;
                let prior = ontology::get(&session, RunOptions::background())
                    .wait()
                    .map_err(|e| e.to_string())?;
                let review =
                    Review::new(prior.as_deref(), doc.as_ref().clone()).map_err(|issues| {
                        issues
                            .into_iter()
                            .map(|i| i.message)
                            .collect::<Vec<_>>()
                            .join(" ")
                    })?;
                if review.changes().is_empty() {
                    return Err("Already has this ontology.".into());
                }
                Operation::Set(Box::new(review))
            }
        };
        Ok((stamp, operation))
    };
    rows.iter()
        .map(|row| Entry {
            path: row.path.clone(),
            task: plan(row),
        })
        .collect()
}

impl Entry {
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn skip_reason(&self) -> Option<&str> {
        self.task.as_ref().err().map(String::as_str)
    }
    pub fn destination(&self) -> Option<&Path> {
        match &self.task {
            Ok((_, Operation::Clone(plan))) => Some(&plan.target),
            _ => None,
        }
    }
    pub fn review(&self) -> Option<&Review> {
        match &self.task {
            Ok((_, Operation::Set(review))) => Some(review),
            _ => None,
        }
    }

    /// Re-read the app's open/served inventory before each call. Verify
    /// identity and disk state before taking any writer lease. Never change
    /// the approved backup name, even if it is now occupied.
    pub fn confirm(self, settings: &SettingsStore, busy: &InUse) -> Outcome {
        let (stamp, task) = match self.task {
            Ok(value) => value,
            Err(reason) => return Outcome::Skipped(reason),
        };
        let path = &self.path;
        let current = match under_review(path, settings, busy, !matches!(task, Operation::Clone(_)))
        {
            Ok(s) => s,
            Err(reason) => return Outcome::Skipped(reason),
        };
        if current != stamp {
            return Outcome::Skipped("The database changed since review. Preview it again.".into());
        }
        let result = match task {
            Operation::Clone(plan) => {
                if plan
                    .target
                    .parent()
                    .is_none_or(|dir| dir.canonicalize().ok().as_deref() != Some(dir))
                {
                    return Outcome::Skipped("The backup folder changed since review.".into());
                }
                run_clone(&RelateEngine, &plan)
                    .map_err(|e| e.to_string())
                    .and_then(|copy| {
                        if copy.matches() {
                            Ok(format!(
                                "Counts match · {} nodes · {} relationships · {}",
                                copy.target.nodes,
                                copy.target.relationships,
                                plan.target.display()
                            ))
                        } else {
                            Err(format!("Counts differ. Inspect {}.", plan.target.display()))
                        }
                    })
            }
            Operation::Checkpoint => checkpoint(path),
            Operation::Set(review) => review
                .confirm(
                    &StoreIdentity::from_path(path, None),
                    settings,
                    RunOptions::background(),
                )
                .map(|_| "Ontology saved.".to_owned())
                .map_err(|e| e.to_string()),
        };
        match result {
            Ok(detail) => Outcome::Completed(detail),
            Err(error) => Outcome::Failed(error),
        }
    }
}

fn checkpoint(path: &Path) -> Result<String, String> {
    let session = Session::open_writer(&RelateEngine, &Location::path(path), true)
        .map_err(|e| e.to_string())?;
    session
        .submit(|engine, _| engine.checkpoint_now())
        .wait()
        .map_err(|e| e.to_string())?;
    Ok("Checkpoint complete.".into())
}
