//! Write a composed graph into a new store of its own, in one transaction:
//! a failure leaves no partial graph. Values go in as parameters; labels and
//! types are quoted names.

use std::collections::BTreeMap;
use std::path::Path;

use super::super::read::wait;
use super::explain::{Explanations, Pending};
use super::merge::{OutNode, OutRel};
use crate::cypher::quote_name;
use crate::engine::{RelateEngine, WriteTransaction};
use crate::result::Value;
use crate::session::{CancelToken, Params, RunOptions, Session, SessionError};

const BATCH: usize = 5_000;

pub(super) fn write(
    path: &Path,
    nodes: Vec<OutNode>,
    rels: Vec<OutRel>,
    explanations: Pending,
    cancel: &CancelToken,
) -> Result<Explanations, SessionError> {
    let writer = Session::create_writer(&RelateEngine, path, false)?;
    let pending = writer.submit(move |engine, cancel| {
        let mut tx = engine.begin_write(&RunOptions::background(), false, cancel)?;
        let ids = write_nodes(tx.as_mut(), &nodes)?;
        write_rels(tx.as_mut(), &rels, &ids)?;
        tx.commit()?;
        engine.checkpoint_now()?;
        Ok(explanations.bind(&nodes, &rels, &ids))
    });
    wait(pending, cancel)
}

fn rows_param(rows: Vec<Value>) -> Params {
    Params::from([("rows".into(), Value::List(rows))])
}

/// Creates the nodes, grouped by label set, and returns each one's new id.
fn write_nodes(tx: &mut dyn WriteTransaction, nodes: &[OutNode]) -> Result<Vec<i64>, SessionError> {
    let mut by_labels: BTreeMap<&[String], Vec<usize>> = BTreeMap::new();
    for (i, node) in nodes.iter().enumerate() {
        by_labels.entry(&node.labels).or_default().push(i);
    }
    let mut ids = vec![None; nodes.len()];
    for (labels, members) in by_labels {
        let labels: String = labels
            .iter()
            .map(|l| format!(":{}", quote_name(l)))
            .collect();
        let statement =
            format!("UNWIND $rows AS row CREATE (n{labels}) SET n = row.props RETURN row.i, id(n)");
        for batch in members.chunks(BATCH) {
            let rows = batch
                .iter()
                .map(|&i| {
                    row([
                        ("i", Value::Integer(i as i64)),
                        ("props", Value::Map(nodes[i].props.clone())),
                    ])
                })
                .collect();
            for created in tx.run(&statement, &rows_param(rows))?.rows {
                record_created(&mut ids, created)?;
            }
        }
    }
    ids.into_iter()
        .map(|id| id.ok_or_else(|| unexpected("a composed node was not created")))
        .collect()
}

/// Keeps the id the engine gave the node at the echoed index. An index out
/// of range, a node created twice or a row of another shape fails the write.
fn record_created(ids: &mut [Option<i64>], row: Vec<Value>) -> Result<(), SessionError> {
    let [Value::Integer(i), Value::Integer(id)] = row.as_slice() else {
        return Err(unexpected("an unexpected row came back"));
    };
    let slot = usize::try_from(*i)
        .ok()
        .and_then(|i| ids.get_mut(i))
        .ok_or_else(|| unexpected("an echoed index is out of range"))?;
    if slot.replace(*id).is_some() {
        return Err(unexpected("a node was created twice"));
    }
    Ok(())
}

fn write_rels(
    tx: &mut dyn WriteTransaction,
    rels: &[OutRel],
    ids: &[i64],
) -> Result<(), SessionError> {
    let mut by_kind: BTreeMap<&str, Vec<&OutRel>> = BTreeMap::new();
    for rel in rels {
        by_kind.entry(&rel.kind).or_default().push(rel);
    }
    for (kind, members) in by_kind {
        let statement = format!(
            "UNWIND $rows AS row MATCH (a) WHERE id(a) = row.a MATCH (b) WHERE id(b) = row.b \
             CREATE (a)-[r:{}]->(b) SET r = row.props RETURN count(r)",
            quote_name(kind)
        );
        for batch in members.chunks(BATCH) {
            let rows = batch
                .iter()
                .map(|rel| {
                    row([
                        ("a", Value::Integer(ids[rel.start])),
                        ("b", Value::Integer(ids[rel.end])),
                        ("props", Value::Map(rel.props.clone())),
                    ])
                })
                .collect();
            let created = tx.run(&statement, &rows_param(rows))?.rows;
            if created != [[Value::Integer(batch.len() as i64)]] {
                return Err(unexpected("a composed relationship was not created"));
            }
        }
    }
    Ok(())
}

fn row<const N: usize>(fields: [(&str, Value); N]) -> Value {
    Value::Map(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

fn unexpected(what: &str) -> SessionError {
    SessionError::Engine {
        message: format!("Could not write the composed graph: {what}."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unexpected_created_row_fails_the_write() {
        let mut ids = vec![None; 2];
        let ok = vec![Value::Integer(1), Value::Integer(40)];
        assert!(record_created(&mut ids, ok.clone()).is_ok());
        assert_eq!(ids, [None, Some(40)]);
        assert!(record_created(&mut ids, ok).is_err(), "created twice");
        let out_of_range = vec![Value::Integer(2), Value::Integer(41)];
        assert!(record_created(&mut ids, out_of_range).is_err());
        let negative = vec![Value::Integer(-1), Value::Integer(41)];
        assert!(record_created(&mut ids, negative).is_err());
        let shape = vec![Value::Integer(0)];
        assert!(record_created(&mut ids, shape).is_err());
        assert_eq!(ids, [None, Some(40)], "nothing recorded from a bad row");
    }
}
