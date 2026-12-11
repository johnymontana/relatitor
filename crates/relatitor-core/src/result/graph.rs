//! The distinct nodes and relationships in a result, for the graph view.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::value::{Node, Relationship, Value};

/// Nodes and relationships, each listed once, in the order they first appear.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub relationships: Vec<Relationship>,
}

impl Graph {
    /// Every node and relationship inside `values`, at any depth: in a cell,
    /// a list, a map or a path. A node or relationship met again is skipped,
    /// matched by id.
    pub fn from_values<'a>(values: impl IntoIterator<Item = &'a Value>) -> Self {
        let mut graph = Collector::default();
        let mut stack: Vec<&Value> = values.into_iter().collect();
        stack.reverse();
        while let Some(value) = stack.pop() {
            match value {
                Value::Node(node) => graph.node(node),
                Value::Relationship(rel) => graph.relationship(rel),
                Value::Path(path) => {
                    // Interleave so the order reads along the path.
                    for (i, node) in path.nodes.iter().enumerate() {
                        graph.node(node);
                        if let Some(rel) = path.relationships.get(i) {
                            graph.relationship(rel);
                        }
                    }
                }
                Value::List(items) => stack.extend(items.iter().rev()),
                Value::Map(map) => stack.extend(map.values().rev()),
                _ => {}
            }
        }
        graph.graph
    }

    /// Relationships whose start or end node is not in the graph. The graph
    /// view needs both ends, so it can fetch these or leave the edges out.
    pub fn dangling_relationships(&self) -> impl Iterator<Item = &Relationship> {
        let ids: HashSet<i64> = self.nodes.iter().map(|n| n.id).collect();
        self.relationships
            .iter()
            .filter(move |r| !ids.contains(&r.start) || !ids.contains(&r.end))
    }
}

#[derive(Default)]
struct Collector {
    graph: Graph,
    node_ids: HashSet<i64>,
    relationship_ids: HashSet<i64>,
}

impl Collector {
    fn node(&mut self, node: &Node) {
        if self.node_ids.insert(node.id) {
            self.graph.nodes.push(node.clone());
        }
    }

    fn relationship(&mut self, rel: &Relationship) {
        if self.relationship_ids.insert(rel.id) {
            self.graph.relationships.push(rel.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::result::value::{Map, Path};

    fn node(id: i64) -> Node {
        Node {
            id,
            labels: vec!["Person".into()],
            properties: Map::new(),
        }
    }

    fn rel(id: i64, start: i64, end: i64) -> Relationship {
        Relationship {
            id,
            start,
            end,
            rel_type: "KNOWS".into(),
            properties: Map::new(),
        }
    }

    #[test]
    fn collects_each_element_once_in_first_seen_order() {
        let path = Value::Path(Path {
            nodes: vec![node(1), node(2), node(3)],
            relationships: vec![rel(10, 1, 2), rel(11, 3, 2)],
        });
        let nested = Value::Map(Map::from([(
            "friends".to_owned(),
            Value::List(vec![Value::Node(node(4)), Value::Node(node(2))]),
        )]));
        let row = [
            Value::Node(node(2)),
            path,
            Value::Relationship(rel(10, 1, 2)),
            nested,
            Value::Integer(5),
        ];
        let graph = Graph::from_values(&row);
        let nodes: Vec<i64> = graph.nodes.iter().map(|n| n.id).collect();
        let rels: Vec<i64> = graph.relationships.iter().map(|r| r.id).collect();
        assert_eq!(nodes, [2, 1, 3, 4]);
        assert_eq!(rels, [10, 11]);
        assert_eq!(graph.dangling_relationships().count(), 0);
    }

    #[test]
    fn reports_relationships_without_both_ends() {
        let graph = Graph::from_values(&[Value::Node(node(1)), Value::Relationship(rel(7, 1, 9))]);
        let dangling: Vec<i64> = graph.dangling_relationships().map(|r| r.id).collect();
        assert_eq!(dangling, [7]);
    }
}
