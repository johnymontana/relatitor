//! Find similar (issue #52): a node's nearest neighbours through a vector
//! index (ADR-0019, ADR-0027).
//!
//! The inspector offers it when one of the node's labels has a vector index
//! ([`vector_indexes_for`]). The search runs the node's own vector against
//! the index with `db.index.vector.queryNodes`, in one statement,
//! [`FIND_SIMILAR`], with every value a parameter: the node's id, the index
//! name, the property and the counts. The node itself is left out of the
//! hits, so the index is asked for one more than the person wants.
//!
//! Why the procedure and not the `SEARCH` clause: Relate 1.6.0 marks
//! `db.index.vector.queryNodes` deprecated in favour of `SEARCH`, but `SEARCH`
//! needs the index name written into the statement (`VECTOR INDEX name`),
//! which a parameter cannot give. The procedure takes the name as a parameter,
//! so the statement stays a constant. Both give the same hits and scores on
//! the `vectors` fixture.
//!
//! The count is bounded by [`MAX_NEIGHBOURS`], the statement has a `LIMIT`,
//! and it runs as a background read with the default timeout and the
//! session's safe mode ([`find_similar`]); the statement passes safe mode.
//! Relate's vector indexes are exact scans, so the time grows with the number
//! of indexed vectors (ADR-0027): the app shows a progress line and Stop.
//!
//! Scores are on Relate's rebounded cosine scale, `(cos + 1) / 2`
//! ([`SCORE_SCALE_NOTE`]). An all-zero vector has no direction: the index
//! returns no hits for it, and leaves it out of every other search. A sparse
//! one gives hits that say little. [`vector_warning`] says which, with the
//! rules of the vector badges (`crate::vectors`).

use crate::catalog::{Catalog, EntityKind, IndexKind};
use crate::graph::result_view::caption_keys;
use crate::result::{self, Graph, Node, Value};
use crate::session::{Params, Pending, RunOptions, Session, SessionError};
use crate::vectors::{self, VectorBadge, VectorData};

/// How many neighbours a search asks for at first.
pub const DEFAULT_NEIGHBOURS: usize = 10;

/// The most neighbours one search can ask for.
pub const MAX_NEIGHBOURS: usize = 100;

/// The counts the stepper moves between.
pub const NEIGHBOUR_STEPS: [usize; 6] = [5, 10, 20, 50, 75, MAX_NEIGHBOURS];

/// The line under the hits that says what a score means (ADR-0019).
pub const SCORE_SCALE_NOTE: &str =
    "Scores are Relate's rebounded cosine: 1.0 is identical, 0.5 is orthogonal, 0 is opposite.";

/// The statement a search runs. `$k` is one more than `$limit`, so the node
/// itself, which the index finds first, can be left out.
pub const FIND_SIMILAR: &str = "MATCH (n) WHERE id(n) = $id WITH n LIMIT 1 \
CALL db.index.vector.queryNodes($index, $k, n[$property]) YIELD node, score \
WITH node, score WHERE id(node) <> $id \
RETURN node, score ORDER BY score DESC, id(node) LIMIT $limit";

/// A vector index a node can be searched through.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct VectorIndexChoice {
    /// The index's name.
    pub index: String,
    /// The label it covers, one of the node's.
    pub label: String,
    /// The property it indexes.
    pub property: String,
}

impl VectorIndexChoice {
    /// How the picker names it: `item_embedding · Item.embedding`.
    pub fn title(&self) -> String {
        format!("{} · {}.{}", self.index, self.label, self.property)
    }
}

/// The node vector indexes on any of `labels`, sorted by index name. Empty
/// when there is none, and for a cold catalog, which lists no index.
pub fn vector_indexes_for(catalog: &Catalog, labels: &[String]) -> Vec<VectorIndexChoice> {
    let mut choices: Vec<VectorIndexChoice> = catalog
        .indexes
        .iter()
        .filter(|index| index.kind == IndexKind::Vector && index.entity == EntityKind::Node)
        .filter_map(|index| {
            let label = index
                .labels_or_types
                .iter()
                .find(|label| labels.contains(label))?;
            let property = index.properties.first()?;
            Some(VectorIndexChoice {
                index: index.name.clone(),
                label: label.clone(),
                property: property.clone(),
            })
        })
        .collect();
    choices.sort_by(|a, b| a.index.cmp(&b.index));
    choices.dedup();
    choices
}

/// Where the query vector came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SimilarSource {
    Node(i64),
    Meaning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimilarSearch {
    pub index: String,
    pub source: SimilarSource,
}

/// A search, ready to run, with its origin separate from its engine inputs.
#[derive(Debug, Clone, PartialEq)]
pub struct SimilarRequest {
    pub search: SimilarSearch,
    pub statement: &'static str,
    pub params: Params,
    /// How many hits it asks for, after the clamp.
    pub count: usize,
}

/// `count` within 1 and [`MAX_NEIGHBOURS`].
pub fn clamp_count(count: usize) -> usize {
    count.clamp(1, MAX_NEIGHBOURS)
}

/// The next count of [`NEIGHBOUR_STEPS`] above `count` (`up`) or below it.
/// The ends stay where they are.
pub fn step_count(count: usize, up: bool) -> usize {
    let count = clamp_count(count);
    let next = if up {
        NEIGHBOUR_STEPS.iter().copied().find(|&n| n > count)
    } else {
        NEIGHBOUR_STEPS.iter().rev().copied().find(|&n| n < count)
    };
    next.unwrap_or(count)
}

fn integer(n: usize) -> Value {
    Value::Integer(i64::try_from(n).unwrap_or(i64::MAX))
}

/// The search for the `count` nearest neighbours of node `node` through
/// `choice`, `count` clamped to 1 to [`MAX_NEIGHBOURS`].
pub fn similar_request(node: i64, choice: &VectorIndexChoice, count: usize) -> SimilarRequest {
    let count = clamp_count(count);
    let params = Params::from([
        ("id".to_owned(), Value::Integer(node)),
        ("index".to_owned(), Value::String(choice.index.clone())),
        (
            "property".to_owned(),
            Value::String(choice.property.clone()),
        ),
        ("k".to_owned(), integer(count + 1)),
        ("limit".to_owned(), integer(count)),
    ]);
    SimilarRequest {
        search: SimilarSearch {
            index: choice.index.clone(),
            source: SimilarSource::Node(node),
        },
        statement: FIND_SIMILAR,
        params,
        count,
    }
}

/// The parameters of a request in one line, as the inspector shows them
/// under the statement: `$id = 0 · $index = item_embedding · …`, by name.
pub fn params_text(params: &Params) -> String {
    params
        .iter()
        .map(|(name, value)| format!("${name} = {}", result::table::cell_text(value)))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// One neighbour and its score on the rebounded cosine scale.
#[derive(Debug, Clone, PartialEq)]
pub struct SimilarHit {
    pub node: Node,
    pub score: f64,
}

/// A score as the list shows it: three decimals.
pub fn score_text(score: f64) -> String {
    format!("{score:.3}")
}

fn unexpected(what: &str) -> SessionError {
    SessionError::Engine {
        message: format!("the search returned {what}"),
    }
}

/// Runs `request` on the session's thread and returns at once. It runs as a
/// background read: the timeout of `options`, or the default, and the
/// session's own safe mode, so the store is never opened again for it. A
/// search cancelled while it waits behind another statement does not start.
pub fn find_similar(
    session: &Session,
    request: &SimilarRequest,
    options: RunOptions,
) -> Pending<Vec<SimilarHit>> {
    let options = RunOptions {
        safe_mode: None,
        ..options.as_background()
    };
    let statement = request.statement;
    let params = request.params.clone();
    session.submit(move |engine, cancel| {
        if cancel.is_cancelled() {
            return Err(SessionError::Cancelled);
        }
        let result = engine.run(statement, &params, &options, cancel)?;
        result
            .rows
            .iter()
            .map(|row| match (row.first(), row.get(1)) {
                (Some(Value::Node(node)), Some(Value::Float(score))) => Ok(SimilarHit {
                    node: node.clone(),
                    score: *score,
                }),
                (Some(Value::Node(node)), Some(Value::Integer(score))) => Ok(SimilarHit {
                    node: node.clone(),
                    score: *score as f64,
                }),
                other => Err(unexpected(&format!("{other:?}, not a node and a score"))),
            })
            .collect()
    })
}

/// Why the hits of a vector may not mean much.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VectorWarning {
    /// The property holds no vector: there is nothing to search with.
    Missing,
    /// Every value is zero: the vector has no direction.
    AllZero,
    /// At most a quarter of the values are non-zero.
    Sparse,
}

impl VectorWarning {
    /// The warning's words.
    pub fn text(self) -> &'static str {
        match self {
            Self::Missing => {
                "This node has no vector in the indexed property, so there is nothing to search with."
            }
            Self::AllZero => {
                "This vector is all zero. It has no direction, so the index finds no meaningful neighbours for it."
            }
            Self::Sparse => {
                "This vector is sparse: few of its values are non-zero, so its neighbours may not be meaningful."
            }
        }
    }
}

/// The warning for searching with `value`, by the rules of the vector badges
/// ([`vectors::badges`]): all zero, or sparse. A value that is not a vector
/// is [`VectorWarning::Missing`]. `None` for a vector that is fine.
pub fn vector_warning(value: Option<&Value>) -> Option<VectorWarning> {
    let Some(data) = value.and_then(VectorData::from_value) else {
        return Some(VectorWarning::Missing);
    };
    let badges = vectors::badges(&vectors::summary(&data.values), None);
    if badges.contains(&VectorBadge::AllZero) {
        Some(VectorWarning::AllZero)
    } else if badges.contains(&VectorBadge::Sparse) {
        Some(VectorWarning::Sparse)
    } else {
        None
    }
}

/// The caption of each hit, in order, by the graph's rule
/// ([`caption_keys`]): the name-like property most nodes of the hit's label
/// carry, else its `name`, `title`, `caption` or `label`, else `#id`.
pub fn hit_captions(hits: &[SimilarHit]) -> Vec<String> {
    let graph = Graph {
        nodes: hits.iter().map(|hit| hit.node.clone()).collect(),
        relationships: Vec::new(),
    };
    let keys = caption_keys(&graph);
    hits.iter()
        .map(|hit| {
            let node = &hit.node;
            let by_label = node
                .labels
                .first()
                .and_then(|label| keys.get(label))
                .and_then(|key| caption_text(node, key));
            by_label
                .or_else(|| {
                    result::CAPTION_KEYS
                        .iter()
                        .find_map(|key| caption_text(node, key))
                })
                .unwrap_or_else(|| format!("#{}", node.id))
        })
        .collect()
}

fn caption_text(node: &Node, key: &str) -> Option<String> {
    match node.properties.get(key)? {
        Value::String(s) if s.is_empty() => None,
        Value::String(s) => Some(s.clone()),
        Value::Null => None,
        other => Some(result::table::cell_text(other)).filter(|t| !t.is_empty()),
    }
}

#[cfg(test)]
mod tests;
