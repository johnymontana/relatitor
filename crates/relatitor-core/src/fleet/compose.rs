//! Compose stores that share an ontology name into one temporary graph with
//! provenance (docs/design/graph-composition). Each source is read in one
//! snapshot, by at most three readers, and never written. Every node and
//! relationship of the composed graph carries `rt_sources` (store letters)
//! and `rt_status`, and `rt_conflicts` when values differ: the names, their
//! meanings and their reader are in [`crate::graph::provenance`].

mod conflicts;
mod example;
mod explain;
mod fields;
mod merge;
mod semantic;
#[cfg(test)]
mod tests;
mod write;

pub use crate::graph::provenance::{
    CONFLICTS, Provenance, ProvenanceError, RESERVED, SOURCES, STATUS, Status, contributed_by,
    provenance,
};
pub use conflicts::{Conflict, ConflictKind};
pub use example::Example;
pub use explain::{MatchReason, Target, TargetConflict};
pub use fields::{FieldEvidence, FieldState};
pub use merge::{LabelQuorum, NAME_PROPERTY, NodeRef};
pub use semantic::{
    Approval, Candidate, Disclosed, Disclosure, Endpoint, StoreCandidates, Suggestion,
    accept_above, candidates, disclose,
};

use std::collections::BTreeSet;
use std::fmt;
use std::path::{Path, PathBuf};

use tempfile::TempDir;

use super::{
    Row,
    compare::RANGE,
    context::source_letters,
    read::{Event, Reads, Source as ReviewedSource, wait},
};
use crate::engine::{Engine, EngineSession, RelateEngine};
use crate::ontology::{self, Document, DocumentMetadata, Problem};
use crate::operate::clone::{CloneError, ClonePlan, CloneReport, run_clone};
use crate::result::Value;
use crate::session::{CancelToken, Location, Params, RunOptions, Session, SessionError};
use crate::store::FileId;
use merge::{Rules, Store, StoreData, StoreNode, StoreRel};

/// Composing and opening stay within a few seconds up to this many nodes
/// per store (measured for v1). A larger store needs chosen labels.
pub const NODE_CAP_PER_STORE: u64 = 60_000;

/// One selected store, and the labels to compose from it (empty: all).
#[derive(Clone, Debug)]
pub struct Source {
    pub row: Row,
    pub labels: BTreeSet<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub sources: Vec<Source>,
    /// How many stores make an element agreed. `None`: every composed store.
    pub quorum: Option<usize>,
    /// Matches the user accepted, found by source file, label and name in
    /// the same read that composes, then merged as if their keys matched.
    pub matches: Vec<AcceptedMatch>,
}

/// A semantic suggestion the user accepted. Ends are ordered so that
/// `left.path < right.path`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptedMatch {
    pub label: String,
    pub left: MatchEnd,
    pub right: MatchEnd,
}

impl AcceptedMatch {
    /// A fresh approval can replace an earlier review of these exact texts
    /// and paths. To check whether a suggestion is already approved, use
    /// equality, which also checks both file identities.
    pub fn same_pair(&self, other: &Self) -> bool {
        self.label == other.label
            && self.left.path == other.left.path
            && self.left.text == other.left.text
            && self.right.path == other.right.path
            && self.right.text == other.right.text
    }
}

/// One end of an accepted match. A store at the same path with the same
/// names cannot inherit a previous file's approvals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchEnd {
    pub path: PathBuf,
    pub text: String,
    pub(crate) file_id: Option<FileId>,
}

impl MatchEnd {
    /// Keep the identity at review time, even if the path changes before save.
    pub fn reviewed(row: &Row, text: impl Into<String>) -> Self {
        Self {
            path: row.path.clone(),
            text: text.into(),
            file_id: row.context.file_id(),
        }
    }
}

/// Why composing or previewing failed as a whole. A store that cannot be
/// read is an [`Exclusion`] instead.
#[derive(Debug)]
pub enum ComposeError {
    /// Not two to eight sources.
    SourceCount,
    /// The selection spans ontology groups or only part of it was checked.
    MixedGroups,
    /// The readers could not be started.
    Start(std::io::Error),
    /// Reading was cancelled or stopped.
    Read(SessionError),
    /// Every source was excluded.
    NothingToCompose,
    /// The temporary folder could not be made.
    Folder(std::io::Error),
    /// The composed store could not be written.
    Write(SessionError),
}

impl fmt::Display for ComposeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SourceCount => f.write_str("Choose two to eight databases to compose."),
            Self::MixedGroups => f.write_str("Choose databases from one checked ontology group."),
            Self::Start(e) => write!(f, "Could not start reading. {e}"),
            Self::Read(e) => write!(f, "{e}"),
            Self::NothingToCompose => f.write_str("No selected database can be composed."),
            Self::Folder(e) => write!(f, "Could not make a temporary folder. {e}"),
            Self::Write(e) => write!(f, "Could not write the composed graph. {e}"),
        }
    }
}

impl std::error::Error for ComposeError {}

#[derive(Clone, Debug, PartialEq)]
pub enum Exclusion {
    SameFile {
        first: String,
    },
    GroupChanged,
    Reserved(Vec<String>),
    Locked,
    OverCap {
        nodes: u64,
    },
    /// The stored ontology does not parse.
    Ontology(Vec<Problem>),
    Unreadable(SessionError),
}

impl Exclusion {
    pub fn reason(&self) -> String {
        match self {
            Self::SameFile { first } => format!("Same database as {first}. It gets one vote."),
            Self::GroupChanged => "The stored ontology name changed. Check the group again.".into(),
            Self::Reserved(names) => format!(
                "The data already uses {}, which composition reserves.",
                names.join(", ")
            ),
            Self::Locked => "A writer holds this database. Close it, then preview again.".into(),
            Self::OverCap { nodes } => format!(
                "{nodes} nodes is over the limit of {NODE_CAP_PER_STORE} per database. Choose labels to compose."
            ),
            Self::Ontology(problems) => format!(
                "The stored ontology could not be read: {}",
                problems
                    .iter()
                    .map(|p| p.message.as_str())
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
            Self::Unreadable(error) => error.to_string(),
        }
    }
}

/// The cached ontology name that every row shares, when there are two to
/// eight rows: only one ontology-name group can be composed.
pub fn shared_ontology(rows: &[Row]) -> Option<&str> {
    let (first, rest) = rows.split_first()?;
    let name = first.context.group_name()?;
    (RANGE.contains(&rows.len()) && rest.iter().all(|r| r.context.group_name() == Some(name)))
        .then_some(name)
}

/// The store a preview describes.
#[derive(Clone, Debug, PartialEq)]
pub struct SourceStore {
    pub letter: String,
    pub name: String,
    pub path: PathBuf,
}

/// What one store's read found before any data was read.
#[derive(Clone, Debug, PartialEq)]
pub struct Survey {
    /// `None` when there is no stored ontology, or it does not parse.
    pub ontology: Option<DocumentMetadata>,
    /// Nodes of the chosen labels, or of every label.
    pub nodes: u64,
    /// Node labels the store holds, to choose from when it is over the cap.
    pub labels: Vec<String>,
    /// The store holds more than [`MAX_LABELS`] labels; the rest are not listed.
    pub labels_cut: bool,
}

/// What composing would read from one store, before anything is composed.
#[derive(Clone, Debug)]
pub enum StorePreview {
    Readable {
        store: SourceStore,
        survey: Survey,
    },
    /// Left out of composing. The survey is there when the store was read.
    Excluded {
        store: SourceStore,
        exclusion: Exclusion,
        survey: Option<Survey>,
    },
}

impl StorePreview {
    pub fn store(&self) -> &SourceStore {
        match self {
            Self::Readable { store, .. } | Self::Excluded { store, .. } => store,
        }
    }

    pub fn survey(&self) -> Option<&Survey> {
        match self {
            Self::Readable { survey, .. } => Some(survey),
            Self::Excluded { survey, .. } => survey.as_ref(),
        }
    }

    pub fn exclusion(&self) -> Option<&Exclusion> {
        match self {
            Self::Readable { .. } => None,
            Self::Excluded { exclusion, .. } => Some(exclusion),
        }
    }
}

/// Blocking. Read each store's ontology, reserved names and size.
pub fn preview(
    plan: &Plan,
    settings: Option<&Path>,
    cancel: &CancelToken,
) -> Result<Vec<StorePreview>, ComposeError> {
    let reads = read_all(plan, settings, cancel, |_, _, _, _| Ok(()))?;
    Ok(reads.into_iter().map(|r| r.preview).collect())
}

/// Whether the sources have checkpointed since they were read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Staleness {
    Unchanged,
    Changed,
    /// A source could not be checked, and none has changed.
    Unknown,
}

/// A composed graph in a temporary directory store, removed on drop.
pub struct Composed {
    pub stores: Vec<StorePreview>,
    pub quorum: Vec<LabelQuorum>,
    /// Accepted matches with an end no longer found by its name.
    pub missing: Vec<AcceptedMatch>,
    explanations: explain::Explanations,
    checkpoints: Vec<(ReviewedSource, Option<u64>)>,
    path: PathBuf,
    _folder: TempDir,
}

impl Composed {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn open(&self) -> Result<Session, SessionError> {
        Session::open_snapshot(&RelateEngine, &Location::path(&self.path))
    }

    /// Whether a source has checkpointed since it was read. A source whose
    /// checkpoint cannot be read is unknown, not changed.
    pub fn is_stale(&self) -> Staleness {
        let mut staleness = Staleness::Unchanged;
        for (source, read) in &self.checkpoints {
            if source.verify().is_err() {
                staleness = Staleness::Unknown;
                continue;
            }
            match RelateEngine.checkpoint(&Location::path(&source.path)) {
                Ok(now) if now == *read => {}
                Ok(_) => return Staleness::Changed,
                Err(_) => staleness = Staleness::Unknown,
            }
        }
        staleness
    }

    /// Blocking. Copy to a new store, such as a `.rl` file, and count both.
    pub fn save(&self, target: &Path) -> Result<CloneReport, CloneError> {
        let plan = ClonePlan {
            source: self.path.clone(),
            target: target.to_owned(),
            format: None,
        };
        run_clone(&RelateEngine, &plan)
    }
}

/// Blocking. Read every store that the preview admits, match and classify
/// their elements, then write and checkpoint the composed store.
pub fn compose(
    plan: &Plan,
    settings: Option<&Path>,
    cancel: &CancelToken,
) -> Result<Composed, ComposeError> {
    let reads = read_all(plan, settings, cancel, read_data)?;
    let mut rules = Rules::default();
    let mut sources = Vec::new();
    let mut checkpoints = Vec::new();
    let mut stores = Vec::new();
    for (index, read) in reads.into_iter().enumerate() {
        if let Some(admitted) = read.admitted {
            if let Some(document) = &admitted.document {
                rules.add(document.model());
            }
            let source = read.preview.store();
            let reviewed = ReviewedSource::from(&plan.sources[index].row);
            checkpoints.push((reviewed.clone(), admitted.checkpoint));
            sources.push(Store {
                index,
                letter: source.letter.clone(),
                source: reviewed,
                data: admitted.data,
            });
        }
        stores.push(read.preview);
    }
    if sources.is_empty() {
        return Err(ComposeError::NothingToCompose);
    }
    let graph = merge::merge(&sources, &rules, plan);
    let folder = tempfile::Builder::new()
        .prefix("relatitor-compose-")
        .tempdir()
        .map_err(ComposeError::Folder)?;
    let path = folder.path().join("composed");
    let explanations = write::write(&path, graph.nodes, graph.rels, graph.explanations, cancel)
        .map_err(ComposeError::Write)?;
    Ok(Composed {
        stores,
        quorum: graph.quorum,
        missing: graph.missing,
        explanations,
        checkpoints,
        path,
        _folder: folder,
    })
}

/// The labels to read from one store: every label when none are chosen.
#[derive(Clone, Debug)]
pub(super) struct LabelFilter(Vec<String>);

impl LabelFilter {
    fn of(labels: &BTreeSet<String>) -> Self {
        Self(labels.iter().cloned().collect())
    }

    /// `$all`, or `node` has one of `$labels`.
    fn on(node: &str) -> String {
        format!("($all OR any(l IN labels({node}) WHERE l IN $labels))")
    }

    fn params(&self) -> Params {
        Params::from([
            ("all".into(), Value::Boolean(self.0.is_empty())),
            (
                "labels".into(),
                Value::List(self.0.iter().cloned().map(Value::String).collect()),
            ),
        ])
    }
}

/// Reads one admitted store's data in the snapshot that surveyed it: the
/// store's plan position, and its filter.
type DataRead<T> =
    fn(&mut dyn EngineSession, &LabelFilter, usize, &CancelToken) -> Result<T, SessionError>;

/// One store's read: its preview, and its data when it was admitted.
struct Read<T> {
    preview: StorePreview,
    admitted: Option<Admitted<T>>,
}

struct Admitted<T> {
    checkpoint: Option<u64>,
    document: Option<Document>,
    data: T,
}

/// What one snapshot of a store gave: the survey, and the data or why the
/// store is excluded.
struct Surveyed<T> {
    survey: Survey,
    document: Option<Document>,
    data: Result<T, Exclusion>,
}

/// Blocking. Survey each source in one snapshot, at most three at a time,
/// decide its exclusion once, and read the admitted ones' data with `data`.
fn read_all<T: Send + 'static>(
    plan: &Plan,
    settings: Option<&Path>,
    cancel: &CancelToken,
    data: DataRead<T>,
) -> Result<Vec<Read<T>>, ComposeError> {
    if !RANGE.contains(&plan.sources.len()) {
        return Err(ComposeError::SourceCount);
    }
    let rows: Vec<Row> = plan.sources.iter().map(|s| s.row.clone()).collect();
    let group = shared_ontology(&rows).map(str::to_owned);
    if group.is_none() && rows.iter().any(|r| r.context.group_name().is_some()) {
        return Err(ComposeError::MixedGroups);
    }
    let filters: Vec<_> = plan
        .sources
        .iter()
        .map(|s| LabelFilter::of(&s.labels))
        .collect();
    // A registry can contain two different paths to one file. Only the first
    // occurrence may contribute text, matches, coverage, or a vote.
    let duplicates: Vec<_> = rows
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let file = row.context.file_id()?;
            rows[..i]
                .iter()
                .position(|prior| prior.context.file_id() == Some(file))
        })
        .collect();
    let distinct = rows
        .iter()
        .enumerate()
        .filter(|(i, _)| duplicates[*i].is_none());
    let reads = Reads::reviewed_rows(distinct, settings, move |i, session, cancel| {
        let checkpoint = RelateEngine.checkpoint(&session.store().location)?;
        let filter = filters[i].clone();
        let group = group.clone();
        let pending = session.submit(move |engine, cancel| {
            survey(engine, &filter, i, data, group.as_deref(), cancel)
        });
        Ok((checkpoint, wait(pending, cancel)?))
    })
    .map_err(ComposeError::Start)?;
    let mut results: Vec<_> = (0..rows.len()).map(|_| None).collect();
    while let Some(event) = reads.wait(cancel).map_err(ComposeError::Read)? {
        if let Event::Done(i, result) = event {
            results[i] = Some(result);
        }
    }
    let reads: Vec<_> = results
        .into_iter()
        .zip(&plan.sources)
        .enumerate()
        .map(|(i, (result, source))| {
            let store = SourceStore {
                letter: source_letters(i),
                name: source.row.name(),
                path: source.row.path.clone(),
            };
            if let Some(first) = duplicates[i] {
                return Read {
                    preview: StorePreview::Excluded {
                        store,
                        exclusion: Exclusion::SameFile {
                            first: source_letters(first),
                        },
                        survey: None,
                    },
                    admitted: None,
                };
            }
            let result = result.unwrap_or(Err(SessionError::Engine {
                message: "The reader ended without a result.".into(),
            }));
            read_of(store, result)
        })
        .collect();
    // Plans built from a fresh scan have no cached group. Check their
    // snapshots together before returning even the candidate texts.
    let groups: BTreeSet<_> = reads
        .iter()
        .filter_map(|r| r.admitted.as_ref())
        .map(|a| a.document.as_ref().map(|doc| doc.model().name.trim()))
        .collect();
    if groups.len() > 1 {
        return Err(ComposeError::MixedGroups);
    }
    Ok(reads)
}

fn read_of<T>(
    store: SourceStore,
    result: Result<(Option<u64>, Surveyed<T>), SessionError>,
) -> Read<T> {
    let excluded = |exclusion, survey| Read {
        preview: StorePreview::Excluded {
            store: store.clone(),
            exclusion,
            survey,
        },
        admitted: None,
    };
    match result {
        Err(SessionError::Locked { .. }) => excluded(Exclusion::Locked, None),
        Err(error) => excluded(Exclusion::Unreadable(error), None),
        Ok((
            _,
            Surveyed {
                survey,
                data: Err(exclusion),
                ..
            },
        )) => excluded(exclusion, Some(survey)),
        Ok((
            checkpoint,
            Surveyed {
                survey,
                document,
                data: Ok(data),
            },
        )) => Read {
            preview: StorePreview::Readable {
                store: store.clone(),
                survey,
            },
            admitted: Some(Admitted {
                checkpoint,
                document,
                data,
            }),
        },
    }
}

/// One snapshot: every statement runs on the same session job.
fn survey<T>(
    engine: &mut dyn EngineSession,
    filter: &LabelFilter,
    store: usize,
    data: DataRead<T>,
    group: Option<&str>,
    cancel: &CancelToken,
) -> Result<Surveyed<T>, SessionError> {
    let yaml = ontology::read(engine, &RunOptions::background(), cancel)?;
    let reserved = reserved_clashes(engine, cancel)?;
    let nodes = node_count(engine, filter, cancel)?;
    let (labels, labels_cut) = labels(engine, cancel)?;
    let document = yaml.map(Document::parse).transpose();
    let exclusion = match &document {
        Err(problems) => Some(Exclusion::Ontology(problems.clone())),
        Ok(doc)
            if group.is_some_and(|expected| {
                doc.as_ref()
                    .is_none_or(|doc| doc.model().name.trim() != expected)
            }) =>
        {
            Some(Exclusion::GroupChanged)
        }
        Ok(_) if !reserved.is_empty() => Some(Exclusion::Reserved(reserved)),
        Ok(_) if nodes > NODE_CAP_PER_STORE => Some(Exclusion::OverCap { nodes }),
        Ok(_) => None,
    };
    let document = document.ok().flatten();
    let survey = Survey {
        ontology: document.as_ref().map(Document::metadata),
        nodes,
        labels,
        labels_cut,
    };
    let data = match exclusion {
        Some(exclusion) => Err(exclusion),
        None => Ok(data(engine, filter, store, cancel)?),
    };
    Ok(Surveyed {
        survey,
        document,
        data,
    })
}

fn run(
    engine: &mut dyn EngineSession,
    statement: &str,
    params: &Params,
    cancel: &CancelToken,
) -> Result<Vec<Vec<Value>>, SessionError> {
    Ok(engine
        .run(statement, params, &RunOptions::background(), cancel)?
        .rows)
}

/// The reserved property names the store's data already uses.
fn reserved_clashes(
    engine: &mut dyn EngineSession,
    cancel: &CancelToken,
) -> Result<Vec<String>, SessionError> {
    let reserved = Value::List(RESERVED.map(|n| Value::String(n.into())).to_vec());
    let params = Params::from([("reserved".into(), reserved)]);
    let mut clashes = BTreeSet::new();
    for statement in [
        "MATCH (n) UNWIND keys(n) AS k WITH DISTINCT k WHERE k IN $reserved RETURN k LIMIT 3",
        "MATCH ()-[n]->() UNWIND keys(n) AS k WITH DISTINCT k WHERE k IN $reserved RETURN k LIMIT 3",
    ] {
        for row in run(engine, statement, &params, cancel)? {
            clashes.insert(one_string(row)?);
        }
    }
    Ok(clashes.into_iter().collect())
}

/// Nodes of the filter's labels.
fn node_count(
    engine: &mut dyn EngineSession,
    filter: &LabelFilter,
    cancel: &CancelToken,
) -> Result<u64, SessionError> {
    let statement = format!("MATCH (n) WHERE {} RETURN count(n)", LabelFilter::on("n"));
    match run(engine, &statement, &filter.params(), cancel)?.as_slice() {
        [row] => match row.as_slice() {
            [Value::Integer(n)] => u64::try_from(*n).map_err(|_| unexpected()),
            _ => Err(unexpected()),
        },
        _ => Err(unexpected()),
    }
}

/// The labels listed in a preview, at most.
pub const MAX_LABELS: usize = 1_000;

/// The store's node labels in order, and whether more than [`MAX_LABELS`]
/// were left out.
fn labels(
    engine: &mut dyn EngineSession,
    cancel: &CancelToken,
) -> Result<(Vec<String>, bool), SessionError> {
    let params = Params::from([("limit".into(), Value::Integer(MAX_LABELS as i64 + 1))]);
    let mut labels = run(
        engine,
        "MATCH (n) UNWIND labels(n) AS l RETURN DISTINCT l ORDER BY l LIMIT $limit",
        &params,
        cancel,
    )?
    .into_iter()
    .map(one_string)
    .collect::<Result<Vec<_>, _>>()?;
    let cut = labels.len() > MAX_LABELS;
    labels.truncate(MAX_LABELS);
    Ok((labels, cut))
}

fn one_string(row: Vec<Value>) -> Result<String, SessionError> {
    match <[Value; 1]>::try_from(row) {
        Ok([Value::String(text)]) => Ok(text),
        _ => Err(unexpected()),
    }
}

const PAGE: i64 = 5_000;

/// Runs `statement`, which ends before its `SKIP`, page by page with
/// `params`, handing each row to `each`.
fn paged(
    engine: &mut dyn EngineSession,
    statement: &str,
    mut params: Params,
    cancel: &CancelToken,
    mut each: impl FnMut(Vec<Value>) -> Result<(), SessionError>,
) -> Result<(), SessionError> {
    let statement = format!("{statement} SKIP $offset LIMIT $limit");
    params.insert("limit".into(), Value::Integer(PAGE));
    let mut offset = 0;
    loop {
        params.insert("offset".into(), Value::Integer(offset));
        let rows = run(engine, &statement, &params, cancel)?;
        let count = rows.len() as i64;
        for row in rows {
            each(row)?;
        }
        if count < PAGE {
            return Ok(());
        }
        offset += PAGE;
    }
}

/// Every node and relationship of the filter's labels.
fn read_data(
    engine: &mut dyn EngineSession,
    filter: &LabelFilter,
    _store: usize,
    cancel: &CancelToken,
) -> Result<StoreData, SessionError> {
    let mut data = StoreData::default();
    let nodes = format!(
        "MATCH (n) WHERE {} RETURN id(n), labels(n), properties(n) ORDER BY id(n)",
        LabelFilter::on("n")
    );
    paged(engine, &nodes, filter.params(), cancel, |row| {
        data.nodes.push(decode_node(row)?);
        Ok(())
    })?;
    let rels = format!(
        "MATCH (a)-[r]->(b) WHERE {} AND {} RETURN id(a), type(r), id(b), properties(r) \
         ORDER BY id(r)",
        LabelFilter::on("a"),
        LabelFilter::on("b")
    );
    paged(engine, &rels, filter.params(), cancel, |row| {
        data.rels.push(decode_rel(row)?);
        Ok(())
    })?;
    Ok(data)
}

fn decode_node(row: Vec<Value>) -> Result<StoreNode, SessionError> {
    let Ok([Value::Integer(id), Value::List(labels), Value::Map(props)]) =
        <[Value; 3]>::try_from(row)
    else {
        return Err(unexpected());
    };
    let labels = labels
        .into_iter()
        .map(|l| match l {
            Value::String(s) => Ok(s),
            _ => Err(unexpected()),
        })
        .collect::<Result<_, _>>()?;
    Ok(StoreNode { id, labels, props })
}

fn decode_rel(row: Vec<Value>) -> Result<StoreRel, SessionError> {
    let Ok(
        [
            Value::Integer(start),
            Value::String(kind),
            Value::Integer(end),
            Value::Map(props),
        ],
    ) = <[Value; 4]>::try_from(row)
    else {
        return Err(unexpected());
    };
    Ok(StoreRel {
        start,
        kind,
        end,
        props,
    })
}

fn unexpected() -> SessionError {
    SessionError::Engine {
        message: "Unexpected row while reading a database to compose.".into(),
    }
}
