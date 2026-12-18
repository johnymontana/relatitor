//! Agent contexts (AF1, AF22). A name describes a database, never identifies
//! it. Listing, filtering and regrouping operate on the rows in memory.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use super::{
    Registry, Row, Sources, Status,
    discover::Stamp,
    read::{Event, Reads},
};
use crate::{
    engine::StoreMetadata,
    ontology::{self, Document},
    session::{CancelToken, RunOptions, SessionError, StoreForm},
    settings::StoreIdentity,
    shell::OpenDatabase,
    store::{FileId, handle_id},
};

fn trimmed(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// Label a source in captured target order. Query across can include more
/// than 26 databases, so continue after Z with AA, AB, and so on.
pub fn source_label(mut index: usize, name: &str) -> String {
    let mut letters = String::new();
    loop {
        letters.insert(0, char::from(b'A' + (index % 26) as u8));
        if index < 26 {
            break;
        }
        index = index / 26 - 1;
    }
    format!("{letters} · {name}")
}

impl Row {
    /// Registry paths are already canonical. Never resolve a link again to
    /// attribute an earlier result to its new destination.
    pub fn identity(&self) -> StoreIdentity {
        StoreIdentity::new(&self.path, None)
    }

    pub fn suggested_name(&self) -> String {
        let name = if self.form == StoreForm::Bundle {
            self.path.file_stem()
        } else {
            self.path.file_name()
        };
        let name = name.unwrap_or_default().to_string_lossy();
        let parent = self.path.parent().and_then(Path::file_name);
        match parent {
            Some(parent) if name.eq_ignore_ascii_case("memory") => {
                parent.to_string_lossy().into_owned()
            }
            Some(parent) => format!("{} · {name}", parent.to_string_lossy()),
            None => name.into_owned(),
        }
    }

    pub fn context_name(&self) -> String {
        self.context
            .correction
            .clone()
            .unwrap_or_else(|| self.suggested_name())
    }

    pub fn same_store(&self, earlier: &Row) -> bool {
        self.path == earlier.path
            && self.context.same_file(&earlier.context)
            && self.context.arrived <= earlier.context.arrived
    }

    /// Attribute a current writer observation to exactly one editor in this
    /// window. The handle retained through enter_edit pins the original file
    /// even if a different store has since appeared at the same path.
    pub fn writer_owner<'a>(
        &self,
        databases: impl Iterator<Item = &'a OpenDatabase>,
    ) -> Option<&'a OpenDatabase> {
        if self.status != Status::WriterActive {
            return None;
        }
        let file = self.context.file_id?;
        let mut matches = databases.filter(|db| {
            db.session().is_some_and(|session| {
                session.is_editor()
                    && session
                        .original_file()
                        .is_some_and(|h| handle_id(&h) == file)
            })
        });
        let owner = matches.next()?;
        matches.next().is_none().then_some(owner)
    }

    /// Blocking, read-only observation of this selected store. Preserve the
    /// reviewed name even when a checkpoint invalidates the ontology hint.
    pub fn refreshed(&self, settings_path: Option<PathBuf>) -> Result<Row, String> {
        self.observe(settings_path)
            .map_err(|error| error.to_string())
    }

    pub(super) fn observe(&self, settings_path: Option<PathBuf>) -> Result<Row, SessionError> {
        let snapshot = Registry::default().scan(&Sources {
            recents: vec![self.path.clone()],
            settings_path,
            ..Default::default()
        });
        let row = snapshot
            .rows
            .into_iter()
            .find(|r| r.path == self.path)
            .ok_or_else(changed)?;
        self.accept_observation(row)
    }

    fn accept_observation(&self, mut row: Row) -> Result<Row, SessionError> {
        // A Windows writer may deny the handle needed to identify the file.
        if row.status == Status::WriterActive && row.context.file_id.is_none() {
            return Err(SessionError::Locked {
                path: self.path.clone(),
            });
        }
        if row.status == Status::Unknown
            || row.context.file_id.is_none()
            || !row.same_store(self)
            || self.path.canonicalize().ok().as_ref() != Some(&self.path)
        {
            return Err(changed());
        }
        // A one-store scan timestamps an already active writer as new.
        // Only the watcher can distinguish another interval in this case.
        if self.status == Status::WriterActive && row.status == Status::WriterActive {
            row.context.writer_seen = self.context.writer_seen;
        }
        row.restore_context(&self.identity(), &self.context);
        // A one-store scan has no history of arrivals in the watcher.
        // Keep that continuity only after verifying the selected file.
        row.context.arrived = self.context.arrived;
        Ok(row)
    }

    /// Retain attribution for a failed search target without letting a
    /// cached identity satisfy a later Send check.
    pub(super) fn unavailable(mut self, error: SessionError) -> Self {
        self.status = match error {
            SessionError::Locked { .. } => Status::WriterActive,
            _ => Status::Unknown,
        };
        self.context.file_id = None;
        self
    }

    /// A writer may have come and gone between two published snapshots.
    pub fn saw_writer_since(&self, earlier: &Row) -> bool {
        self.context.writer_seen > earlier.context.writer_seen
    }

    pub(super) fn new_writer_since(&self, start: SystemTime) -> bool {
        self.status == Status::WriterActive
            && self.context.writer_seen.is_none_or(|seen| seen >= start)
    }

    /// Consent covers the same file, checkpoint and writer interval.
    pub fn same_observation(&self, earlier: &Row) -> bool {
        self.context.file_id.is_some()
            && self.status != Status::Unknown
            && self.same_store(earlier)
            && self.context.stamp == earlier.context.stamp
            && self.status == earlier.status
            && !self.saw_writer_since(earlier)
    }

    /// Reattach a settings record only to the path and file it came from.
    /// Returns false on replacement so the caller can drop the selection.
    pub fn restore_context(&mut self, key: &StoreIdentity, saved: &Context) -> bool {
        if key.path != self.path || key.store_id.is_some() || !saved.same_file(&self.context) {
            return false;
        }
        let current = &self.context;
        let mut next = saved.clone();
        let changed = saved.stamp != current.stamp
            || current.writer_seen.is_some_and(|seen| {
                Some(seen) > saved.writer_seen && Some(seen) > saved.checked_at
            });
        next.stamp = current.stamp;
        next.writer_seen = current.writer_seen.max(saved.writer_seen);
        next.arrived = current.arrived;
        if changed {
            next.invalidate();
        }
        next.status(&self.status);
        self.context = next;
        true
    }
}

/// Version and id are per store. Only a current, trimmed name is a group key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OntologyName {
    pub name: Option<String>,
    pub id: Option<String>,
    pub version: Option<String>,
}

impl OntologyName {
    pub fn version_label(&self) -> String {
        self.version
            .as_ref()
            .map_or_else(|| "No version".into(), |version| format!("v{version}"))
    }
}

impl From<&Document> for OntologyName {
    fn from(document: &Document) -> Self {
        let model = document.model();
        Self {
            name: trimmed(&model.name),
            id: trimmed(&model.id),
            version: trimmed(&model.version),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum State {
    #[default]
    NotChecked,
    Named,
    Unnamed,
    NoOntology,
    NeedsCheck,
    Busy,
    Failed(String),
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub enum OntologyStatus {
    NotChecked,
    Unnamed,
    NoOntology,
    NeedsCheck,
    Busy,
    Failed,
}

impl OntologyStatus {
    pub(super) const ALL: [Self; 6] = [
        Self::NotChecked,
        Self::Unnamed,
        Self::NoOntology,
        Self::NeedsCheck,
        Self::Busy,
        Self::Failed,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::NotChecked => "Not checked",
            Self::NoOntology => "No ontology",
            Self::Unnamed => "Unnamed ontology",
            Self::NeedsCheck => "Needs fresh check",
            Self::Busy => "Busy",
            Self::Failed => "Check failed",
        }
    }
}

/// Persist under the full StoreIdentity. A stamp is a change detector,
/// never proof that nothing happened between observations.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Context {
    pub correction: Option<String>,
    pub state: State,
    /// Last success, including a dated hint after a failed or stale read.
    pub last: Option<OntologyName>,
    pub checked_at: Option<SystemTime>,
    pub attempted_at: Option<SystemTime>,
    file_id: Option<FileId>,
    stamp: u64,
    writer_seen: Option<SystemTime>,
    #[serde(skip)]
    request: Option<Arc<()>>,
    #[serde(skip)]
    arrived: Option<SystemTime>,
}

impl Context {
    /// A replacement at the same canonical path starts with fresh preferences.
    pub(crate) fn same_file(&self, other: &Self) -> bool {
        self.file_id == other.file_id
    }

    /// Start a new preferences record without importing unrelated edits or
    /// attributing any earlier checks at the same path to this file.
    pub(crate) fn unchecked(&self) -> Self {
        Self {
            file_id: self.file_id,
            stamp: self.stamp,
            writer_seen: self.writer_seen,
            ..Self::default()
        }
    }

    pub(super) fn observed(
        stamp: &Stamp,
        facts: Option<&StoreMetadata>,
        writer_seen: Option<SystemTime>,
        arrived: Option<SystemTime>,
    ) -> Self {
        // A change in Rust's hash encoding merely asks for a fresh check.
        // Avoid persisting a directory listing for each Markdown vault.
        let mut hash = DefaultHasher::new();
        stamp.hash(&mut hash);
        if let Some(facts) = facts {
            facts.store.snapshot_format.hash(&mut hash);
            facts.store.format_version.hash(&mut hash);
            facts.store.bundle_version.hash(&mut hash);
            facts.total_bytes.hash(&mut hash);
            facts.wal_segments.hash(&mut hash);
            facts.checkpoint_lsn.hash(&mut hash);
            facts.commit_ts.hash(&mut hash);
        }
        Self {
            file_id: Some(stamp.fingerprint.file_id()),
            stamp: hash.finish(),
            writer_seen,
            arrived,
            ..Self::default()
        }
    }

    pub(super) fn status(&mut self, status: &Status) {
        match status {
            Status::WriterActive => {
                self.request = None;
                self.state = State::Busy;
            }
            Status::Unknown => {
                self.request = None;
                self.state = State::Failed("Writer state is unavailable.".into());
            }
            _ if self.state == State::Busy => self.invalidate(),
            _ => {}
        }
    }

    /// A previous check can supply dated details, never current membership.
    pub fn has_stale_hint(&self) -> bool {
        self.checked_at.is_some()
            && !matches!(
                self.state,
                State::Named | State::NoOntology | State::Unnamed
            )
    }

    pub fn group_name(&self) -> Option<&str> {
        if self.state == State::Named {
            let name = self.last.as_ref()?.name.as_deref()?.trim();
            (!name.is_empty()).then_some(name)
        } else {
            None
        }
    }

    pub(super) fn group_status(&self) -> OntologyStatus {
        match self.state {
            State::Named | State::NeedsCheck => OntologyStatus::NeedsCheck,
            State::NotChecked => OntologyStatus::NotChecked,
            State::Unnamed => OntologyStatus::Unnamed,
            State::NoOntology => OntologyStatus::NoOntology,
            State::Busy => OntologyStatus::Busy,
            State::Failed(_) => OntologyStatus::Failed,
        }
    }

    pub fn group_label(&self) -> &str {
        self.group_name()
            .unwrap_or_else(|| self.group_status().label())
    }

    pub(super) fn correct(&mut self, name: &str) {
        self.correction = trimmed(name);
    }

    pub(super) fn invalidate(&mut self) {
        self.request = None;
        self.state = if self.checked_at.is_some() {
            State::NeedsCheck
        } else {
            State::NotChecked
        };
    }

    pub(super) fn confirmed(&mut self, value: Option<OntologyName>, at: SystemTime) {
        self.request = None;
        self.state = match &value {
            None => State::NoOntology,
            Some(doc) if doc.name.is_none() => State::Unnamed,
            Some(_) => State::Named,
        };
        self.last = value;
        self.checked_at = Some(at);
        self.attempted_at = Some(at);
    }

    pub(super) fn apply(&mut self, check: Checked) -> Option<StoreIdentity> {
        if self
            .request
            .as_ref()
            .is_none_or(|id| !Arc::ptr_eq(id, &check.request))
        {
            return None;
        }
        self.request = None;
        self.attempted_at = Some(check.at);
        match check.result {
            Ok(value) => self.confirmed(value, check.at),
            Err(SessionError::Locked { .. }) => self.state = State::Busy,
            Err(error) => self.state = State::Failed(error.to_string()),
        }
        Some(check.identity)
    }
}

/// The exact selection shown before confirmation. Creating it performs no I/O.
pub struct OntologyCheck {
    targets: Arc<Vec<Row>>,
    request: Arc<()>,
}

pub struct Checked {
    pub identity: StoreIdentity,
    pub at: SystemTime,
    pub result: Result<Option<OntologyName>, SessionError>,
    request: Arc<()>,
}

impl OntologyCheck {
    pub(super) fn freeze<'a>(rows: impl Iterator<Item = &'a mut Row>) -> Self {
        let request = Arc::new(());
        let targets = rows
            .map(|row| {
                row.context.request = Some(request.clone());
                row.clone()
            })
            .collect();
        Self {
            targets: Arc::new(targets),
            request,
        }
    }

    pub fn targets(&self) -> &[Row] {
        &self.targets
    }

    /// Blocking. Run only after confirmation, on a background thread.
    /// Unstarted targets stay untouched if stopped. Running reads report
    /// cancellation individually and retain any earlier success as a hint.
    pub fn run(
        self,
        settings: Option<&Path>,
        cancel: &CancelToken,
    ) -> std::io::Result<Vec<Checked>> {
        if cancel.is_cancelled() {
            return Ok(vec![]);
        }
        let targets = self.targets.clone();
        let settings_path = settings.map(Path::to_owned);
        let reads = Reads::start_verified(
            &self.targets,
            settings,
            move |index| verify(&targets[index], settings_path.clone()),
            |_, session| ontology::get(session, RunOptions::background()),
        )?;
        let mut results = Vec::new();
        let mut running = std::collections::BTreeSet::new();
        let checked = |i: usize, result| Checked {
            identity: self.targets[i].identity(),
            at: SystemTime::now(),
            result,
            request: self.request.clone(),
        };
        while let Ok(Some(event)) = reads.wait(cancel) {
            match event {
                Event::Started(i) => {
                    running.insert(i);
                }
                Event::Done(i, result) => {
                    running.remove(&i);
                    results.push(checked(
                        i,
                        result.and_then(|yaml| yaml.map(parse).transpose()),
                    ));
                }
            }
        }
        for i in running {
            results.push(checked(
                i,
                Err(if cancel.is_cancelled() {
                    SessionError::Cancelled
                } else {
                    SessionError::Closed
                }),
            ));
        }
        Ok(results)
    }
}

fn parse(yaml: String) -> Result<OntologyName, SessionError> {
    Document::parse(yaml)
        .map(|doc| OntologyName::from(&doc))
        .map_err(|_| SessionError::Engine {
            message: "The stored ontology is invalid.".into(),
        })
}

pub(super) fn changed() -> SessionError {
    SessionError::Unsupported {
        message:
            "The selected database changed or is unavailable. Refresh Fleet and select it again."
                .into(),
    }
}

pub(super) fn verify(expected: &Row, settings_path: Option<PathBuf>) -> Result<(), SessionError> {
    // A failed refresh stays failed for this run, even if the file returns
    // while waiting for a reader.
    if expected.status == Status::Unknown {
        return Err(changed());
    }
    let row = expected.observe(settings_path)?;
    if row.status == Status::WriterActive {
        return Err(SessionError::Locked { path: row.path });
    }
    if row.context.stamp != expected.context.stamp {
        return Err(changed());
    }
    Ok(())
}

#[cfg(test)]
fn selected_bundle() -> Row {
    Row {
        path: "locked.rl".into(),
        form: StoreForm::Bundle,
        group: String::new(),
        status: Status::Idle,
        context: Context {
            file_id: Some((1, 2)),
            ..Default::default()
        },
        tags: vec![],
        metadata: None,
        cached_while_locked: false,
    }
}

#[test]
fn source_letters_continue_after_z() {
    for (index, letters) in [(0, "A"), (25, "Z"), (26, "AA"), (701, "ZZ"), (702, "AAA")] {
        assert_eq!(source_label(index, "Docs"), format!("{letters} · Docs"));
    }
}

#[test]
fn ontology_versions_distinguish_missing_documents_versions_and_stale_checks() {
    let mut context = Context::default();
    assert!(!context.has_stale_hint());
    let at = SystemTime::UNIX_EPOCH;
    context.confirmed(None, at);
    assert_eq!(context.group_label(), "No ontology");
    assert!(!context.has_stale_hint());
    let mut doc = OntologyName {
        name: Some(" Agent Memory ".into()),
        id: None,
        version: None,
    };
    assert_eq!(doc.version_label(), "No version");
    for version in ["1.2.0", "1.3.0"] {
        doc.version = Some(version.into());
        context.confirmed(Some(doc.clone()), at);
        assert_eq!(doc.version_label(), format!("v{version}"));
        assert_eq!(context.group_name(), Some("Agent Memory"));
        assert!(!context.has_stale_hint());
    }
    context.invalidate();
    assert!(context.has_stale_hint());
    assert_eq!(context.group_name(), None);
    context.status(&Status::WriterActive);
    assert!(context.has_stale_hint());
    context.status(&Status::Unknown);
    assert!(context.has_stale_hint());
}

#[test]
fn only_a_known_earlier_writer_is_ignored_during_search() {
    let mut row = selected_bundle();
    let start = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1);
    row.status = Status::WriterActive;
    assert!(row.new_writer_since(start));
    row.context.writer_seen = Some(SystemTime::UNIX_EPOCH);
    assert!(!row.new_writer_since(start));
    row.context.writer_seen = Some(start);
    assert!(row.new_writer_since(start));
    row.status = Status::Idle;
    assert!(!row.new_writer_since(start));
}

#[test]
fn writer_owner_requires_a_unique_verified_editor() {
    use crate::engine::RelateEngine;
    use crate::shell::{DatabaseRef, Workspace, open_session};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("exporter.rl");
    drop(relate::Database::open(path.to_str().unwrap()).unwrap());
    let mut workspace = Workspace::new();
    let db = DatabaseRef::from_path(&path);
    let id = workspace.begin_open(db.clone());
    let reader = open_session(&RelateEngine, &db).unwrap();
    assert!(workspace.finish_open(id, Ok(reader)).is_none());
    let mut row = Registry::default()
        .scan(&Sources {
            recents: vec![path],
            ..Default::default()
        })
        .rows
        .pop()
        .unwrap();
    row.status = Status::WriterActive;
    assert!(row.writer_owner(workspace.iter()).is_none(), "reader");
    let editor = workspace
        .begin_session_change(id)
        .unwrap()
        .enter_edit()
        .unwrap();
    assert!(workspace.finish_open(id, Ok(editor)).is_none());
    assert_eq!(row.writer_owner(workspace.iter()).unwrap().id(), id);
    assert!(
        row.writer_owner(workspace.iter().chain(workspace.iter()))
            .is_none(),
        "ambiguous"
    );
    row.status = Status::Unknown;
    assert!(row.writer_owner(workspace.iter()).is_none());
    row.status = Status::WriterActive;
    row.context.file_id = None;
    assert!(row.writer_owner(workspace.iter()).is_none());
}

#[test]
fn locked_bundle_without_file_identity_is_busy() {
    let selected = selected_bundle();
    let mut locked = selected.clone();
    locked.status = Status::WriterActive;
    locked.context = Context::default();
    let error = selected.accept_observation(locked).unwrap_err();
    let busy = selected.clone().unavailable(error);
    assert_eq!(busy.status, Status::WriterActive);
    assert!(!busy.same_store(&selected));
    assert!(!busy.same_observation(&busy));
}
