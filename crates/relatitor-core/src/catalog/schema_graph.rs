//! The schema's patterns: which relationship types join which labels, for the
//! schema graph on the Overview (issue #19).
//!
//! Relate 1.6.0 answers [`SCHEMA_VISUALIZATION`] under safe mode with one
//! row of two columns, `nodes` and `relationships` (`tests/catalog.rs` pins
//! them). The nodes are virtual, one per label, with negative ids; each
//! relationship joins two of them by those ids, and a type that joins a label
//! to itself comes back as a loop. [`schema_patterns`] turns the row into
//! `(from label, type, to label)` patterns. No label name goes into the
//! statement, and no engine message text is read.

use std::collections::{BTreeSet, HashMap};

use crate::result::{ResultSet, Value};
use crate::session::{Params, Pending, RunOptions, Session, SessionError};

/// The statement that reads the schema's patterns.
pub const SCHEMA_VISUALIZATION: &str = "CALL db.schema.visualization()";

/// The default procedure combines every start label with every end label
/// of a type. Drafts and Ask need only pairs that actually occur.
pub(crate) const OBSERVED: &str = "CALL db.schema.visualization($synthesize)";

pub(crate) fn observed_patterns(
    engine: &mut dyn crate::engine::EngineSession,
    options: &RunOptions,
    cancel: &crate::session::CancelToken,
) -> Result<Vec<SchemaPattern>, SessionError> {
    let params = Params::from([("synthesize".into(), Value::Boolean(false))]);
    schema_patterns(&engine.run(OBSERVED, &params, options, cancel)?)
}

/// Nodes with label `from` have relationships of type `rel_type` to nodes
/// with label `to`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SchemaPattern {
    pub from: String,
    pub rel_type: String,
    pub to: String,
}

impl SchemaPattern {
    pub fn new(from: &str, rel_type: &str, to: &str) -> Self {
        Self {
            from: from.to_owned(),
            rel_type: rel_type.to_owned(),
            to: to.to_owned(),
        }
    }
}

/// The patterns in a result of [`SCHEMA_VISUALIZATION`], sorted, each once.
///
/// The columns are found by name. A virtual node with several labels stands
/// for each of them; one with none is known by its `name` property. A
/// relationship whose end is not among the nodes is left out. A missing
/// column is an error that names it.
pub fn schema_patterns(result: &ResultSet) -> Result<Vec<SchemaPattern>, SessionError> {
    let nodes_at = column(result, "nodes")?;
    let relationships_at = column(result, "relationships")?;

    let mut labels: HashMap<i64, Vec<String>> = HashMap::new();
    for row in &result.rows {
        for value in items(row.get(nodes_at)) {
            if let Value::Node(node) = value {
                let names = if node.labels.is_empty() {
                    match node.properties.get("name") {
                        Some(Value::String(name)) => vec![name.clone()],
                        _ => Vec::new(),
                    }
                } else {
                    node.labels.clone()
                };
                labels.entry(node.id).or_default().extend(names);
            }
        }
    }

    let mut patterns = BTreeSet::new();
    for row in &result.rows {
        for value in items(row.get(relationships_at)) {
            let Value::Relationship(rel) = value else {
                continue;
            };
            let (Some(froms), Some(tos)) = (labels.get(&rel.start), labels.get(&rel.end)) else {
                continue;
            };
            for from in froms {
                for to in tos {
                    patterns.insert(SchemaPattern::new(from, &rel.rel_type, to));
                }
            }
        }
    }
    Ok(patterns.into_iter().collect())
}

/// The observed endpoint pairs for the Overview cache shared with Ask.
/// A synthesized pair would suggest questions about links that never occur.
pub fn load_observed_patterns(
    session: &Session,
    options: RunOptions,
) -> Pending<Vec<SchemaPattern>> {
    let options = options.as_background();
    session.submit(move |engine, cancel| observed_patterns(engine, &options, cancel))
}

/// The schema's patterns from an open session, in one job on the session's
/// thread. Returns at once. Runs with the catalog's options: the caller's
/// safe mode, no row limit, a timeout always (ADR-0048), the data namespace.
pub fn load_schema_patterns(session: &Session, options: RunOptions) -> Pending<Vec<SchemaPattern>> {
    let options = options.as_background();
    session.submit(move |engine, cancel| {
        let result = engine.run(SCHEMA_VISUALIZATION, &Params::new(), &options, cancel)?;
        schema_patterns(&result)
    })
}

fn column(result: &ResultSet, name: &str) -> Result<usize, SessionError> {
    result
        .column_index(name)
        .ok_or_else(|| SessionError::Engine {
            message: format!("`{SCHEMA_VISUALIZATION}` returned no `{name}` column"),
        })
}

/// The values in a list cell; a single value stands for itself.
fn items(cell: Option<&Value>) -> &[Value] {
    match cell {
        Some(Value::List(items)) => items,
        Some(value) => std::slice::from_ref(value),
        None => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::result::{
        Column, ColumnType, Map, Node, QueryKind, Relationship, ResultSet, Timings,
    };

    fn result(columns: &[&str], rows: Vec<Vec<Value>>) -> ResultSet {
        ResultSet {
            columns: columns
                .iter()
                .map(|name| Column {
                    name: (*name).to_owned(),
                    column_type: ColumnType::List,
                })
                .collect(),
            kept_rows: rows.len() as u64,
            total_rows: rows.len() as u64,
            rows,
            truncated: false,
            query_kind: QueryKind::Read,
            timings: Timings::default(),
            plan: None,
            notifications: Vec::new(),
        }
    }

    fn node(id: i64, labels: &[&str]) -> Value {
        Value::Node(Node {
            id,
            labels: labels.iter().map(|l| (*l).to_owned()).collect(),
            properties: Map::new(),
        })
    }

    fn rel(id: i64, start: i64, end: i64, rel_type: &str) -> Value {
        Value::Relationship(Relationship {
            id,
            start,
            end,
            rel_type: rel_type.to_owned(),
            properties: Map::new(),
        })
    }

    /// The row Relate 1.6.0 returns for the `basic` fixture, in shape.
    fn basic_row() -> Vec<Value> {
        vec![
            Value::List(vec![
                node(-1, &["City"]),
                node(-2, &["Company"]),
                node(-3, &["Person"]),
            ]),
            Value::List(vec![
                rel(-4, -3, -3, "KNOWS"),
                rel(-5, -3, -1, "LIVES_IN"),
                rel(-6, -3, -2, "WORKS_AT"),
                // Seen twice: kept once.
                rel(-7, -3, -2, "WORKS_AT"),
            ]),
        ]
    }

    #[test]
    fn virtual_ids_become_label_names() {
        let patterns =
            schema_patterns(&result(&["nodes", "relationships"], vec![basic_row()])).unwrap();
        assert_eq!(
            patterns,
            [
                SchemaPattern::new("Person", "KNOWS", "Person"),
                SchemaPattern::new("Person", "LIVES_IN", "City"),
                SchemaPattern::new("Person", "WORKS_AT", "Company"),
            ]
        );
    }

    #[test]
    fn columns_are_found_by_name() {
        let row = basic_row();
        let swapped = vec![row[1].clone(), row[0].clone()];
        let patterns =
            schema_patterns(&result(&["relationships", "nodes"], vec![swapped])).unwrap();
        assert_eq!(patterns.len(), 3);
    }

    #[test]
    fn a_node_with_two_labels_stands_for_each() {
        let row = vec![
            Value::List(vec![node(-1, &["A", "B"]), node(-2, &["C"])]),
            Value::List(vec![rel(-3, -1, -2, "R"), rel(-4, -2, -9, "DANGLING")]),
        ];
        let patterns = schema_patterns(&result(&["nodes", "relationships"], vec![row])).unwrap();
        assert_eq!(
            patterns,
            [
                SchemaPattern::new("A", "R", "C"),
                SchemaPattern::new("B", "R", "C")
            ]
        );
    }

    #[test]
    fn an_empty_store_has_no_patterns() {
        let row = vec![Value::List(Vec::new()), Value::List(Vec::new())];
        let patterns = schema_patterns(&result(&["nodes", "relationships"], vec![row])).unwrap();
        assert!(patterns.is_empty());
        let none = schema_patterns(&result(&["nodes", "relationships"], Vec::new())).unwrap();
        assert!(none.is_empty());
    }

    #[test]
    fn a_missing_column_is_named() {
        let err =
            schema_patterns(&result(&["nodes"], vec![vec![Value::List(Vec::new())]])).unwrap_err();
        match err {
            SessionError::Engine { message } => assert!(message.contains("`relationships`")),
            other => panic!("not an engine error: {other:?}"),
        }
    }
}
