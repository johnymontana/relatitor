//! What the Explore tab's Graph and Table lenses read (issue #337, ADR-0020).
//!
//! - The Graph lens draws a bounded sample of the filter's nodes: at most
//!   [`GRAPH_SAMPLE`] of them ([`Output::Nodes`]), then the relationships
//!   among them, at most [`GRAPH_REL_LIMIT`] ([`RELS_AMONG`]), and how many
//!   nodes match in all ([`Output::Count`]), for the cap line.
//! - The Table lens reads one page of [`TABLE_PAGE`] nodes in engine id order
//!   ([`Output::Page`]) and the same count, for "1–1,000 of 3,965", and shows
//!   it as [`node_table`]: the node, then a typed column per property.
//!
//! Each lens's statements come from the filter compiler as a [`LensQuery`],
//! which is also what the lens compares to know whether it must read again:
//! a lens keeps the query it last ran and the session's snapshot time, and
//! reads again when either differs. Every value is a parameter, and every
//! statement ends in a `LIMIT`, so each passes safe mode; the statements of
//! one lens run in one job on the session's thread, with the options the
//! caller gives as a background read (the session's safe mode and the
//! default guardrails' timeout, ADR-0048).
//!
//! A cap is said in words ([`cap_words`], [`page_words`]), never as
//! protection: the statement timeout bounds the work (ADR-0048).
//!
//! A node chosen elsewhere, a search hit of the palette (issue #420), can be
//! asked to be in the Graph lens's sample ([`graph_query_with`]): when the
//! sample does not hold it, the job reads it by its id ([`NODE_BY_ID`], the id
//! a parameter) and adds it, and the relationships among the nodes then
//! include it. The cap words say so ([`include_words`]).

use super::Runner;
use super::filter::{CompiledFilter, Filter, FilterError, Output, compile};
use super::frame::EXPLORE_NODE_LIMIT;
use std::collections::BTreeMap;

use crate::result::{Column, ColumnType, ResultSet, Value, group_thousands};
use crate::session::{Params, Pending, RunOptions, Session, SessionError};

/// How many nodes the Graph lens draws at most. Provisional (issue #337).
pub const GRAPH_SAMPLE: usize = EXPLORE_NODE_LIMIT;

/// How many relationships among the sampled nodes the Graph lens draws at
/// most. Provisional (issue #337).
pub const GRAPH_REL_LIMIT: usize = 5_000;

/// How many rows one page of the Table lens holds. Provisional (issue #337).
pub const TABLE_PAGE: usize = EXPLORE_NODE_LIMIT;

/// The relationships whose two ends are both among the nodes `$ids`, at most
/// `$limit`.
pub const RELS_AMONG: &str = "MATCH (a)-[r]->(b) WHERE id(a) IN $ids AND id(b) IN $ids \
                              RETURN r LIMIT $limit";

/// The node whose engine id is `$id`, at most one row (column `n`).
pub const NODE_BY_ID: &str = "MATCH (n) WHERE id(n) = $id RETURN n LIMIT 1";

/// The words the cap line adds when the node chosen was not in the sample
/// and was added to it.
pub const INCLUDED_WORDS: &str = "and the node you chose";

/// The statements a lens runs: its rows, and the count of every node that
/// matches. The count is `None` when the filter cannot be counted in the
/// engine (a polygon, which the engine reads as its bounding box).
/// `include` is a node that must be in the Graph lens's sample, read when
/// the rows do not hold it ([`node_by_id`]); the Table lens has none.
#[derive(Debug, Clone, PartialEq)]
pub struct LensQuery {
    pub rows: CompiledFilter,
    pub count: Option<CompiledFilter>,
    pub include: Option<CompiledFilter>,
}

/// [`NODE_BY_ID`] for the node `id`, the id a parameter, never text.
pub fn node_by_id(id: i64) -> CompiledFilter {
    let mut params = Params::new();
    params.insert("id".into(), Value::Integer(id));
    CompiledFilter {
        statement: NODE_BY_ID.to_owned(),
        params,
        second_step: None,
    }
}

/// The Graph lens's query for `filter`: at most [`GRAPH_SAMPLE`] nodes, and
/// the count.
pub fn graph_query(filter: &Filter) -> Result<LensQuery, FilterError> {
    graph_query_with(filter, None)
}

/// The Graph lens's query for `filter`, with the node `include` in the
/// sample when it is given: at most [`GRAPH_SAMPLE`] nodes, that node if the
/// sample does not hold it, and the count.
pub fn graph_query_with(filter: &Filter, include: Option<i64>) -> Result<LensQuery, FilterError> {
    Ok(LensQuery {
        rows: compile(
            filter,
            &Output::Nodes {
                limit: GRAPH_SAMPLE,
            },
        )?,
        count: compile(filter, &Output::Count).ok(),
        include: include.map(node_by_id),
    })
}

/// The Table lens's query for `filter`: the page of [`TABLE_PAGE`] nodes
/// after the first `skip`, and the count.
pub fn table_query(filter: &Filter, skip: usize) -> Result<LensQuery, FilterError> {
    Ok(LensQuery {
        rows: compile(
            filter,
            &Output::Page {
                skip,
                limit: TABLE_PAGE,
            },
        )?,
        count: compile(filter, &Output::Count).ok(),
        include: None,
    })
}

/// What the Graph lens read: the sampled nodes (column `n`), the
/// relationships among them (column `r`), and how many nodes match in all.
/// `added` says the node the query asked to include was not among the
/// sampled rows, and was read and appended to `nodes`.
#[derive(Debug, Clone, PartialEq)]
pub struct GraphSample {
    pub nodes: ResultSet,
    pub relationships: ResultSet,
    pub total: Option<u64>,
    pub added: bool,
}

impl GraphSample {
    /// How many nodes were read, the added one included.
    pub fn shown(&self) -> usize {
        self.nodes.rows.len()
    }

    /// How many of them the filter's sample gave: the added node not
    /// counted.
    pub fn sampled(&self) -> usize {
        self.shown() - usize::from(self.added)
    }
}

/// What the Table lens read: one page of nodes, and how many match in all.
#[derive(Debug, Clone, PartialEq)]
pub struct LensRows {
    pub rows: ResultSet,
    pub total: Option<u64>,
}

/// The parameters of [`RELS_AMONG`] for the nodes of `nodes`, the ids taken
/// from every node cell, at most `limit` relationships.
pub fn rels_among_params(nodes: &ResultSet, limit: usize) -> Params {
    let ids: Vec<Value> = nodes
        .rows
        .iter()
        .flatten()
        .filter_map(|value| match value {
            Value::Node(node) => Some(Value::Integer(node.id)),
            _ => None,
        })
        .collect();
    let mut params = Params::new();
    params.insert("ids".into(), Value::List(ids));
    params.insert(
        "limit".into(),
        Value::Integer(i64::try_from(limit).unwrap_or(i64::MAX)),
    );
    params
}

/// Reads the Graph lens's sample: the nodes, the node to include when they
/// do not hold it, the relationships among them, then the count. One job on
/// the session's thread; returns at once.
pub fn sample_graph(
    session: &Session,
    query: LensQuery,
    options: RunOptions,
) -> Pending<GraphSample> {
    let options = options.as_background();
    session.submit(move |engine, cancel| {
        let mut runner = Runner::new(engine, &options, cancel);
        read_sample(&mut runner, &query)
    })
}

/// Whether a node cell of `nodes` is the node `id`.
fn holds_node(nodes: &ResultSet, id: i64) -> bool {
    nodes
        .rows
        .iter()
        .flatten()
        .any(|value| matches!(value, Value::Node(node) if node.id == id))
}

/// The engine id [`node_by_id`] put in `include`'s parameters.
fn include_id(include: &CompiledFilter) -> Option<i64> {
    match include.params.get("id") {
        Some(Value::Integer(id)) => Some(*id),
        _ => None,
    }
}

/// The statements of [`sample_graph`], on `runner`.
pub(crate) fn read_sample(
    runner: &mut Runner<'_>,
    query: &LensQuery,
) -> Result<GraphSample, SessionError> {
    let mut nodes = runner.run(&query.rows.statement, query.rows.params.clone())?;
    let mut added = false;
    if let Some(include) = &query.include
        && include_id(include).is_some_and(|id| !holds_node(&nodes, id))
    {
        let found = runner.run(&include.statement, include.params.clone())?;
        if let Some(row) = found.rows.into_iter().next() {
            nodes.rows.push(row);
            added = true;
        }
    }
    let relationships = runner.run(RELS_AMONG, rels_among_params(&nodes, GRAPH_REL_LIMIT))?;
    let total = count_of(runner, query.count.as_ref())?;
    Ok(GraphSample {
        nodes,
        relationships,
        total,
        added,
    })
}

/// Reads one page of the Table lens, then the count. One job on the
/// session's thread; returns at once.
pub fn table_page(session: &Session, query: LensQuery, options: RunOptions) -> Pending<LensRows> {
    let options = options.as_background();
    session.submit(move |engine, cancel| {
        let mut runner = Runner::new(engine, &options, cancel);
        let rows = runner.run(&query.rows.statement, query.rows.params.clone())?;
        let total = count_of(&mut runner, query.count.as_ref())?;
        Ok(LensRows { rows, total })
    })
}

fn count_of(
    runner: &mut Runner<'_>,
    count: Option<&CompiledFilter>,
) -> Result<Option<u64>, SessionError> {
    let Some(count) = count else {
        return Ok(None);
    };
    let result = runner.run(&count.statement, count.params.clone())?;
    Ok(match result.rows.first().and_then(|row| row.first()) {
        Some(Value::Integer(n)) => u64::try_from(*n).ok(),
        _ => None,
    })
}

/// The Graph lens's cap line: "1,000 of 3,965" when fewer nodes are shown
/// than match. `None` when nothing was cut, or the total is not known.
pub fn cap_words(shown: usize, total: Option<u64>) -> Option<String> {
    let total = total?;
    if shown as u64 >= total {
        return None;
    }
    Some(format!(
        "{} of {}",
        group_thousands(shown),
        group_thousands(usize::try_from(total).unwrap_or(usize::MAX))
    ))
}

/// The Graph lens's node words when the sample was cut or a node was added:
/// "1,000 of 3,965 nodes", "1,000 of 3,965 nodes and the node you chose",
/// "all 12 nodes and the node you chose". `shown` counts the sampled nodes
/// only. `None` when nothing was cut and nothing added.
pub fn include_words(shown: usize, total: Option<u64>, added: bool) -> Option<String> {
    let cut = cap_words(shown, total);
    if !added {
        return cut.map(|words| format!("{words} nodes"));
    }
    let nodes = cut.unwrap_or_else(|| format!("all {}", group_thousands(shown)));
    Some(format!("{nodes} nodes {INCLUDED_WORDS}"))
}

/// The Table lens's place in the rows: "1–1,000 of 3,965" for the first
/// page, "1–12" when the total is not known, and "No rows" for an empty page.
pub fn page_words(skip: usize, shown: usize, total: Option<u64>) -> String {
    if shown == 0 {
        return match total {
            Some(total) if total > 0 => format!(
                "No rows after {} of {}",
                group_thousands(skip),
                group_thousands(usize::try_from(total).unwrap_or(usize::MAX))
            ),
            _ => "No rows".to_owned(),
        };
    }
    let range = format!(
        "{}–{}",
        group_thousands(skip + 1),
        group_thousands(skip + shown)
    );
    match total {
        Some(total) => format!(
            "{range} of {}",
            group_thousands(usize::try_from(total).unwrap_or(usize::MAX))
        ),
        None => range,
    }
}

/// Whether there are rows after a page of `shown` rows that started at
/// `skip`: from the total when it is known, else when the page was full.
pub fn has_next_page(skip: usize, shown: usize, total: Option<u64>) -> bool {
    match total {
        Some(total) => ((skip + shown) as u64) < total,
        None => shown >= TABLE_PAGE,
    }
}

/// Where the page before the one at `skip` starts.
pub fn previous_skip(skip: usize) -> usize {
    skip.saturating_sub(TABLE_PAGE)
}

/// The type a column of `value`s takes, as the engine would name it.
fn column_type_of(value: &Value) -> ColumnType {
    match value {
        Value::Null => ColumnType::Any,
        Value::Boolean(_) => ColumnType::Boolean,
        Value::Integer(_) => ColumnType::Integer,
        Value::Float(_) => ColumnType::Float,
        Value::String(_) => ColumnType::String,
        Value::Bytes(_) => ColumnType::Binary,
        Value::List(_) => ColumnType::List,
        Value::Map(_) => ColumnType::Map,
        Value::Node(_) => ColumnType::Node,
        Value::Relationship(_) => ColumnType::Relationship,
        Value::Path(_) => ColumnType::Path,
        Value::Point(_) => ColumnType::Point,
        Value::Date(_) => ColumnType::Date,
        Value::Time(_) | Value::LocalTime(_) => ColumnType::Time,
        Value::LocalDateTime(_) | Value::DateTime(_) => ColumnType::DateTime,
        Value::Duration(_) => ColumnType::Duration,
        Value::Vector(_) => ColumnType::Vector,
        Value::Uuid(_) => ColumnType::Uuid,
    }
}

/// A page of nodes (column `n`) as the Table lens shows it: the node first,
/// as a chip, then one column per property any of them has, by name. A
/// property a node lacks is null. A column's type is its values' type when
/// they share one, else `ANY`; the cells are drawn by each value's own type.
pub fn node_table(rows: &ResultSet) -> ResultSet {
    let nodes: Vec<&crate::result::Node> = rows
        .rows
        .iter()
        .filter_map(|row| match row.first() {
            Some(Value::Node(node)) => Some(node),
            _ => None,
        })
        .collect();
    // Each property's type: the one its non-null values share, else ANY.
    let mut types: BTreeMap<&str, Option<ColumnType>> = BTreeMap::new();
    for node in &nodes {
        for (key, value) in &node.properties {
            if *value == Value::Null {
                types.entry(key).or_insert(None);
                continue;
            }
            let ty = column_type_of(value);
            types
                .entry(key)
                .and_modify(|seen| match seen {
                    None => *seen = Some(ty.clone()),
                    Some(t) if *t != ty => *t = ColumnType::Any,
                    Some(_) => {}
                })
                .or_insert(Some(ty.clone()));
        }
    }
    let mut columns = vec![Column {
        name: "n".to_owned(),
        column_type: ColumnType::Node,
    }];
    columns.extend(types.iter().map(|(key, ty)| Column {
        name: (*key).to_owned(),
        column_type: ty.clone().unwrap_or(ColumnType::Any),
    }));
    let table_rows: Vec<Vec<Value>> = nodes
        .iter()
        .map(|node| {
            let mut row = vec![Value::Node((*node).clone())];
            row.extend(
                types
                    .keys()
                    .map(|key| node.properties.get(*key).cloned().unwrap_or(Value::Null)),
            );
            row
        })
        .collect();
    let count = table_rows.len() as u64;
    ResultSet {
        columns,
        rows: table_rows,
        truncated: false,
        kept_rows: count,
        total_rows: count,
        query_kind: rows.query_kind,
        timings: rows.timings,
        plan: None,
        notifications: Vec::new(),
    }
}

#[cfg(test)]
#[path = "graph_tests.rs"]
mod tests;
