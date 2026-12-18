//! One search of the selected Fleet contexts (AF2–5, AF11, AF16–17, AF19).
//! A run owns its reply channel. Replacing it drops the old receiver and
//! cancels the provider request or the bounded reader pool, including its queue.

mod snapshot;

use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::{
    Arc,
    mpsc::{self, TryRecvError},
};
use std::thread;
use std::time::SystemTime;

use super::{
    Row, context,
    evidence::{self, Field, Mapping, Trace},
    meaning,
    read::{Event, Reads},
    references::{Issue, Origin, RecordRef},
};
use crate::{
    catalog::Owner,
    model::ModelClient,
    result::Value,
    search::SearchSource,
    session::{CancelToken, SessionError},
    settings::{SettingsStore, StoreIdentity},
};

/// Max text statements per store per request. Confirmed roles and explicit fields
/// come first, followed by fulltext indexes or generic fallback scans.
pub const MAX_TEXT_READS: usize = crate::search::FALLBACK_LABELS;

/// One displayed row and the user's choices for this database only.
#[derive(Clone, Debug)]
pub struct Target {
    pub row: Row,
    pub mapping: Option<Mapping>,
    /// Additional text fields, independent of any claim or source roles.
    pub fields: Vec<Field>,
}

impl From<Row> for Target {
    fn from(row: Row) -> Self {
        Self {
            row,
            mapping: None,
            fields: Vec::new(),
        }
    }
}

/// Refresh in display order on a worker. Keep failures attributed to the
/// selected row. The flag reports an unavailable mapping preferences store.
pub fn refresh(
    selected: Vec<Row>,
    settings: Option<&SettingsStore>,
    overrides: &HashMap<StoreIdentity, Option<Mapping>>,
) -> (Vec<Target>, bool) {
    let saved = settings.map(SettingsStore::fleet_preferences).transpose();
    let failed = saved.is_err();
    let mut saved = saved.ok().flatten().unwrap_or_default();
    let targets = selected
        .into_iter()
        .map(
            |mut selected| match selected.observe(settings.map(SettingsStore::store_path)) {
                Ok(row) => {
                    let key = row.identity();
                    let mut target = Target::from(row);
                    target.mapping = overrides.get(&key).cloned().unwrap_or_else(|| {
                        saved
                            .remove(&key)
                            .filter(|p| selected.restore_context(&key, &p.context))
                            .and_then(|p| p.mapping)
                    });
                    target
                }
                Err(error) => Target::from(selected.unavailable(error)),
            },
        )
        .collect();
    (targets, failed)
}

#[derive(Clone, Debug)]
pub enum Reason {
    Text {
        field: Field,
        index: Option<String>,
        score: Option<f64>,
    },
    /// Rank starts at 1 and is local to this index. Never sort across models.
    Meaning {
        index: String,
        model: &'static str,
        rank: usize,
        score: f64,
    },
}

#[derive(Clone, Debug)]
pub struct Hit {
    pub context: String,
    pub origin: Origin,
    pub passage: String,
    pub reasons: Vec<Reason>,
    /// Compare trace.hit with another hit or a record in trace.paths.
    pub trace: Trace,
    /// If graph reads failed, trace retains the original matching record.
    /// No inference about missing links is possible in that case.
    pub graph_error: Option<String>,
}

impl Hit {
    pub fn reference(&self) -> Result<RecordRef, Issue> {
        self.bind(&self.trace.hit)
    }

    /// Zero-based path and step within this hit only. Check the outcome
    /// before calling an endpoint a source.
    pub fn source_reference(&self, path: usize, step: usize) -> Result<RecordRef, Issue> {
        let link = self
            .trace
            .paths
            .get(path)
            .and_then(|p| p.steps.get(step))
            .ok_or(Issue::Missing)?;
        self.bind(&link.record)
    }

    /// An unassigned neighbour can be inspected without assigning a source role.
    pub fn neighbour_reference(&self, index: usize) -> Result<RecordRef, Issue> {
        self.bind(
            &self
                .trace
                .neighbours
                .get(index)
                .ok_or(Issue::Missing)?
                .record,
        )
    }

    fn bind(&self, record: &evidence::Record) -> Result<RecordRef, Issue> {
        let node = &record.node;
        let label = record
            .field
            .as_ref()
            .map(|f| &f.label)
            .or_else(|| node.labels.first())
            .ok_or(Issue::Unverifiable)?;
        // A stored id is a candidate key only. RecordRef::resolve checks
        // uniqueness and every reviewed value before reuse in another read.
        let keys = match node.properties.get("id") {
            None | Some(Value::Null) => vec![],
            _ => vec!["id".into()],
        };
        self.origin.record(
            Owner::Label(label.clone()),
            Value::Node(node.clone()),
            &keys,
        )
    }
}

#[derive(Debug)]
pub struct TextRead {
    pub source: SearchSource,
    pub limit: usize,
    pub matches: Result<usize, String>,
    pub capped: bool,
}

#[derive(Debug)]
pub struct Report {
    pub origin: Origin,
    pub hits: Vec<Hit>,
    pub text: Vec<TextRead>,
    /// Observed string fields outside successful text reads, including
    /// fields omitted by the fallback and the statement cap.
    pub omitted: Vec<Field>,
    /// Node vector indexes declared in this snapshot. This says nothing about readiness.
    pub vector_indexes: usize,
    pub meaning: Result<Vec<meaning::Index>, meaning::Issue>,
    /// Suggestions for review only. A search never assigns roles on its own.
    pub mapping: Result<Arc<evidence::Report>, String>,
    pub mapping_issue: Option<String>,
    /// Keep subsequent reads on the roles used for these results, even if
    /// the user has since reviewed a mapping for the next search.
    applied_mapping: Option<Mapping>,
    /// Limits other than omitted fields survive a successful follow-up.
    limited: bool,
    /// A limit was reached or a requested method was unavailable.
    pub partial: bool,
}

impl Report {
    fn update_coverage(&mut self) {
        self.omitted.retain(|field| {
            !self
                .text
                .iter()
                .any(|r| r.matches.is_ok() && snapshot::covers(&r.source, field))
        });
        self.partial = self.limited
            || !self.omitted.is_empty()
            || self.text.is_empty()
            || self
                .text
                .iter()
                .any(|read| read.matches.is_err() || read.capped);
    }

    /// Never reorder earlier hits. Selection and citation positions refer
    /// to them. Across snapshots the whole record must agree, not just its id.
    fn extend_fields(&mut self, more: Report) {
        for hit in more.hits {
            if let Some(old) = self
                .hits
                .iter_mut()
                .find(|old| old.trace.hit.node == hit.trace.hit.node)
            {
                old.reasons.extend(hit.reasons);
            } else {
                self.hits.push(hit);
            }
        }
        for read in more.text {
            self.text.retain(|old| old.source != read.source);
            self.text.push(read);
        }
        self.limited |= more.limited;
        self.update_coverage();
    }

    fn state(&self) -> State {
        let searched = self.text.iter().any(|r| r.matches.is_ok())
            || self
                .meaning
                .iter()
                .flatten()
                .any(|i| matches!(i.state, meaning::State::Complete(_)));
        if self.hits.is_empty() && searched {
            State::Empty
        } else if self.partial {
            State::Partial
        } else {
            State::Complete
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Waiting,
    Reading,
    Busy,
    Failed(String),
    Stopped,
    /// The report still describes limits on this negative result.
    Empty,
    Partial,
    Complete,
}

impl From<SessionError> for State {
    fn from(error: SessionError) -> Self {
        match error {
            SessionError::Locked { .. } => State::Busy,
            SessionError::Cancelled => State::Stopped,
            error => State::Failed(error.to_string()),
        }
    }
}

#[derive(Debug)]
pub enum Scope {
    Initial,
    SelectedFields,
}

#[derive(Debug)]
pub struct Database {
    pub scope: Scope,
    pub row: Row,
    pub state: State,
    pub report: Option<Report>,
}

pub struct Run {
    started_at: SystemTime,
    text: String,
    databases: Vec<Database>,
    stage: Stage,
}

struct Preparation {
    readers: mpsc::Receiver<std::io::Result<Reads<Report>>>,
    cancel: Option<CancelToken>,
}

impl Drop for Preparation {
    fn drop(&mut self) {
        if let Some(token) = self.cancel.take() {
            token.cancel();
        }
    }
}

enum Stage {
    Preparing {
        preparation: Preparation,
        pending: BTreeSet<usize>,
    },
    Reading {
        pool: Reads<Report>,
        pending: BTreeSet<usize>,
    },
    Extending {
        index: usize,
        pool: Reads<Report>,
    },
    Finished,
}

/// The displayed selection may predate a worker refresh. A watcher
/// delivery also has to match the refreshed checkpoint and writer state.
pub struct MeaningSearch {
    pub text: String,
    pub targets: Vec<Row>,
}

fn matches_targets<'a>(
    expected: impl ExactSizeIterator<Item = &'a Row>,
    selected: &[Row],
    watcher: bool,
) -> bool {
    expected.len() == selected.len()
        && selected.iter().zip(expected).all(|(row, earlier)| {
            if watcher {
                row.same_observation(earlier)
            } else {
                row.complete_observation()
                    && earlier.complete_observation()
                    && row.same_store(earlier)
                    && !row.saw_writer_since(earlier)
            }
        })
}

impl MeaningSearch {
    pub fn eligible(&self, input: &str, selected: &[Row], watcher: bool) -> bool {
        self.text == input && matches_targets(self.targets.iter(), selected, watcher)
    }
}

/// Exact disclosure, including unavailable targets in display order.
#[derive(Clone)]
pub struct Proposal {
    targets: Vec<Target>,
    text: String,
    plan: meaning::Plan,
}

impl Proposal {
    pub fn new(targets: Vec<Target>, text: &str, plan: meaning::Plan) -> Result<Self, String> {
        validate(&targets, text)?;
        if !plan
            .databases()
            .iter()
            .map(|d| &d.row)
            .eq(targets.iter().map(|t| &t.row))
        {
            return Err("Check search by meaning again for these contexts.".into());
        }
        Ok(Self {
            targets,
            text: text.to_owned(),
            plan,
        })
    }

    pub fn targets(&self) -> &[Target] {
        &self.targets
    }
    pub fn text(&self) -> &str {
        &self.text
    }
    pub fn plan(&self) -> &meaning::Plan {
        &self.plan
    }

    pub fn matches(&self, rows: &[Row]) -> bool {
        matches_targets(self.targets.iter().map(|t| &t.row), rows, true)
    }

    /// Call on a worker after Send. Check every reviewed row before
    /// replacing the previous results. Cancellation carries into the run.
    pub fn submit(
        self,
        settings: Option<&Path>,
        client: Arc<dyn ModelClient>,
        cancel: CancelToken,
    ) -> Result<Run, String> {
        self.verify(settings, cancel)?.submit(client)
    }

    /// Verify stores on a worker, without sending anything. The caller can
    /// recheck the live query and selection before starting the provider.
    pub fn verify(
        self,
        settings: Option<&Path>,
        cancel: CancelToken,
    ) -> Result<VerifiedSearch, String> {
        let verified = self
            .plan
            .verify(settings, &cancel)
            .map_err(|e| e.to_string())?;
        Ok(VerifiedSearch {
            targets: self.targets,
            settings: settings.map(Path::to_owned),
            text: self.text,
            verified,
            cancel,
        })
    }
}

pub struct VerifiedSearch {
    targets: Vec<Target>,
    settings: Option<std::path::PathBuf>,
    text: String,
    verified: meaning::Verified,
    cancel: CancelToken,
}

impl VerifiedSearch {
    pub fn submit(self, client: Arc<dyn ModelClient>) -> Result<Run, String> {
        Run::launch(
            self.targets,
            self.settings.as_deref(),
            self.text,
            Some((self.verified, client)),
            self.cancel,
        )
    }
}

fn validate(targets: &[Target], text: &str) -> Result<(), String> {
    if targets.is_empty() || text.trim().is_empty() {
        return Err("Choose at least one context and enter search text.".into());
    }
    Ok(())
}

impl Run {
    /// Local search never receives a provider client.
    pub fn start(
        targets: Vec<Target>,
        settings: Option<&Path>,
        text: &str,
    ) -> Result<Self, String> {
        validate(&targets, text)?;
        Self::launch(targets, settings, text.to_owned(), None, CancelToken::new())
    }

    fn launch(
        targets: Vec<Target>,
        settings: Option<&Path>,
        text: String,
        approved: Option<(meaning::Verified, Arc<dyn ModelClient>)>,
        cancel: CancelToken,
    ) -> Result<Self, String> {
        let started_at = SystemTime::now();
        let databases = targets
            .iter()
            .map(|t| Database {
                scope: Scope::Initial,
                row: t.row.clone(),
                state: State::Waiting,
                report: None,
            })
            .collect::<Vec<_>>();
        let stop = cancel.clone();
        let query = text.clone();
        let (tx, rx) = mpsc::channel();
        let path = settings.map(Path::to_owned);
        thread::Builder::new()
            .name("relatitor-context-search".into())
            .spawn(move || {
                let scan = approved
                    .map(|(verified, client)| verified.prepare(&query, client.as_ref(), &stop));
                if stop.is_cancelled() {
                    return;
                }
                let rows = Arc::new(targets.iter().map(|t| t.row.clone()).collect::<Vec<_>>());
                let expected = rows.clone();
                let settings = path.clone();
                let path_for_read = path.clone();
                let readers = Reads::start_jobs(
                    &rows,
                    path.as_deref(),
                    move |i| context::verify(&expected[i], settings.clone()),
                    move |i, session, cancel| {
                        snapshot::read(
                            session,
                            cancel,
                            &targets[i],
                            &query,
                            path_for_read.as_deref(),
                            snapshot::Scope::Initial(scan.as_ref().map(|s| (s, i))),
                        )
                    },
                );
                let _ = tx.send(readers);
            })
            .map_err(|error| error.to_string())?;
        Ok(Self {
            started_at,
            text,
            stage: Stage::Preparing {
                preparation: Preparation {
                    readers: rx,
                    cancel: Some(cancel),
                },
                pending: (0..databases.len()).collect(),
            },
            databases,
        })
    }

    pub fn databases(&self) -> &[Database] {
        &self.databases
    }
    pub fn pending(&self) -> usize {
        match &self.stage {
            Stage::Preparing { pending, .. } | Stage::Reading { pending, .. } => pending.len(),
            Stage::Extending { .. } => 1,
            Stage::Finished => 0,
        }
    }

    /// Extend just one completed result. The original row, query and
    /// confirmed roles belong to this run. No provider is involved.
    pub fn search_fields(
        &mut self,
        index: usize,
        fields: Vec<Field>,
        settings: Option<&Path>,
    ) -> Result<(), String> {
        let Some(db) = self
            .databases
            .get_mut(index)
            .filter(|_| matches!(self.stage, Stage::Finished))
        else {
            return Err("Wait for the current search to finish.".into());
        };
        let Some(report) = &db.report else {
            return Err("Search this database again first.".into());
        };
        if fields.is_empty()
            || fields.len() > MAX_TEXT_READS
            || fields
                .iter()
                .enumerate()
                .any(|(i, field)| !report.omitted.contains(field) || fields[..i].contains(field))
        {
            return Err(format!("Choose 1 to {MAX_TEXT_READS} uncovered fields."));
        }
        let target = Target {
            row: db.row.clone(),
            mapping: report.applied_mapping.clone(),
            fields,
        };
        let expected = db.row.clone();
        let path = settings.map(Path::to_owned);
        let check_path = path.clone();
        let text = self.text.clone();
        let started_at = SystemTime::now();
        let pool = Reads::start_rows(
            [(index, &db.row)],
            settings,
            move |_| context::verify(&expected, check_path.clone()),
            move |_, session, cancel| {
                snapshot::read(
                    session,
                    cancel,
                    &target,
                    &text,
                    path.as_deref(),
                    snapshot::Scope::SelectedFields,
                )
            },
        )
        .map_err(|error| error.to_string())?;
        self.started_at = started_at;
        self.stage = Stage::Extending { index, pool };
        db.scope = Scope::SelectedFields;
        db.state = State::Waiting;
        Ok(())
    }

    pub fn searching_fields(&self) -> bool {
        matches!(self.stage, Stage::Extending { .. })
    }

    /// Nonblocking. Completed stores remain visible when another one fails.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        if let Stage::Preparing {
            preparation,
            pending,
        } = &mut self.stage
        {
            match preparation.readers.try_recv() {
                Ok(Ok(pool)) => {
                    preparation.cancel = None;
                    self.stage = Stage::Reading {
                        pool,
                        pending: std::mem::take(pending),
                    }
                }
                Err(TryRecvError::Empty) => return false,
                Ok(Err(error)) => return self.end(State::Failed(error.to_string())),
                Err(TryRecvError::Disconnected) => {
                    return self.end(State::Failed(SessionError::Closed.to_string()));
                }
            }
        }
        while let Stage::Reading { pool, .. } | Stage::Extending { pool, .. } = &self.stage {
            match pool.take() {
                Ok(Event::Started(i)) => {
                    if match &self.stage {
                        Stage::Reading { pending, .. } => pending.contains(&i),
                        Stage::Extending { index, .. } => *index == i,
                        _ => false,
                    } {
                        self.databases[i].state = State::Reading;
                    }
                }
                Ok(Event::Done(i, result)) => self.finish(i, result),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    return self.end(State::Failed(SessionError::Closed.to_string()));
                }
            }
            changed = true;
        }
        changed
    }

    /// A delayed watcher update may describe a writer that closed before
    /// this search. The reader independently checks the lock before opening.
    pub fn observe_writer(&mut self, index: usize, row: &Row) {
        if row.new_writer_since(self.started_at) {
            self.withdraw(index, true);
        }
    }

    /// A watcher can lose a selected store while its read is queued or
    /// running. Keep completed snapshots and ignore late worker events.
    pub fn withdraw(&mut self, index: usize, writer: bool) {
        let Some(db) = self.databases.get(index) else {
            return;
        };
        let error = if writer {
            SessionError::Locked {
                path: db.row.path.clone(),
            }
        } else {
            context::changed()
        };
        self.finish(index, Err(error));
    }

    fn finish(&mut self, index: usize, result: Result<Report, SessionError>) {
        match &mut self.stage {
            Stage::Preparing { pending, .. } | Stage::Reading { pending, .. } => {
                if !pending.remove(&index) {
                    return; // Already withdrawn or completed.
                }
                let db = &mut self.databases[index];
                db.state = match result {
                    Ok(report) => db.report.insert(report).state(),
                    Err(error) => State::from(error),
                };
                if !pending.is_empty() {
                    return;
                }
            }
            Stage::Extending { index: target, .. } if *target == index => {
                let db = &mut self.databases[index];
                db.state = match result {
                    Ok(report) => {
                        let previous = db.report.as_mut().expect("extending a completed report");
                        previous.extend_fields(report);
                        previous.state()
                    }
                    Err(error) => State::from(error),
                };
            }
            Stage::Extending { .. } | Stage::Finished => return,
        }
        self.stage = Stage::Finished;
    }

    fn end(&mut self, state: State) -> bool {
        match &self.stage {
            Stage::Extending { index, .. } => self.databases[*index].state = state,
            Stage::Preparing { pending, .. } | Stage::Reading { pending, .. } => {
                for &index in pending {
                    self.databases[index].state = state.clone();
                }
            }
            Stage::Finished => return false,
        }
        self.stage = Stage::Finished;
        true
    }

    pub fn stop(&mut self) {
        // The original report is already complete. A cancelled field
        // request must not add queued hits to it after the query changed.
        if !self.searching_fields() {
            self.poll();
        }
        // Dropping an extension cancels its own reader only.
        self.end(State::Stopped);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fleet::{Registry, Sources};
    use crate::session::{Location, Session};

    fn two_tasks() -> (tempfile::TempDir, Vec<Row>) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("first.rl");
        let db = relate::Database::open(path.to_str().unwrap()).unwrap();
        db.connect()
            .unwrap()
            .query("CREATE (:Task {title: 'export API', id: 'export API'})")
            .unwrap();
        db.checkpoint().unwrap();
        drop(db);
        std::fs::copy(&path, dir.path().join("second.rl")).unwrap();
        let rows = Registry::default()
            .scan(&Sources {
                watched_folders: vec![dir.path().to_owned()],
                ..Sources::default()
            })
            .rows;
        assert_eq!(rows.len(), 2);
        (dir, rows)
    }

    #[test]
    fn cancelled_extension_discards_queued_hits_and_only_changes_its_target() {
        let (_dir, rows) = two_tasks();
        let mut run = Run::start(
            rows.into_iter().map(Target::from).collect(),
            None,
            "export API",
        )
        .unwrap();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while run.pending() != 0 {
            assert!(std::time::Instant::now() < until);
            run.poll();
            std::thread::yield_now();
        }
        let field = Field::new("Task", "id");
        let first = run.databases[0].state.clone();
        let target = Target {
            row: run.databases[1].row.clone(),
            mapping: None,
            fields: vec![field.clone()],
        };
        let session = Session::open_snapshot(
            &crate::engine::RelateEngine,
            &Location::path(&target.row.path),
        )
        .unwrap();
        for stop in [true, false] {
            let late = snapshot::read(
                &session,
                &CancelToken::new(),
                &target,
                "export API",
                None,
                snapshot::Scope::SelectedFields,
            )
            .unwrap();
            assert_eq!(late.hits.len(), 1);
            let (events, updates) = mpsc::channel();
            run.stage = Stage::Extending {
                index: 1,
                pool: Reads::from_updates(updates),
            };
            run.databases[1].state = State::Waiting;
            events.send(Event::Started(1)).unwrap();
            events.send(Event::Done(1, Ok(late))).unwrap();
            run.withdraw(0, true);
            assert!(run.searching_fields());
            assert_eq!(run.pending(), 1);
            if stop {
                run.stop();
                assert_eq!(run.databases[1].state, State::Stopped);
            } else {
                run.withdraw(1, false);
                assert!(matches!(run.databases[1].state, State::Failed(_)));
            }
            let state = run.databases[1].state.clone();
            run.withdraw(1, true);
            assert!(!run.poll());
            assert!(!run.searching_fields());

            assert_eq!(run.pending(), 0);
            assert_eq!(run.databases[0].state, first);
            assert_eq!(run.databases[1].state, state);
            for db in &run.databases {
                let report = db.report.as_ref().unwrap();
                assert!(report.omitted.contains(&field));
                assert_eq!(report.hits[0].reasons.len(), 1);
            }
        }
    }

    #[test]
    fn stop_collects_queued_report_before_releasing_pending_read() {
        let (_dir, rows) = two_tasks();
        let session =
            Session::open_snapshot(&crate::engine::RelateEngine, &Location::path(&rows[0].path))
                .unwrap();
        let target = Target::from(rows[0].clone());
        let report = snapshot::read(
            &session,
            &CancelToken::new(),
            &target,
            "export API",
            None,
            snapshot::Scope::Initial(None),
        )
        .unwrap();
        let expected = report.state();

        let (events, updates) = mpsc::channel();
        events.send(Event::Started(0)).unwrap();
        events.send(Event::Done(0, Ok(report))).unwrap();
        events.send(Event::Started(1)).unwrap();
        let (prepared, readers) = mpsc::channel();
        prepared
            .send(Ok(Reads::from_updates(updates)))
            .ok()
            .unwrap();

        let (release, pending) = mpsc::channel();
        let late = thread::spawn(move || {
            pending.recv().unwrap();
            assert!(
                events
                    .send(Event::Done(1, Err(SessionError::Closed)))
                    .is_err()
            );
        });

        let mut run = Run {
            started_at: SystemTime::now(),
            text: "export API".into(),
            databases: rows
                .into_iter()
                .map(|row| Database {
                    scope: Scope::Initial,
                    row,
                    state: State::Waiting,
                    report: None,
                })
                .collect(),
            stage: Stage::Preparing {
                preparation: Preparation {
                    readers,
                    cancel: Some(CancelToken::new()),
                },
                pending: BTreeSet::from([0, 1]),
            },
        };
        let assert_stopped = |run: &Run| {
            assert_eq!(run.pending(), 0);
            let first = &run.databases()[0];
            assert_eq!(first.state, expected);
            assert_eq!(first.report.as_ref().unwrap().hits[0].passage, "export API");
            assert_eq!(run.databases()[1].state, State::Stopped);
            assert!(run.databases()[1].report.is_none());
        };
        run.stop();
        assert_stopped(&run);
        release.send(()).unwrap();
        late.join().unwrap();
        assert!(!run.poll());
        run.stop();
        assert_stopped(&run);
    }
}
