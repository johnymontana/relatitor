//! A Fleet review is an explicit, local checkpoint observation (#704).
//! Discovery can compare its existing cold facts without opening a store.
//! Numeric IDs describe membership in a snapshot, never record identity.

use std::{path::Path, time::SystemTime};

use serde::{Deserialize, Serialize};

use super::{
    Row, Status,
    read::{self, Event, Reads},
};
use crate::{
    result::{Node, Value},
    session::{CancelToken, Params, RunOptions, Session, SessionError, StoreForm},
    store::FileId,
};

/// One extra row distinguishes an exact set from an incomplete sample.
const NODE_IDS: &str = "MATCH (n) RETURN id(n) LIMIT 1025";
const NEW_IDS: &str = "MATCH (n) WHERE NOT (id(n) IN $known) RETURN n LIMIT 21";
const MAX_IDS: usize = 1024;
const MAX_ADDITIONS: usize = 20;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Baseline {
    file: FileId,
    stamp: u64,
    lsn: u64,
    commit: u64,
    at: SystemTime,
    /// No names, labels, text, property values or event data in settings.
    ids: Option<Vec<i64>>,
}

impl Baseline {
    pub fn at(&self) -> SystemTime {
        self.at
    }

    pub fn has_ids(&self) -> bool {
        self.ids.is_some()
    }
}

/// These describe the observed checkpoint, not edits or agent activity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    New,
    Unchanged,
    Changed,
    Uncertain(&'static str),
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            Self::New => "New",
            Self::Unchanged => "Unchanged",
            Self::Changed => "Changed",
            Self::Uncertain(_) => "Uncertain",
        }
    }

    pub fn explanation(self) -> &'static str {
        match self {
            Self::New => "No review saved for this path.",
            Self::Changed => "The checkpoint advanced.",
            Self::Unchanged => "The observed checkpoint matches.",
            Self::Uncertain(reason) => reason,
        }
    }
}

fn facts(row: &Row) -> Option<(FileId, u64, u64)> {
    let metadata = row.metadata.as_ref()?;
    if row.status != Status::Idle
        || row.cached_while_locked
        || !matches!(row.form, StoreForm::Bundle | StoreForm::Directory)
    {
        return None;
    }
    Some((
        row.context.file_id()?,
        metadata.checkpoint_lsn?,
        metadata.commit_ts?,
    ))
}

pub fn can_mark(row: &Row) -> bool {
    facts(row).is_some()
}

pub fn state(row: &Row, previous: Option<&Baseline>, now: SystemTime) -> State {
    let Some((file, lsn, commit)) = facts(row) else {
        return State::Uncertain("Need an idle database with a readable checkpoint.");
    };
    let Some(old) = previous else {
        return State::New;
    };
    if old.file != file || row.context.review_interrupted(old.at) {
        State::Uncertain("The file changed or returned. Review this database again.")
    } else if now < old.at || lsn < old.lsn || commit < old.commit {
        State::Uncertain("The clock or checkpoint moved backwards.")
    } else if lsn > old.lsn || commit > old.commit {
        State::Changed
    } else if old.stamp != row.context.observation_stamp() || row.context.writer_after(old.at) {
        State::Uncertain("The file or writer changed without a newer checkpoint.")
    } else {
        State::Unchanged
    }
}

const STALE: &str = "The selected checkpoint changed or is unavailable. Refresh the preview.";

/// Check the reviewed checkpoint either side of the read. The Fleet worker
/// additionally verifies the retained file handle and excludes settings.
fn checked<T: Send + 'static>(
    row: &Row,
    settings: Option<&Path>,
    stop: &CancelToken,
    read: impl Fn(&Session, &CancelToken) -> Result<T, SessionError> + Send + Sync + 'static,
) -> Result<T, String> {
    let verify = || {
        let fresh = row
            .observe(settings.map(Path::to_owned))
            .map_err(|_| STALE)?;
        fresh.same_observation(row).then_some(()).ok_or(STALE)
    };
    verify()?;
    let jobs = Reads::reviewed_jobs(std::slice::from_ref(row), settings, move |_, s, stop| {
        read(s, stop)
    })
    .map_err(|e| e.to_string())?;
    while let Some(event) = jobs.wait(stop).map_err(|e| e.to_string())? {
        if let Event::Done(_, result) = event {
            let value = result.map_err(|e| e.to_string())?;
            verify()?;
            return Ok(value);
        }
    }
    Err(STALE.into())
}

/// Blocking. Save only a complete ID set. A larger store still gets a
/// checkpoint marker, but the user cannot infer additions from a sample.
pub fn mark(row: &Row, settings: Option<&Path>, stop: &CancelToken) -> Result<Baseline, String> {
    let (file, lsn, commit) = facts(row).ok_or(STALE)?;
    let ids = checked(row, settings, stop, |session, stop| {
        let result = read::wait(
            session.run(NODE_IDS, Params::new(), RunOptions::background()),
            stop,
        )?;
        if result.truncated || result.rows.len() > MAX_IDS {
            return Ok(None);
        }
        Ok(result
            .rows
            .iter()
            .map(|values| match values.as_slice() {
                [Value::Integer(id)] => Some(*id),
                _ => None,
            })
            .collect())
    })?;
    Ok(Baseline {
        file,
        stamp: row.context.observation_stamp(),
        lsn,
        commit,
        at: SystemTime::now(),
        ids,
    })
}

/// The evidence is taken directly from one verified read. Never link a
/// number from this list into another snapshot.
pub struct Additions {
    pub nodes: Vec<Node>,
    pub limited: bool,
}

/// Blocking. No time comparison or guessed event mapping. A reused node
/// number is deliberately absent. The snapshot cannot prove creation time.
pub fn additions(
    row: &Row,
    baseline: &Baseline,
    settings: Option<&Path>,
    stop: &CancelToken,
) -> Result<Additions, String> {
    if let State::Uncertain(reason) = state(row, Some(baseline), SystemTime::now()) {
        return Err(reason.into());
    }
    let ids = baseline
        .ids
        .as_ref()
        .ok_or("No complete ID set was saved.")?;
    let known = Value::List(ids.iter().copied().map(Value::Integer).collect());
    checked(row, settings, stop, move |session, stop| {
        let params = Params::from([("known".into(), known.clone())]);
        let result = read::wait(session.run(NEW_IDS, params, RunOptions::background()), stop)?;
        let limited = result.truncated || result.rows.len() > MAX_ADDITIONS;
        let mut nodes = Vec::new();
        for mut item in result.rows.into_iter().take(MAX_ADDITIONS) {
            let Some(Value::Node(node)) = item.pop() else {
                return Err(SessionError::Unsupported {
                    message: "Could not read node evidence.".into(),
                });
            };
            nodes.push(node);
        }
        Ok(Additions { nodes, limited })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fleet::{Registry, Sources, read::OPENED, table::Table};

    #[test]
    fn fleet_review_opens_only_the_preview_and_only_on_explicit_read() {
        let dir = tempfile::tempdir().unwrap();
        let files = ["one", "two"].map(|name| {
            let path = dir.path().join(name);
            let db = relate::Database::open(path.to_str().unwrap()).unwrap();
            db.connect().unwrap().query("CREATE (:Agent)").unwrap();
            db.checkpoint().unwrap();
            path.canonicalize().unwrap()
        });
        let opened = |i: usize| {
            OPENED
                .lock()
                .unwrap()
                .iter()
                .filter(|p| **p == files[i])
                .count()
        };
        let sources = Sources {
            recents: files.to_vec(),
            ..Default::default()
        };
        let mut table = Table::default();
        table.replace(Registry::default().scan(&sources));
        table.filter_since_review(true);
        assert_eq!([opened(0), opened(1)], [0, 0]);
        let row = table.preview().unwrap().clone();
        let baseline = mark(&row, None, &CancelToken::new()).unwrap();
        table.restore_reviews([(row.path.clone(), baseline.clone())]);
        table.replace(Registry::default().scan(&sources));
        assert_eq!(table.entries().len(), 1);
        assert_eq!([opened(0), opened(1)], [1, 0]);
        let empty = additions(&row, &baseline, None, &CancelToken::new()).unwrap();
        assert!(empty.nodes.is_empty());
        assert_eq!([opened(0), opened(1)], [2, 0]);
    }
}
