//! Write a composed graph into a new store of its own. Values go in as
//! parameters; labels and types are quoted names.

use std::collections::BTreeMap;
use std::path::Path;

use super::merge::Graph;
use crate::cypher::quote_name;
use crate::engine::RelateEngine;
use crate::result::{Map, Value};
use crate::session::{CancelToken, Params, RunOptions, Session, SessionError};

const BATCH: usize = 5_000;

pub(super) fn write(path: &Path, graph: &Graph, cancel: &CancelToken) -> Result<(), SessionError> {
    let writer = Session::create_writer(&RelateEngine, path, false)?;
    let run = |statement: &str, rows: Vec<Value>| {
        if cancel.is_cancelled() {
            return Err(SessionError::Cancelled);
        }
        let params = Params::from([("rows".into(), Value::List(rows))]);
        writer
            .run(statement, params, RunOptions::background())
            .wait()
    };

    let mut by_labels: BTreeMap<&[String], Vec<usize>> = BTreeMap::new();
    for (i, node) in graph.nodes.iter().enumerate() {
        by_labels.entry(&node.labels).or_default().push(i);
    }
    let mut ids = vec![0; graph.nodes.len()];
    for (labels, nodes) in by_labels {
        let labels: String = labels
            .iter()
            .map(|l| format!(":{}", quote_name(l)))
            .collect();
        let statement =
            format!("UNWIND $rows AS row CREATE (n{labels}) SET n = row.props RETURN row.i, id(n)");
        for batch in nodes.chunks(BATCH) {
            let rows = batch
                .iter()
                .map(|&i| {
                    row([
                        ("i", Value::Integer(i as i64)),
                        ("props", props(&graph.nodes[i].props)),
                    ])
                })
                .collect();
            for created in run(&statement, rows)?.rows {
                if let [Value::Integer(i), Value::Integer(id)] = created.as_slice() {
                    ids[*i as usize] = *id;
                }
            }
        }
    }

    let mut by_kind: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, rel) in graph.rels.iter().enumerate() {
        by_kind.entry(&rel.kind).or_default().push(i);
    }
    for (kind, rels) in by_kind {
        let statement = format!(
            "UNWIND $rows AS row MATCH (a) WHERE id(a) = row.a MATCH (b) WHERE id(b) = row.b \
             CREATE (a)-[r:{}]->(b) SET r = row.props",
            quote_name(kind)
        );
        for batch in rels.chunks(BATCH) {
            let rows = batch
                .iter()
                .map(|&i| {
                    let rel = &graph.rels[i];
                    row([
                        ("a", Value::Integer(ids[rel.start])),
                        ("b", Value::Integer(ids[rel.end])),
                        ("props", props(&rel.props)),
                    ])
                })
                .collect();
            run(&statement, rows)?;
        }
    }
    writer.submit(|engine, _| engine.checkpoint_now()).wait()
}

fn row<const N: usize>(fields: [(&str, Value); N]) -> Value {
    Value::Map(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

fn props(props: &Map) -> Value {
    Value::Map(props.clone())
}
