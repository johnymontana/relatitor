//! What the inspector shows about a selected element (issue #31): a node with
//! its relationships grouped by type and direction, a relationship with its
//! two ends, and a label or relationship type from the catalog.
//!
//! Nodes and relationships are read through the open session, in one job on
//! the session's thread each ([`load_node`], [`load_relationship`]), with the
//! statements in [`statements`]. A node's statements run in one read of one
//! state of the store, so on a live store its counts and rows agree
//! (issue #308). Every statement is a constant with its values
//! as parameters, and every read is bounded:
//!
//! - the groups by at most [`MAX_NEIGHBOUR_GROUPS`];
//! - each group's neighbours by pages of [`NEIGHBOUR_PAGE`], read with
//!   `SKIP $skip LIMIT $limit` ([`load_neighbours`]). A node with 500
//!   relationships of one type reads 50 of them until more are asked for;
//!   nothing is trimmed after a larger read. A list that has read several
//!   pages reads the same rows again in one read ([`reload_neighbours`]).
//!
//! Labels and relationship types need no statement: [`type_details`] reads
//! the catalog the Overview loads.
//!
//! Copy as JSON writes an element in the typed form the Raw tab and the
//! Table's Export JSON use ([`element_json`]). Copy Cypher gives a statement
//! that matches the element by id, with the integer id written in by the core
//! so that it runs as pasted ([`cypher_to_copy`]); the app never runs that
//! text. [`match_statement`] gives the same match with the id as a parameter.
//! Open in Query loads [`query_to_open`]'s statement into the Query tab, the
//! id the `$id` parameter in the Params panel (issue #243).

pub mod expand;
pub mod similar;
pub mod statements;

#[cfg(test)]
mod tests;

use crate::catalog::{Catalog, ConstraintEntry, Count, EntityKind, IndexEntry, PropertyEntry};
use crate::engine::EngineSession;
use crate::query::QueryResult;
use crate::result::{Node, Relationship, ResultSet, Value};
use crate::session::{
    CancelToken, DEFAULT_TIMEOUT, Namespace, Params, Pending, RunOptions, Session, SessionError,
};
use crate::shell::Selected;

pub use statements::{
    EXPAND_ALL, EXPAND_DIRECTION, EXPAND_TYPE, MATCH_NODE, MATCH_RELATIONSHIP, NEIGHBOUR_GROUPS,
    NEIGHBOURS, NODE_BY_ID, OPEN_NODE, OPEN_RELATIONSHIP, RELATIONSHIP_BY_ID,
};

/// How many neighbours one page of a group reads. A screenful of
/// rows and a little more.
pub const NEIGHBOUR_PAGE: usize = 50;

/// The most relationship groups (type and direction) read for one node.
pub const MAX_NEIGHBOUR_GROUPS: usize = 200;

/// How many groups have their first page read with the node, so the list
/// shows neighbours at once. The others read theirs when opened.
pub const OPEN_GROUPS: usize = 3;

/// A node's relationships of one type in one direction, and how many there are.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NeighbourGroup {
    pub rel_type: String,
    /// The node is the start: `(node)-[:TYPE]->(other)`. A self-loop is
    /// outgoing.
    pub outgoing: bool,
    pub count: u64,
}

/// One relationship of a group and the node at its other end.
#[derive(Debug, Clone, PartialEq)]
pub struct Neighbour {
    pub relationship: Relationship,
    pub node: Node,
}

/// A node and its relationship groups.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeDetails {
    pub node: Node,
    /// By type, outgoing before incoming. At most [`MAX_NEIGHBOUR_GROUPS`].
    pub groups: Vec<NeighbourGroup>,
    /// The first page of each of the first [`OPEN_GROUPS`] groups, in the
    /// groups' order.
    pub first_pages: Vec<Vec<Neighbour>>,
}

/// A relationship and the nodes at its two ends.
#[derive(Debug, Clone, PartialEq)]
pub struct RelationshipDetails {
    pub relationship: Relationship,
    pub start: Node,
    pub end: Node,
}

/// A label or relationship type, from the catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeDetails {
    /// [`Selected::Label`] or [`Selected::RelationshipType`].
    pub selected: Selected,
    pub count: Count,
    /// Sorted by name.
    pub properties: Vec<PropertyEntry>,
    /// The indexes on this label or type.
    pub indexes: Vec<IndexEntry>,
    /// The constraints on this label or type.
    pub constraints: Vec<ConstraintEntry>,
}

/// An element id as the graph and the inspector carry it, as Relate's integer
/// id. `None` for text that is not one.
pub fn parse_element_id(id: &str) -> Option<i64> {
    id.trim().parse().ok()
}

/// The options the inspector's statements run with: the caller's safe mode
/// and timeout (the default when it has none, ADR-0048), no row limit, since
/// every statement has its own `LIMIT`, and the data namespace.
pub fn inspect_options(options: RunOptions) -> RunOptions {
    RunOptions {
        timeout: Some(options.timeout.unwrap_or(DEFAULT_TIMEOUT)),
        row_limit: None,
        safe_mode: options.safe_mode,
        namespace: Namespace::Data,
    }
}

/// Runs statements one at a time and stops before the next once cancelled.
struct Runner<'a> {
    engine: &'a mut dyn EngineSession,
    options: RunOptions,
    cancel: &'a CancelToken,
}

impl Runner<'_> {
    fn run(&mut self, statement: &str, params: &Params) -> Result<ResultSet, SessionError> {
        if self.cancel.is_cancelled() {
            return Err(SessionError::Cancelled);
        }
        self.engine
            .run(statement, params, &self.options, self.cancel)
    }
}

/// A read of one state of the store, ended when it drops: on every return
/// from the work inside it, an error, a cancel, a timeout or a panic
/// (issue #308).
struct OneRead<'r, 'a> {
    runner: &'r mut Runner<'a>,
    began: bool,
}

impl<'r, 'a> OneRead<'r, 'a> {
    /// Starts the read. When the engine cannot hold one state, the
    /// statements run one after another as before.
    fn begin(runner: &'r mut Runner<'a>) -> Result<Self, SessionError> {
        if runner.cancel.is_cancelled() {
            return Err(SessionError::Cancelled);
        }
        let began = runner.engine.begin_read(&runner.options)?;
        Ok(Self { runner, began })
    }
}

impl Drop for OneRead<'_, '_> {
    fn drop(&mut self) {
        if self.began {
            self.runner.engine.end_read();
        }
    }
}

fn id_params(id: i64) -> Params {
    Params::from([("id".to_owned(), Value::Integer(id))])
}

fn as_count(n: usize) -> Value {
    Value::Integer(i64::try_from(n).unwrap_or(i64::MAX))
}

fn unexpected(statement: &str, what: &str) -> SessionError {
    SessionError::Engine {
        message: format!("`{statement}` returned {what}"),
    }
}

/// The node in a cell, or an error naming the statement.
fn node_cell(value: Option<&Value>, statement: &str) -> Result<Node, SessionError> {
    match value {
        Some(Value::Node(node)) => Ok(node.clone()),
        other => Err(unexpected(statement, &format!("{other:?}, not a node"))),
    }
}

fn relationship_cell(value: Option<&Value>, statement: &str) -> Result<Relationship, SessionError> {
    match value {
        Some(Value::Relationship(rel)) => Ok(rel.clone()),
        other => Err(unexpected(
            statement,
            &format!("{other:?}, not a relationship"),
        )),
    }
}

/// The node with id `id` and its relationship groups, with the first page of
/// the first [`OPEN_GROUPS`] groups. `None` when the store has no such node.
/// One job on the session's thread; returns at once.
///
/// The statements run in one read of one state of the store
/// ([`EngineSession::begin_read`]), so on a session that follows its writer
/// live the groups' counts and the first pages agree, even when the writer
/// commits while the node is read (issue #308). The read ends before the job
/// returns.
pub fn load_node(session: &Session, id: i64, options: RunOptions) -> Pending<Option<NodeDetails>> {
    let options = inspect_options(options);
    session.submit(move |engine, cancel| {
        let mut runner = Runner {
            engine,
            options,
            cancel,
        };
        node_on(&mut runner, id)
    })
}

fn node_on(runner: &mut Runner<'_>, id: i64) -> Result<Option<NodeDetails>, SessionError> {
    let read = OneRead::begin(runner)?;
    node_in(read.runner, id)
}

fn node_in(runner: &mut Runner<'_>, id: i64) -> Result<Option<NodeDetails>, SessionError> {
    let found = runner.run(NODE_BY_ID, &id_params(id))?;
    let Some(row) = found.rows.first() else {
        return Ok(None);
    };
    let node = node_cell(row.first(), NODE_BY_ID)?;
    let groups = groups_on(runner, id)?;
    let mut first_pages = Vec::new();
    for group in groups.iter().take(OPEN_GROUPS) {
        first_pages.push(neighbours_on(runner, id, group, 0, NEIGHBOUR_PAGE)?);
    }
    Ok(Some(NodeDetails {
        node,
        groups,
        first_pages,
    }))
}

fn groups_on(runner: &mut Runner<'_>, id: i64) -> Result<Vec<NeighbourGroup>, SessionError> {
    let mut params = id_params(id);
    params.insert("groups".to_owned(), as_count(MAX_NEIGHBOUR_GROUPS));
    let result = runner.run(NEIGHBOUR_GROUPS, &params)?;
    result
        .rows
        .iter()
        .map(|row| match (row.first(), row.get(1), row.get(2)) {
            (
                Some(Value::String(rel_type)),
                Some(Value::Boolean(outgoing)),
                Some(Value::Integer(n)),
            ) if *n >= 0 => Ok(NeighbourGroup {
                rel_type: rel_type.clone(),
                outgoing: *outgoing,
                count: *n as u64,
            }),
            _ => Err(unexpected(
                NEIGHBOUR_GROUPS,
                &format!("{row:?}, not a type, a direction and a count"),
            )),
        })
        .collect()
}

fn neighbours_on(
    runner: &mut Runner<'_>,
    id: i64,
    group: &NeighbourGroup,
    skip: usize,
    limit: usize,
) -> Result<Vec<Neighbour>, SessionError> {
    let mut params = id_params(id);
    params.insert("type".to_owned(), Value::String(group.rel_type.clone()));
    params.insert("outgoing".to_owned(), Value::Boolean(group.outgoing));
    params.insert("skip".to_owned(), as_count(skip));
    params.insert("limit".to_owned(), as_count(limit));
    let result = runner.run(NEIGHBOURS, &params)?;
    if result.truncated {
        return Err(unexpected(NEIGHBOURS, "an incomplete page"));
    }
    result
        .rows
        .iter()
        .map(|row| {
            Ok(Neighbour {
                relationship: relationship_cell(row.first(), NEIGHBOURS)?,
                node: node_cell(row.get(1), NEIGHBOURS)?,
            })
        })
        .collect()
}

/// Read one complete group inside an existing snapshot or editor job.
/// A prior count or a first page is insufficient for a Fleet review.
pub(crate) fn all_neighbours_on(
    engine: &mut dyn EngineSession,
    cancel: &CancelToken,
    id: i64,
    rel_type: &str,
    outgoing: bool,
) -> Result<Vec<Neighbour>, SessionError> {
    let mut runner = Runner {
        engine,
        cancel,
        options: RunOptions::background(),
    };
    let group = NeighbourGroup {
        rel_type: rel_type.to_owned(),
        outgoing,
        count: 0,
    };
    let mut neighbours = Vec::new();
    loop {
        let page = neighbours_on(&mut runner, id, &group, neighbours.len(), NEIGHBOUR_PAGE)?;
        let last = page.len() < NEIGHBOUR_PAGE;
        neighbours.extend(page);
        if last {
            return Ok(neighbours);
        }
    }
}

/// One page of node `id`'s relationships in `group`, after the first `skip`:
/// at most [`NEIGHBOUR_PAGE`], read with a `LIMIT`. One job on the session's
/// thread; returns at once.
pub fn load_neighbours(
    session: &Session,
    id: i64,
    group: &NeighbourGroup,
    skip: usize,
    options: RunOptions,
) -> Pending<Vec<Neighbour>> {
    let options = inspect_options(options);
    let group = group.clone();
    session.submit(move |engine, cancel| {
        let mut runner = Runner {
            engine,
            options,
            cancel,
        };
        neighbours_on(&mut runner, id, &group, skip, NEIGHBOUR_PAGE)
    })
}

/// The first `count` of node `id`'s relationships in `group`, at least one,
/// in one read with a `LIMIT`: the rows a list that has read `count` of them
/// shows, read again (issue #271). The same order as reading them page by
/// page with [`load_neighbours`]. One job on the session's thread; returns at
/// once.
pub fn reload_neighbours(
    session: &Session,
    id: i64,
    group: &NeighbourGroup,
    count: usize,
    options: RunOptions,
) -> Pending<Vec<Neighbour>> {
    let options = inspect_options(options);
    let group = group.clone();
    let count = count.max(1);
    session.submit(move |engine, cancel| {
        let mut runner = Runner {
            engine,
            options,
            cancel,
        };
        neighbours_on(&mut runner, id, &group, 0, count)
    })
}

/// The relationship with id `id` and its two ends. `None` when the store has
/// no such relationship. One job on the session's thread; returns at once.
pub fn load_relationship(
    session: &Session,
    id: i64,
    options: RunOptions,
) -> Pending<Option<RelationshipDetails>> {
    let options = inspect_options(options);
    session.submit(move |engine, cancel| {
        let mut runner = Runner {
            engine,
            options,
            cancel,
        };
        let found = runner.run(RELATIONSHIP_BY_ID, &id_params(id))?;
        let Some(row) = found.rows.first() else {
            return Ok(None);
        };
        Ok(Some(RelationshipDetails {
            relationship: relationship_cell(row.first(), RELATIONSHIP_BY_ID)?,
            start: node_cell(row.get(1), RELATIONSHIP_BY_ID)?,
            end: node_cell(row.get(2), RELATIONSHIP_BY_ID)?,
        }))
    })
}

/// The node with id `id` in a finished result, if the result holds it: the
/// inspector shows its properties at once while the session reads the rest.
pub fn node_in_result(result: &QueryResult, id: i64) -> Option<Node> {
    result
        .output
        .rows()?
        .graph()
        .nodes
        .into_iter()
        .find(|node| node.id == id)
}

/// The relationship with id `id` in a finished result, if the result holds it.
pub fn relationship_in_result(result: &QueryResult, id: i64) -> Option<Relationship> {
    result
        .output
        .rows()?
        .graph()
        .relationships
        .into_iter()
        .find(|rel| rel.id == id)
}

/// A label or relationship type as the catalog describes it: its count, its
/// properties with their types, and the indexes and constraints on it. `None`
/// for a node or a relationship, and for a name the catalog does not list (a
/// cold catalog lists none).
pub fn type_details(catalog: &Catalog, selected: &Selected) -> Option<TypeDetails> {
    let (name, entity, count, properties) = match selected {
        Selected::Label(name) => {
            let entry = catalog.label(name)?;
            (name, EntityKind::Node, entry.count, &entry.properties)
        }
        Selected::RelationshipType(name) => {
            let entry = catalog.relationship_type(name)?;
            (
                name,
                EntityKind::Relationship,
                entry.count,
                &entry.properties,
            )
        }
        Selected::Node(_) | Selected::Relationship(_) => return None,
    };
    Some(TypeDetails {
        selected: selected.clone(),
        count,
        properties: properties.clone(),
        indexes: catalog
            .indexes
            .iter()
            .filter(|index| index.entity == entity && index.labels_or_types.contains(name))
            .cloned()
            .collect(),
        constraints: catalog
            .constraints
            .iter()
            .filter(|c| c.entity == entity && &c.label_or_type == name)
            .cloned()
            .collect(),
    })
}

/// An element as JSON, pretty-printed, in the typed form the Raw tab shows and
/// the Table's Export JSON writes (`{"type": "NODE", "value": {...}}`).
pub fn element_json(element: &Value) -> String {
    serde_json::to_string_pretty(element).expect("a value always serializes")
}

/// A label or relationship type as JSON: its kind, name, count, properties,
/// indexes and constraints.
pub fn type_json(details: &TypeDetails) -> String {
    let count = match details.count {
        Count::Known(n) => serde_json::Value::from(n),
        Count::Unknown => serde_json::Value::Null,
    };
    let properties: Vec<serde_json::Value> = details
        .properties
        .iter()
        .map(|p| {
            serde_json::json!({
                "name": p.name,
                "types": p.types,
                "mandatory": p.mandatory,
            })
        })
        .collect();
    let indexes: Vec<serde_json::Value> = details
        .indexes
        .iter()
        .map(|i| {
            serde_json::json!({
                "name": i.name,
                "kind": i.kind.to_string(),
                "properties": i.properties,
            })
        })
        .collect();
    let constraints: Vec<serde_json::Value> = details
        .constraints
        .iter()
        .map(|c| {
            serde_json::json!({
                "name": c.name,
                "kind": c.kind.to_string(),
                "properties": c.properties,
            })
        })
        .collect();
    let value = serde_json::json!({
        "kind": details.selected.kind(),
        "name": details.selected.key(),
        "count": count,
        "properties": properties,
        "indexes": indexes,
        "constraints": constraints,
    });
    serde_json::to_string_pretty(&value).expect("JSON values always serialize")
}

/// A statement that matches a node or a relationship by id, with the id as a
/// parameter. `None` for a label or a type, and for an id that is not a
/// number.
pub fn match_statement(selected: &Selected) -> Option<(&'static str, Params)> {
    let (statement, id) = match selected {
        Selected::Node(id) => (MATCH_NODE, id),
        Selected::Relationship(id) => (MATCH_RELATIONSHIP, id),
        Selected::Label(_) | Selected::RelationshipType(_) => return None,
    };
    Some((statement, id_params(parse_element_id(id)?)))
}

/// What Open in Query loads into the Query tab (issue #243): a statement that
/// matches the node or relationship by id, [`OPEN_NODE`] or
/// [`OPEN_RELATIONSHIP`], and the id as the `$id` parameter, an integer. The
/// id is never written into the text. `None` for a label or a type, and for an
/// id that is not an integer. The statement ends in `LIMIT 1`, so it runs
/// under safe mode.
pub fn query_to_open(selected: &Selected) -> Option<(&'static str, Params)> {
    let (statement, id) = match selected {
        Selected::Node(id) => (OPEN_NODE, id),
        Selected::Relationship(id) => (OPEN_RELATIONSHIP, id),
        Selected::Label(_) | Selected::RelationshipType(_) => return None,
    };
    Some((statement, id_params(parse_element_id(id)?)))
}

/// What Copy Cypher puts on the clipboard: a statement that matches the node
/// or relationship by id, with the id written in, so that it runs as pasted
/// (in `relate query` or the Query tab):
///
/// ```text
/// MATCH (n) WHERE id(n) = 42 RETURN n LIMIT 1
/// ```
///
/// The text is for the person to paste elsewhere; the app never runs it.
/// The only value written in is the element's id as an `i64`, which the core
/// parses ([`parse_element_id`]) and formats: the id string as it came is
/// never used, and an id that is not an integer gives `None`, as do a label
/// and a type. `LIMIT 1` lets it run under safe mode, which in Relate 1.6.0
/// refuses `MATCH … RETURN` without a `LIMIT`. Every statement the app runs
/// keeps its values as parameters ([`match_statement`]).
pub fn cypher_to_copy(selected: &Selected) -> Option<String> {
    match selected {
        Selected::Node(id) => {
            let id: i64 = parse_element_id(id)?;
            Some(format!("MATCH (n) WHERE id(n) = {id} RETURN n LIMIT 1"))
        }
        Selected::Relationship(id) => {
            let id: i64 = parse_element_id(id)?;
            Some(format!(
                "MATCH ()-[r]->() WHERE id(r) = {id} RETURN r LIMIT 1"
            ))
        }
        Selected::Label(_) | Selected::RelationshipType(_) => None,
    }
}
