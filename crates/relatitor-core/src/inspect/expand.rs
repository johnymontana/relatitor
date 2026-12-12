//! Expanding a node in the Query graph (issue #33): its neighbours, read
//! through the session with a bounded statement.
//!
//! An expansion follows every relationship of the node, or only those of one
//! type, one direction, or both ([`ExpandRequest`]). The statement is one of
//! the constants in [`super::statements`] ([`statement_for`]); the node's id,
//! the type, the direction and the cap are parameters, and the cap is a
//! `LIMIT`, so each runs under safe mode. It runs with the caller's safe mode
//! and timeout, the default timeout when there is none (ADR-0048), in one job
//! on the session's thread with the node itself ([`load_expansion`]).
//!
//! Nothing is written: an expansion only reads.

use super::statements::{EXPAND_ALL, EXPAND_DIRECTION, EXPAND_TYPE, NEIGHBOURS, NODE_BY_ID};
use super::{
    Neighbour, Runner, as_count, id_params, inspect_options, node_cell, relationship_cell,
};
use crate::graph::explore::{Direction, EXPAND_LIMIT};
use crate::result::{Node, Relationship, Value};
use crate::session::{Params, Pending, RunOptions, Session, SessionError};

/// Which neighbours of a node to read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpandRequest {
    /// The node's id.
    pub node: i64,
    /// Only relationships of this type, or of any type.
    pub rel_type: Option<String>,
    pub direction: Direction,
    /// The most relationships read.
    pub limit: usize,
}

impl ExpandRequest {
    /// Every relationship of `node`, either way, at most [`EXPAND_LIMIT`].
    pub fn all(node: i64) -> Self {
        Self {
            node,
            rel_type: None,
            direction: Direction::Both,
            limit: EXPAND_LIMIT,
        }
    }

    /// The relationships of `node` of `rel_type` in one direction, at most
    /// [`EXPAND_LIMIT`]: one group of the inspector's list.
    pub fn group(node: i64, rel_type: &str, outgoing: bool) -> Self {
        Self {
            node,
            rel_type: Some(rel_type.to_owned()),
            direction: Direction::of(outgoing),
            limit: EXPAND_LIMIT,
        }
    }
}

/// What an expansion read.
#[derive(Debug, Clone, PartialEq)]
pub struct Expansion {
    pub request: ExpandRequest,
    /// The node expanded, or none when the store has no such node.
    pub node: Option<Node>,
    /// Its relationships and the node at the other end of each, in id order.
    pub neighbours: Vec<Neighbour>,
    /// The read stopped at the limit: there may be more.
    pub capped: bool,
}

impl Expansion {
    /// The nodes to add to the view: the node expanded, then its neighbours.
    pub fn nodes(&self) -> Vec<Node> {
        self.node
            .iter()
            .cloned()
            .chain(self.neighbours.iter().map(|n| n.node.clone()))
            .collect()
    }

    /// The relationships to add to the view.
    pub fn relationships(&self) -> Vec<Relationship> {
        self.neighbours
            .iter()
            .map(|n| n.relationship.clone())
            .collect()
    }
}

/// The statement an expansion runs, and its parameters.
pub fn statement_for(request: &ExpandRequest) -> (&'static str, Params) {
    let mut params = id_params(request.node);
    params.insert("limit".to_owned(), as_count(request.limit));
    let outgoing = match request.direction {
        Direction::Both => None,
        Direction::Outgoing => Some(true),
        Direction::Incoming => Some(false),
    };
    if let Some(rel_type) = &request.rel_type {
        params.insert("type".to_owned(), Value::String(rel_type.clone()));
    }
    if let Some(outgoing) = outgoing {
        params.insert("outgoing".to_owned(), Value::Boolean(outgoing));
    }
    let statement = match (&request.rel_type, outgoing) {
        (None, None) => EXPAND_ALL,
        (None, Some(_)) => EXPAND_DIRECTION,
        (Some(_), None) => EXPAND_TYPE,
        (Some(_), Some(_)) => {
            params.insert("skip".to_owned(), as_count(0));
            NEIGHBOURS
        }
    };
    (statement, params)
}

/// Reads the node of `request` and its neighbours: at most `request.limit`,
/// with a `LIMIT`. One job on the session's thread; returns at once.
pub fn load_expansion(
    session: &Session,
    request: ExpandRequest,
    options: RunOptions,
) -> Pending<Expansion> {
    let options = inspect_options(options);
    session.submit(move |engine, cancel| {
        let mut runner = Runner {
            engine,
            options,
            cancel,
        };
        let found = runner.run(NODE_BY_ID, &id_params(request.node))?;
        let node = match found.rows.first() {
            Some(row) => Some(node_cell(row.first(), NODE_BY_ID)?),
            None => None,
        };
        let neighbours = if node.is_some() {
            let (statement, params) = statement_for(&request);
            let result = runner.run(statement, &params)?;
            result
                .rows
                .iter()
                .map(|row| {
                    Ok(Neighbour {
                        relationship: relationship_cell(row.first(), statement)?,
                        node: node_cell(row.get(1), statement)?,
                    })
                })
                .collect::<Result<Vec<_>, SessionError>>()?
        } else {
            Vec::new()
        };
        let capped = request.limit > 0 && neighbours.len() >= request.limit;
        Ok(Expansion {
            request,
            node,
            neighbours,
            capped,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_request_has_its_statement_and_parameters() {
        let (statement, params) = statement_for(&ExpandRequest::all(7));
        assert_eq!(statement, EXPAND_ALL);
        assert_eq!(params.get("id"), Some(&Value::Integer(7)));
        assert_eq!(
            params.get("limit"),
            Some(&Value::Integer(EXPAND_LIMIT as i64))
        );
        assert_eq!(params.len(), 2);

        let out = ExpandRequest {
            direction: Direction::Outgoing,
            ..ExpandRequest::all(7)
        };
        let (statement, params) = statement_for(&out);
        assert_eq!(statement, EXPAND_DIRECTION);
        assert_eq!(params.get("outgoing"), Some(&Value::Boolean(true)));

        let typed = ExpandRequest {
            rel_type: Some("KNOWS".into()),
            ..ExpandRequest::all(7)
        };
        let (statement, params) = statement_for(&typed);
        assert_eq!(statement, EXPAND_TYPE);
        assert_eq!(params.get("type"), Some(&Value::String("KNOWS".into())));
        assert!(!params.contains_key("outgoing"));

        let (statement, params) = statement_for(&ExpandRequest::group(7, "KNOWS", false));
        assert_eq!(statement, NEIGHBOURS);
        assert_eq!(params.get("outgoing"), Some(&Value::Boolean(false)));
        assert_eq!(params.get("skip"), Some(&Value::Integer(0)));
        assert_eq!(params.get("type"), Some(&Value::String("KNOWS".into())));
    }

    #[test]
    fn every_statement_is_bounded_and_takes_its_values_as_parameters() {
        for statement in [EXPAND_ALL, EXPAND_DIRECTION, EXPAND_TYPE, NEIGHBOURS] {
            assert!(statement.contains("LIMIT $limit"), "{statement}");
            assert!(statement.contains("id(n) = $id"), "{statement}");
            assert!(!statement.to_uppercase().contains("CREATE"));
            assert!(!statement.to_uppercase().contains("DELETE"));
            assert!(!statement.to_uppercase().contains("SET "));
        }
    }
}
