//! Compose stores that share an ontology name into one temporary graph with
//! provenance (docs/design/graph-composition). Each source is read in one
//! snapshot, by at most three readers, and never written. Every node and
//! relationship of the composed graph carries `rt_sources` (store letters)
//! and `rt_status` (`agreed`, `added` or `contradicted`). A property whose
//! values differ is left out and `rt_conflicts` holds a JSON object of each
//! value by store, for example `{"status":{"A":"approved","C":"superseded"}}`:
//! Relate stores no maps as property values.

mod example;
mod merge;
mod semantic;
mod write;

pub use example::Example;
pub use merge::{LabelQuorum, NAME_PROPERTY, NodeRef};
pub use semantic::{
    Approval, Candidate, Disclosed, Disclosure, Endpoint, StoreCandidates, Suggestion,
    accept_above, candidates, disclose, relocate,
};

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use tempfile::TempDir;

use super::{
    Row,
    compare::RANGE,
    content::Mapping,
    context::source_letters,
    read::{Event, Reads, wait},
};
use crate::engine::{Engine, EngineSession, RelateEngine};
use crate::ontology::{self, Document, DocumentMetadata};
use crate::operate::clone::{CloneError, ClonePlan, CloneReport, run_clone};
use crate::result::{self, Map, Value};
use crate::session::{CancelToken, Location, Params, RunOptions, Session, SessionError};
use merge::{Rules, StoreData, StoreNode, StoreRel};

/// Property names the composed graph reserves. A source that already uses
/// one is not composed.
pub const RESERVED: [&str; 3] = [SOURCES, STATUS, CONFLICTS];
pub const SOURCES: &str = "rt_sources";
pub const STATUS: &str = "rt_status";
pub const CONFLICTS: &str = "rt_conflicts";

/// Whether a database is composed: some node or relationship property of
/// its schema, catalog or result is named one of [`RESERVED`].
pub fn is_composed<'a>(property_names: impl IntoIterator<Item = &'a str>) -> bool {
    property_names.into_iter().any(|n| RESERVED.contains(&n))
}
/// Composing and opening stay within a few seconds up to this many nodes
/// per store (measured for v1). A larger store needs chosen labels.
pub const NODE_CAP_PER_STORE: u64 = 60_000;

const PAGE: i64 = 5_000;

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
    /// Matches the caller reviewed, merged as if their keys matched.
    pub matches: Vec<(NodeRef, NodeRef)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Exclusion {
    Reserved(Vec<String>),
    Locked,
    OverCap { nodes: u64 },
    Unreadable(SessionError),
}

impl Exclusion {
    pub fn reason(&self) -> String {
        match self {
            Self::Reserved(names) => format!(
                "The data already uses {}, which composition reserves.",
                names.join(", ")
            ),
            Self::Locked => "A writer holds this database. Close it, then preview again.".into(),
            Self::OverCap { nodes } => format!(
                "{nodes} nodes is over the limit of {NODE_CAP_PER_STORE} per database. Choose labels to compose."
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

/// Contents field mappings that compare each label's `name`, for the labels
/// each source composes: the candidates of semantic matching.
pub fn name_mappings(plan: &Plan, stores: &[StorePreview]) -> Vec<Vec<Mapping>> {
    plan.sources
        .iter()
        .zip(stores)
        .map(|(source, store)| {
            store
                .labels
                .iter()
                .filter(|l| source.labels.is_empty() || source.labels.contains(*l))
                .map(|label| Mapping {
                    label: label.clone(),
                    name: NAME_PROPERTY.into(),
                    ..Default::default()
                })
                .collect()
        })
        .collect()
}

/// Where a composed element came from: its store letters, its status and
/// each conflicting property's value by store letter.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Provenance {
    pub sources: Vec<String>,
    pub status: Option<String>,
    pub conflicts: Vec<(String, Vec<(String, String)>)>,
}

/// The provenance in a composed element's properties, or None when it has
/// no `rt_sources`.
pub fn provenance(props: &Map) -> Option<Provenance> {
    let Some(Value::List(letters)) = props.get(SOURCES) else {
        return None;
    };
    let text = |v: &Value| match v {
        Value::String(s) => Some(s.clone()),
        _ => None,
    };
    let conflicts = props
        .get(CONFLICTS)
        .and_then(text)
        .and_then(|json| serde_json::from_str::<serde_json::Map<_, _>>(&json).ok())
        .unwrap_or_default()
        .into_iter()
        .map(|(property, values)| {
            let values = values
                .as_object()
                .into_iter()
                .flatten()
                .map(|(letter, value)| {
                    let value = value
                        .as_str()
                        .map_or_else(|| value.to_string(), str::to_owned);
                    (letter.clone(), value)
                })
                .collect();
            (property, values)
        })
        .collect();
    Some(Provenance {
        sources: letters.iter().filter_map(text).collect(),
        status: props.get(STATUS).and_then(text),
        conflicts,
    })
}

/// The node and relationship ids of `graph` that store `letter` did not
/// contribute, for a canvas that shows one store's contribution.
pub fn not_from(graph: &result::Graph, letter: &str) -> (Vec<String>, Vec<String>) {
    let outside =
        |props: &Map| provenance(props).is_some_and(|p| !p.sources.iter().any(|s| s == letter));
    (
        graph
            .nodes
            .iter()
            .filter(|n| outside(&n.properties))
            .map(|n| n.id.to_string())
            .collect(),
        graph
            .relationships
            .iter()
            .filter(|r| outside(&r.properties))
            .map(|r| r.id.to_string())
            .collect(),
    )
}

/// What composing would read from one store, before anything is composed.
#[derive(Clone, Debug)]
pub struct StorePreview {
    pub letter: String,
    pub name: String,
    pub path: PathBuf,
    pub ontology: Option<DocumentMetadata>,
    /// Nodes of the chosen labels, or of every label.
    pub nodes: Option<u64>,
    /// Every node label the store holds, to choose from when it is over the cap.
    pub labels: Vec<String>,
    pub exclusion: Option<Exclusion>,
}

/// Blocking. Read each store's ontology, reserved names and size.
pub fn preview(
    plan: &Plan,
    settings: Option<&Path>,
    cancel: &CancelToken,
) -> Result<Vec<StorePreview>, String> {
    let reads = read_all(plan, settings, cancel, false)?;
    Ok(previews(plan, &reads))
}

/// A composed graph in a temporary directory store, removed on drop.
pub struct Composed {
    pub stores: Vec<StorePreview>,
    pub quorum: Vec<LabelQuorum>,
    checkpoints: Vec<(PathBuf, Option<u64>)>,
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

    /// Whether a source has checkpointed since it was read.
    pub fn is_stale(&self) -> bool {
        self.checkpoints.iter().any(|(path, read)| {
            !RelateEngine
                .checkpoint(&Location::path(path))
                .is_ok_and(|now| now == *read)
        })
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
) -> Result<Composed, String> {
    let mut reads = read_all(plan, settings, cancel, true)?;
    let stores = previews(plan, &reads);
    let mut rules = Rules::default();
    let mut data = Vec::new();
    let mut checkpoints = Vec::new();
    for (i, (store, read)) in stores.iter().zip(&mut reads).enumerate() {
        let Ok(read) = read else { continue };
        if store.exclusion.is_some() {
            continue;
        }
        if let Some(Ok(document)) = read.ontology.as_deref().map(Document::parse) {
            rules.add(document.model());
        }
        checkpoints.push((store.path.clone(), read.checkpoint));
        data.push((i, store.letter.clone(), std::mem::take(&mut read.data)));
    }
    if data.is_empty() {
        return Err("No selected database can be composed.".into());
    }
    let graph = merge::merge(&data, &rules, plan.quorum, &plan.matches);
    let folder = tempfile::Builder::new()
        .prefix("relatitor-compose-")
        .tempdir()
        .map_err(|e| e.to_string())?;
    let path = folder.path().join("composed");
    write::write(&path, &graph, cancel).map_err(|e| e.to_string())?;
    Ok(Composed {
        stores,
        quorum: graph.quorum,
        checkpoints,
        path,
        _folder: folder,
    })
}

struct Read {
    checkpoint: Option<u64>,
    ontology: Option<String>,
    reserved: Vec<String>,
    nodes: u64,
    labels: Vec<String>,
    data: StoreData,
}

fn read_all(
    plan: &Plan,
    settings: Option<&Path>,
    cancel: &CancelToken,
    with_data: bool,
) -> Result<Vec<Result<Read, SessionError>>, String> {
    if !RANGE.contains(&plan.sources.len()) {
        return Err("Choose two to eight databases to compose.".into());
    }
    let rows: Vec<Row> = plan.sources.iter().map(|s| s.row.clone()).collect();
    let labels: Vec<_> = plan.sources.iter().map(|s| s.labels.clone()).collect();
    let reads = Reads::start_jobs(
        &rows,
        settings,
        |_| Ok(()),
        move |i, session, cancel| {
            let checkpoint = RelateEngine.checkpoint(&session.store().location)?;
            let labels = labels[i].clone();
            let pending = session
                .submit(move |engine, cancel| read_store(engine, &labels, with_data, cancel));
            Ok(Read {
                checkpoint,
                ..wait(pending, cancel)?
            })
        },
    )
    .map_err(|e| format!("Could not start reading. {e}"))?;
    let mut results: Vec<_> = (0..rows.len()).map(|_| None).collect();
    while let Some(event) = reads.wait(cancel).map_err(|e| e.to_string())? {
        if let Event::Done(i, result) = event {
            results[i] = Some(result);
        }
    }
    Ok(results
        .into_iter()
        .map(|r| {
            r.unwrap_or(Err(SessionError::Engine {
                message: "The reader ended without a result.".into(),
            }))
        })
        .collect())
}

fn previews(plan: &Plan, reads: &[Result<Read, SessionError>]) -> Vec<StorePreview> {
    plan.sources
        .iter()
        .zip(reads)
        .enumerate()
        .map(|(i, (source, read))| {
            let (ontology, nodes, exclusion) = match read {
                Err(SessionError::Locked { .. }) => (None, None, Some(Exclusion::Locked)),
                Err(error) => (None, None, Some(Exclusion::Unreadable(error.clone()))),
                Ok(read) => {
                    let ontology = read
                        .ontology
                        .as_deref()
                        .and_then(|yaml| Document::parse(yaml).ok())
                        .map(|d| d.metadata());
                    let exclusion = if !read.reserved.is_empty() {
                        Some(Exclusion::Reserved(read.reserved.clone()))
                    } else if read.nodes > NODE_CAP_PER_STORE {
                        Some(Exclusion::OverCap { nodes: read.nodes })
                    } else {
                        None
                    };
                    (ontology, Some(read.nodes), exclusion)
                }
            };
            StorePreview {
                letter: source_letters(i),
                name: source.row.name(),
                path: source.row.path.clone(),
                ontology,
                nodes,
                labels: read.as_ref().map(|r| r.labels.clone()).unwrap_or_default(),
                exclusion,
            }
        })
        .collect()
}

/// One snapshot: every statement runs on the same session job.
fn read_store(
    engine: &mut dyn EngineSession,
    labels: &BTreeSet<String>,
    with_data: bool,
    cancel: &CancelToken,
) -> Result<Read, SessionError> {
    let options = RunOptions::background();
    let ontology = ontology::read(engine, &options, cancel)?;
    let mut run = |statement: &str, mut params: Params| {
        params.insert("all".into(), Value::Boolean(labels.is_empty()));
        params.insert(
            "labels".into(),
            Value::List(labels.iter().cloned().map(Value::String).collect()),
        );
        Ok::<_, SessionError>(engine.run(statement, &params, &options, cancel)?.rows)
    };
    let reserved = Value::List(RESERVED.map(|n| Value::String(n.into())).to_vec());
    let mut clashes = BTreeSet::new();
    for statement in [
        "MATCH (n) UNWIND keys(n) AS k WITH DISTINCT k WHERE k IN $reserved RETURN k LIMIT 3",
        "MATCH ()-[n]->() UNWIND keys(n) AS k WITH DISTINCT k WHERE k IN $reserved RETURN k LIMIT 3",
    ] {
        let rows = run(
            statement,
            Params::from([("reserved".into(), reserved.clone())]),
        )?;
        clashes.extend(rows.into_iter().flatten().filter_map(|v| match v {
            Value::String(name) => Some(name),
            _ => None,
        }));
    }
    let count = run(
        &format!("MATCH (n) WHERE {} RETURN count(n)", filter("n")),
        Params::new(),
    )?;
    let nodes = match count.first().and_then(|row| row.first()) {
        Some(Value::Integer(n)) => *n as u64,
        _ => return Err(unexpected()),
    };
    let labels = run(
        "MATCH (n) UNWIND labels(n) AS l RETURN DISTINCT l ORDER BY l LIMIT 1000",
        Params::new(),
    )?
    .into_iter()
    .flatten()
    .filter_map(|v| match v {
        Value::String(label) => Some(label),
        _ => None,
    })
    .collect();
    let mut data = StoreData::default();
    if with_data && clashes.is_empty() && nodes <= NODE_CAP_PER_STORE {
        let node_query = format!(
            "MATCH (n) WHERE {} RETURN id(n), labels(n), properties(n) \
             ORDER BY id(n) SKIP $offset LIMIT $limit",
            filter("n")
        );
        let rel_query = format!(
            "MATCH (a)-[r]->(b) WHERE {} AND {} RETURN id(a), type(r), id(b), properties(r) \
             ORDER BY id(r) SKIP $offset LIMIT $limit",
            filter("a"),
            filter("b")
        );
        for statement in [node_query, rel_query] {
            let mut offset = 0;
            loop {
                let params = Params::from([
                    ("offset".into(), Value::Integer(offset)),
                    ("limit".into(), Value::Integer(PAGE)),
                ]);
                let rows = run(&statement, params)?;
                let count = rows.len() as i64;
                for row in rows {
                    decode(&mut data, row)?;
                }
                if count < PAGE {
                    break;
                }
                offset += PAGE;
            }
        }
    }
    Ok(Read {
        checkpoint: None,
        ontology,
        reserved: clashes.into_iter().collect(),
        nodes,
        labels,
        data,
    })
}

/// `$all`, or the node has one of `$labels`.
fn filter(node: &str) -> String {
    format!("($all OR any(l IN labels({node}) WHERE l IN $labels))")
}

fn decode(data: &mut StoreData, row: Vec<Value>) -> Result<(), SessionError> {
    match <[Value; 3]>::try_from(row) {
        Ok([Value::Integer(id), Value::List(labels), Value::Map(props)]) => {
            let labels = labels
                .into_iter()
                .map(|l| match l {
                    Value::String(s) => Ok(s),
                    _ => Err(unexpected()),
                })
                .collect::<Result<_, _>>()?;
            data.nodes.push(StoreNode { id, labels, props });
        }
        Ok(_) => return Err(unexpected()),
        Err(row) => match <[Value; 4]>::try_from(row) {
            Ok(
                [
                    Value::Integer(start),
                    Value::String(kind),
                    Value::Integer(end),
                    Value::Map(props),
                ],
            ) => data.rels.push(StoreRel {
                start,
                kind,
                end,
                props,
            }),
            _ => return Err(unexpected()),
        },
    }
    Ok(())
}

fn unexpected() -> SessionError {
    SessionError::Engine {
        message: "Unexpected row while reading a database to compose.".into(),
    }
}
