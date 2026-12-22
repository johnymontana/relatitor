//! Fleet evidence and clarification targets (AF4, AF5, AF12, AF14, AF20).
//! A reference lives with a search. Only a reviewed citation can travel.
//! All reads use the data namespace of a supplied snapshot or editor.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::ThreadId;
use std::time::SystemTime;

use super::discover::is_settings;
use crate::catalog::Owner;
use crate::cypher::quote_name;
use crate::engine::EngineSession;
use crate::explore::lines::PathStep;
use crate::inspect::{self, Neighbour};
use crate::result::{Map, Node, Value};
use crate::session::{
    CancelToken, Params, Pending, RunOptions, Session, SessionError, SessionKind, StoreForm,
};

/// Every failure stops automatic resolution. A new selection may start
/// another review, but must never change a previous citation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Issue {
    Missing,
    Changed,
    Ambiguous,
    Unverifiable,
}

fn path_issue(error: std::io::Error) -> Issue {
    if error.kind() == std::io::ErrorKind::NotFound {
        Issue::Missing
    } else {
        Issue::Unverifiable
    }
}

/// Evidence available at the time of a Fleet read. Relate 1.6.0 has no
/// durable store ID. A file handle can detect replacement of the path
/// object but cannot prove continuity after an in-place rewrite.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Origin {
    opened: PathBuf,
    canonical: PathBuf,
    form: StoreForm,
    file: Option<Arc<same_file::Handle>>,
    settings: Option<PathBuf>,
    worker: ThreadId,
    loaded: SystemTime,
    observed: SystemTime,
    modified: Option<SystemTime>,
}

/// Copy only in-memory facts at submission. A queued job must verify the
/// worker and load time it was sent to, even after a snapshot refresh.
pub(super) struct SessionFacts {
    opened: Option<PathBuf>,
    form: StoreForm,
    file: Option<Arc<same_file::Handle>>,
    settings: Option<PathBuf>,
    worker: ThreadId,
    loaded: SystemTime,
}

impl SessionFacts {
    fn new(session: &Session, settings: Option<&Path>) -> Self {
        let store = session.store();
        Self {
            opened: store
                .location
                .as_path()
                .filter(|_| session.kind() == SessionKind::Snapshot || session.is_editor())
                .map(Path::to_owned),
            form: store.form,
            file: session.original_file(),
            settings: settings.map(Path::to_owned),
            worker: session.worker_id(),
            loaded: session.snapshot_time(),
        }
    }

    /// Filesystem access belongs on the Fleet worker or the session thread.
    pub(super) fn verify(self) -> Result<Origin, Issue> {
        let opened = self.opened.ok_or(Issue::Unverifiable)?;
        let canonical = opened.canonicalize().map_err(path_issue)?;
        let origin = Origin {
            opened,
            modified: canonical.metadata().map_err(path_issue)?.modified().ok(),
            canonical,
            form: self.form,
            file: self.file,
            settings: self.settings,
            worker: self.worker,
            loaded: self.loaded,
            observed: SystemTime::now(),
        };
        origin.check_path()?;
        Ok(origin)
    }
}

impl Origin {
    /// Capture once per store on the Fleet worker, before returning its
    /// results. Pass the settings bundle when the app has one.
    pub fn capture(session: &Session, settings: Option<&Path>) -> Result<Self, Issue> {
        SessionFacts::new(session, settings).verify()
    }

    pub fn path(&self) -> &Path {
        &self.canonical
    }

    pub fn observed(&self) -> SystemTime {
        self.observed
    }

    /// Match the captured handle to the row that supplies a handoff's
    /// attribution. This runs on selection and performs no filesystem I/O.
    pub(super) fn matches_row(&self, row: &super::Row) -> bool {
        self.path() == row.path
            && self.file.as_ref().is_some_and(|handle| {
                Some(crate::store::handle_id(handle)) == row.context.file_id()
            })
    }

    /// Check even when the old session has gone away and there is no
    /// current reader. Never search for or adopt a moved copy.
    pub fn check_path(&self) -> Result<(), Issue> {
        let path = self.opened.canonicalize().map_err(path_issue)?;
        if path != self.canonical || is_settings(&path, self.settings.as_deref()) {
            return Err(Issue::Unverifiable);
        }
        if let Some(original) = &self.file
            && same_file::Handle::from_path(path).map_err(path_issue)? != **original
        {
            return Err(Issue::Unverifiable);
        }
        Ok(())
    }

    /// Writes require positive file identity, even for a keyless selection.
    /// Check the active settings path too, including when the original read
    /// had no settings store.
    pub(crate) fn check_destination(
        &self,
        path: &Path,
        settings: &Path,
    ) -> Result<(), SessionError> {
        if self.file.is_none()
            || self.path() != path
            || is_settings(path, Some(settings))
            || self.check_path().is_err()
        {
            return Err(SessionError::Unsupported {
                message: "The destination changed. Select the task again.".into(),
            });
        }
        Ok(())
    }

    /// Bind a data-namespace element from this read, with every property
    /// of its mapped key. Pass no keys for a snapshot-only reference.
    pub fn record(&self, owner: Owner, value: Value, keys: &[String]) -> Result<RecordRef, Issue> {
        let properties = match (&owner, &value) {
            (Owner::Label(label), Value::Node(n)) if n.labels.contains(label) => &n.properties,
            (Owner::RelationshipType(kind), Value::Relationship(r)) if kind == &r.rel_type => {
                &r.properties
            }
            _ => return Err(Issue::Unverifiable),
        };
        let mut key = Map::new();
        for name in keys {
            let value = properties.get(name).ok_or(Issue::Unverifiable)?;
            if *value == Value::Null || key.insert(name.clone(), value.clone()).is_some() {
                return Err(Issue::Unverifiable);
            }
        }
        Ok(RecordRef {
            origin: self.clone(),
            owner,
            value,
            key,
        })
    }
}

/// A private local locator and the exact element the user inspected.
/// Equal keys in different stores or on different kinds stay separate.
#[derive(Clone, Debug, PartialEq)]
pub struct RecordRef {
    origin: Origin,
    owner: Owner,
    value: Value,
    key: Map,
}

/// One session worker owns exactly one store. Its load time changes on
/// refresh. Neither a stored key nor a local number identifies another read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SnapshotNode {
    worker: ThreadId,
    loaded: SystemTime,
    id: i64,
}

/// Positions in the selection, in original order. A missing binding stays
/// separate, even if its displayed reference occurs elsewhere.
pub struct ComparedRecord {
    pub occurrences: Vec<usize>,
    pub bound: bool,
    pub shared_reference: bool,
}

pub fn compare_records<'a>(
    selected: impl IntoIterator<Item = (Option<SnapshotNode>, Option<&'a str>)>,
) -> Vec<ComparedRecord> {
    let mut records = Vec::<ComparedRecord>::new();
    let mut nodes = HashMap::<SnapshotNode, usize>::new();
    let mut references = HashMap::new();
    for (i, (node, reference)) in selected.into_iter().enumerate() {
        if let Some(key) = node {
            let at = *nodes.entry(key).or_insert(records.len());
            if let Some(record) = records.get_mut(at) {
                record.occurrences.push(i);
                continue;
            }
        }
        let shared = reference.and_then(|text| references.insert(text, records.len()));
        if let Some(at) = shared {
            records[at].shared_reference = true;
        }
        records.push(ComparedRecord {
            occurrences: vec![i],
            bound: node.is_some(),
            shared_reference: shared.is_some(),
        });
    }
    records
}

impl RecordRef {
    /// Compare nodes within a frozen Fleet search. Reopening or editing
    /// still requires the full checks in `resolve`.
    pub fn snapshot_node(&self) -> Option<SnapshotNode> {
        let Value::Node(node) = &self.value else {
            return None;
        };
        Some(SnapshotNode {
            worker: self.origin.worker,
            loaded: self.origin.loaded,
            id: node.id,
        })
    }

    pub fn origin(&self) -> &Origin {
        &self.origin
    }

    pub fn owner(&self) -> &Owner {
        &self.owner
    }

    pub fn value(&self) -> &Value {
        &self.value
    }

    pub fn key(&self) -> &Map {
        &self.key
    }

    /// A reference without a key is usable only in its original snapshot
    /// or, after explicit selection in an editor, in that same lease.
    fn query(&self, current: &Origin) -> Result<(String, Params), Issue> {
        self.origin.check_path()?;
        if self.origin.canonical != current.canonical
            || self.origin.form != current.form
            || self.origin.file != current.file
        {
            return Err(Issue::Unverifiable);
        }
        let same_read =
            self.origin.worker == current.worker && self.origin.loaded == current.loaded;
        if !same_read && (self.key.is_empty() || current.file.is_none()) {
            return Err(Issue::Unverifiable);
        }
        if self.key.is_empty() {
            let (statement, id) = match &self.value {
                Value::Node(n) => (inspect::OPEN_NODE, n.id),
                Value::Relationship(r) => (inspect::OPEN_RELATIONSHIP, r.id),
                _ => return Err(Issue::Unverifiable),
            };
            return Ok((
                statement.into(),
                Params::from([("id".into(), Value::Integer(id))]),
            ));
        }
        let name = quote_name(self.owner.name());
        let pattern = match self.owner {
            Owner::Label(_) => format!("(e:{name})"),
            Owner::RelationshipType(_) => format!("()-[e:{name}]->()"),
        };
        let mut params = Params::new();
        let mut predicates = Vec::new();
        for (i, (property, value)) in self.key.iter().enumerate() {
            predicates.push(format!("e.{} = $k{i}", quote_name(property)));
            params.insert(format!("k{i}"), value.clone());
        }
        let filter = predicates.join(" AND ");
        Ok((
            format!("MATCH {pattern} WHERE {filter} RETURN e LIMIT 2"),
            params,
        ))
    }

    /// A single guarded lookup. Even a unique key cannot redirect a
    /// selection to a new local ID or approve edits to the original.
    pub fn resolve(&self, session: &Session) -> Pending<Result<(), Issue>> {
        self.checked(session, |_, _, _| Ok(Ok(())))
    }

    // A snapshot cannot change underneath the reads. An editor serializes
    // this whole job with commits. Live readers are refused at capture.
    pub(super) fn checked<T: Send + 'static>(
        &self,
        session: &Session,
        after: impl FnOnce(
            Self,
            &mut dyn EngineSession,
            &CancelToken,
        ) -> Result<Result<T, Issue>, SessionError>
        + Send
        + 'static,
    ) -> Pending<Result<T, Issue>> {
        let record = self.clone();
        let current = self.current(session);
        session.submit(move |engine, cancel| {
            record.checked_on(current.verify(), engine, cancel, after)
        })
    }

    // Only the confirmed ontology write may account for a changed stamp.
    // Keep all other identity checks, including the old handle and settings.
    pub(super) fn after_type_save<T: Send + 'static>(
        mut self,
        session: &Session,
        settings: &Path,
        after: impl FnOnce(
            Self,
            &mut dyn EngineSession,
            &CancelToken,
        ) -> Result<Result<T, Issue>, SessionError>
        + Send
        + 'static,
    ) -> Pending<Result<T, Issue>> {
        let facts = SessionFacts::new(session, Some(settings));
        let snapshot = session.kind() == SessionKind::Snapshot;
        session.submit(move |engine, cancel| {
            if !snapshot || self.key.is_empty() || self.origin.file.is_none() {
                return Ok(Err(Issue::Unverifiable));
            }
            let current = match facts.verify() {
                Ok(origin) => origin,
                Err(issue) => return Ok(Err(issue)),
            };
            self.origin.modified = current.modified;
            self.checked_on(
                Ok(current.clone()),
                engine,
                cancel,
                |mut record, engine, cancel| {
                    record.origin = current;
                    after(record, engine, cancel)
                },
            )
        })
    }

    pub(super) fn current(&self, session: &Session) -> SessionFacts {
        SessionFacts::new(session, self.origin.settings.as_deref())
    }

    fn checked_on<T>(
        self,
        current: Result<Origin, Issue>,
        engine: &mut dyn EngineSession,
        cancel: &CancelToken,
        after: impl FnOnce(
            Self,
            &mut dyn EngineSession,
            &CancelToken,
        ) -> Result<Result<T, Issue>, SessionError>,
    ) -> Result<Result<T, Issue>, SessionError> {
        let record = self;
        let current = match current {
            Ok(current)
                if current.worker == std::thread::current().id()
                    && current.loaded == engine.loaded_at() =>
            {
                current
            }
            Ok(_) => return Ok(Err(Issue::Unverifiable)),
            Err(issue) => return Ok(Err(issue)),
        };
        let (statement, params) = match record.query(&current) {
            Ok(query) => query,
            Err(issue) => return Ok(Err(issue)),
        };
        let result = engine.run(&statement, &params, &RunOptions::background(), cancel)?;
        if result.truncated {
            return Ok(Err(Issue::Unverifiable));
        }
        match result.rows.as_slice() {
            [] => return Ok(Err(Issue::Missing)),
            [row] if row.as_slice() == std::slice::from_ref(&record.value) => {}
            [_] => return Ok(Err(Issue::Changed)),
            _ => return Ok(Err(Issue::Ambiguous)),
        }
        // An independent opener can see the same file ID after an
        // in-place rewrite. A changed stamp rules out silent relinking
        // even if the key, local ID and contents are indistinguishable.
        let changed_stamp = record.origin.modified != current.modified
            && !matches!((&record.origin.file, &current.file),
                    (Some(old), Some(new)) if Arc::ptr_eq(old, new));
        let checked = after(record, engine, cancel)?;
        if changed_stamp && checked.is_ok() {
            return Ok(Err(Issue::Unverifiable));
        }
        Ok(current.check_path().and(checked))
    }

    /// The caller supplies the exact source reference reviewed for sharing.
    /// A range uses UTF-8 byte offsets into one original string property.
    pub fn citation(&self, reference: &str, field: &str, bytes: Range<usize>) -> Option<Citation> {
        let properties = match &self.value {
            Value::Node(n) => &n.properties,
            Value::Relationship(r) => &r.properties,
            _ => return None,
        };
        let Value::String(original) = properties.get(field)? else {
            return None;
        };
        let excerpt = original.get(bytes)?;
        if reference.trim().is_empty() || check_excerpt(excerpt).is_err() {
            return None;
        }
        Some(Citation {
            source: self.origin.clone(),
            reference: reference.into(),
            excerpt: excerpt.into(),
        })
    }
}

/// Unicode scalar values. Reject oversize selections without clipping.
pub const MAX_EXCERPT: usize = 512;

fn check_excerpt(text: &str) -> Result<(), &'static str> {
    if text.trim().is_empty() {
        Err("Select a passage containing text.")
    } else if text.chars().count() > MAX_EXCERPT {
        Err("Select a shorter passage.")
    } else {
        Ok(())
    }
}

/// Keep the chosen occurrence when the source repeats itself. A manual
/// edit must still match a contiguous passage in this same property.
pub fn exact_excerpt(
    source: &str,
    chosen: Range<usize>,
    quote: &str,
) -> Result<Range<usize>, &'static str> {
    check_excerpt(quote)?;
    let passage = source
        .get(chosen.clone())
        .ok_or("Select a passage again.")?;
    passage
        .find(quote)
        .map(|offset| chosen.start + offset)
        .or_else(|| source.find(quote))
        .map(|start| start..start + quote.len())
        .ok_or("The excerpt differs from the source. Select the exact words or restore the source.")
}

/// No path, element, key, neighbouring text or lookup state is serialized.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Citation {
    // Local only. Refuse this database as the destination, including aliases.
    #[serde(skip)]
    source: Origin,
    reference: String,
    excerpt: String,
}

impl Citation {
    pub(super) fn separate_from(&self, target: &Origin) -> bool {
        self.source.canonical != target.canonical
            && matches!((&self.source.file, &target.file), (Some(a), Some(b)) if a != b)
    }

    pub fn reference(&self) -> &str {
        &self.reference
    }

    pub fn excerpt(&self) -> &str {
        &self.excerpt
    }
}

/// A reviewed task and the complete set of mapped notes, including the
/// links themselves. Direction is from the task to the note.
#[derive(Clone, Debug, PartialEq)]
pub struct TaskRef {
    record: RecordRef,
    link: PathStep,
    notes: Vec<Neighbour>,
}

impl TaskRef {
    pub fn record(&self) -> &RecordRef {
        &self.record
    }

    pub fn link(&self) -> &PathStep {
        &self.link
    }

    pub fn notes(&self) -> &[Neighbour] {
        &self.notes
    }

    pub fn capture(
        session: &Session,
        task: &RecordRef,
        link: PathStep,
    ) -> Pending<Result<Self, Issue>> {
        task.checked(session, move |record, engine, cancel| {
            Self::read(record, link, engine, cancel)
        })
    }

    /// A successful comparison yields the checked local endpoint. Only
    /// stage with it in the same editor, after reviewing the mapping.
    pub fn recheck(&self, session: &Session) -> Pending<Result<i64, Issue>> {
        let current = self.record.current(session);
        let task = self.clone();
        session.submit(move |engine, cancel| task.recheck_on(current.verify(), engine, cancel))
    }

    pub(super) fn recheck_on(
        &self,
        current: Result<Origin, Issue>,
        engine: &mut dyn EngineSession,
        cancel: &CancelToken,
    ) -> Result<Result<i64, Issue>, SessionError> {
        let link = self.link.clone();
        self.record
            .clone()
            .checked_on(current, engine, cancel, |record, engine, cancel| {
                let current = Self::read(record, link, engine, cancel)?;
                Ok(current.and_then(|task| {
                    if self.notes != task.notes {
                        return Err(Issue::Changed);
                    }
                    match task.record.value {
                        Value::Node(n) => Ok(n.id),
                        _ => Err(Issue::Unverifiable),
                    }
                }))
            })
    }

    pub(super) fn read(
        record: RecordRef,
        link: PathStep,
        engine: &mut dyn EngineSession,
        cancel: &CancelToken,
    ) -> Result<Result<Self, Issue>, SessionError> {
        let Value::Node(Node { id, .. }) = &record.value else {
            return Ok(Err(Issue::Unverifiable));
        };
        if link.rel_type.is_empty() || link.to.is_empty() {
            return Ok(Err(Issue::Unverifiable));
        }
        let mut notes =
            inspect::all_neighbours_on(engine, cancel, *id, &link.rel_type, link.forward)?;
        notes.retain(|note| note.node.labels.contains(&link.to));
        Ok(Ok(Self {
            record,
            link,
            notes,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_excerpt_keeps_the_selected_occurrence_and_checks_unicode_boundaries() {
        let phrase = "é🍎\r\n保留";
        let text = format!("{phrase} · {phrase}");
        let second = text.len() - phrase.len()..text.len();
        assert_eq!(
            exact_excerpt(&text, second.clone(), phrase),
            Ok(second.clone())
        );
        assert_eq!(
            exact_excerpt(&text, second.clone(), "é🍎"),
            Ok(second.start..second.start + "é🍎".len())
        );
        assert_eq!(
            exact_excerpt(&text, second.clone(), " · "),
            Ok(phrase.len()..second.start)
        );
        for invalid in [1..text.len(), 0..4, 0..usize::MAX] {
            assert!(exact_excerpt(&text, invalid, phrase).is_err());
        }
        for altered in ["é🍎\n保留", "é🍎 · 保留", "", " "] {
            assert!(exact_excerpt(&text, second.clone(), altered).is_err());
        }
        let limit = "🍎".repeat(512);
        let long = format!("{limit}é");
        assert_eq!(
            exact_excerpt(&long, 0..limit.len(), &limit),
            Ok(0..limit.len())
        );
        assert!(exact_excerpt(&long, 0..long.len(), &long).is_err());
    }

    #[test]
    fn evidence_routes_require_the_same_read_and_node() {
        let decision = SnapshotNode {
            worker: std::thread::current().id(),
            loaded: SystemTime::UNIX_EPOCH,
            id: 2,
        };
        let other = SnapshotNode { id: 3, ..decision };
        let refreshed = SnapshotNode {
            loaded: decision.loaded + std::time::Duration::from_secs(1),
            ..decision
        };
        let route = (Some(decision), Some("D-17"));
        let records = compare_records([route, route]);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].occurrences, [0, 1]);
        assert!(!records[0].shared_reference);

        let records = compare_records([
            route,
            (Some(other), Some("D-17")),
            route,
            (Some(refreshed), Some("D-17")),
            (None, None),
            (None, None),
            (Some(SnapshotNode { id: 4, ..decision }), Some("S-1")),
        ]);
        assert_eq!(records.len(), 6);
        assert_eq!(records[0].occurrences, [0, 2]);
        assert!(records[..3].iter().all(|r| r.shared_reference && r.bound));
        assert!(records[3..].iter().all(|r| !r.shared_reference));
        assert!(!records[3].bound && !records[4].bound);
    }
}
