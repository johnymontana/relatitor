//! Read-only browser views (#90). The worker runs the same guarded statements
//! as Query. Every lens and the inspector refer to the same returned nodes.

pub mod contents;

pub mod catalog;
pub mod diff;
pub mod matching;
pub mod overlay;
pub mod source;

use crate::explore::projection::{self, Property};
use crate::geo;
use crate::result::{Date, Graph, Value};
use crate::vectors::VectorData;
use std::collections::BTreeMap;

/// Headline counts cover the full store. The initial view keeps isolated
/// nodes as well as edges, and is explicitly described as a sample.
pub use crate::catalog::reads::{EDGE_COUNT, NODE_COUNT};
pub const SAMPLE: &str = "MATCH (n) OPTIONAL MATCH (n)-[r]->(m) RETURN n, r, m LIMIT 200";

/// A WGS-84 position or projected vector in the unit square.
#[derive(Clone, Copy, Debug)]
pub struct Dot {
    pub id: i64,
    pub x: f32,
    pub y: f32,
}

#[derive(Default)]
pub struct Lenses {
    pub places: Vec<Dot>,
    pub days: BTreeMap<Date, Vec<i64>>,
    pub texts: Vec<(i64, String)>,
    pub vectors: Option<Property>,
}

impl Lenses {
    pub fn profile(graph: &Graph) -> Self {
        let mut lenses = Self::default();
        for node in &graph.nodes {
            for (key, value) in &node.properties {
                let day = match value {
                    Value::Date(d) => Some(*d),
                    Value::DateTime(dt) => Some(dt.date),
                    Value::LocalDateTime(dt) => Some(dt.date),
                    _ => None,
                };
                if let Some(day) = day {
                    let ids = lenses.days.entry(day).or_default();
                    if ids.last() != Some(&node.id) {
                        ids.push(node.id);
                    }
                }
                match value {
                    Value::Point(p) => {
                        if let Some((x, y)) = geo::locate(p) {
                            lenses.places.push(Dot { id: node.id, x, y });
                        }
                    }
                    Value::String(text)
                        if !text.trim().is_empty()
                            && matches!(
                                key.to_lowercase().as_str(),
                                "body" | "text" | "content" | "chunk" | "description"
                            ) =>
                    {
                        lenses.texts.push((node.id, key.clone()));
                    }
                    _ if lenses.vectors.is_none() => {
                        if let Some(vector) = VectorData::from_value(value)
                            && let Some(label) = node.labels.first()
                        {
                            lenses.vectors = Some(Property {
                                name: key.clone(),
                                label: label.clone(),
                                dimension: vector.dimension(),
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
        lenses
    }

    /// Keep this operation bounded on the UI thread. A result can contain
    /// thousands of vectors inside a single collection, even after row limits.
    pub fn project(&self, graph: &Graph) -> Result<Vec<Dot>, String> {
        let property = self.vectors.as_ref().ok_or("No vector property.")?;
        let max_rows = (256 * 1024usize)
            .checked_div(property.dimension)
            .unwrap_or(0)
            .min(1000);
        if max_rows < 2 {
            return Err("Choose a vector property with fewer dimensions.".into());
        }
        let rows = graph
            .nodes
            .iter()
            .filter(|node| node.labels.contains(&property.label))
            .filter_map(|node| {
                Some((
                    node.id,
                    VectorData::from_value(node.properties.get(&property.name)?)?.values,
                ))
            })
            .take(max_rows);
        let result = projection::from_rows(property.clone(), rows).map_err(|e| e.to_string())?;
        let range = |axis: fn(&projection::Point) -> f64| {
            result
                .points
                .iter()
                .map(axis)
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| {
                    (a.min(v), b.max(v))
                })
        };
        let x = range(|p| p.x);
        let y = range(|p| p.y);
        let scale = |v, (lo, hi): (f64, f64)| {
            if lo < hi {
                ((v - lo) / (hi - lo)) as f32
            } else {
                0.5
            }
        };
        Ok(result
            .points
            .into_iter()
            .map(|p| Dot {
                id: p.id,
                x: scale(p.x, x),
                y: 1. - scale(p.y, y),
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::result::{Map, Node, Point, Vector};

    #[test]
    fn typed_results_drive_all_browser_lenses_without_new_reads() {
        let d = Date {
            year: 2026,
            month: 12,
            day: 14,
        };
        let graph = Graph {
            nodes: (1..=3)
                .map(|id| Node {
                    id,
                    labels: vec!["Place".into()],
                    properties: Map::from([
                        (
                            "where".into(),
                            Value::Point(Point {
                                srid: 4326,
                                x: 12.,
                                y: 52.,
                                z: None,
                            }),
                        ),
                        ("when".into(), Value::Date(d)),
                        ("also".into(), Value::Date(d)),
                        ("body".into(), Value::String("A source".into())),
                        (
                            "embedding".into(),
                            Value::Vector(Vector::float32(&[1., id as f32])),
                        ),
                    ]),
                })
                .collect(),
            relationships: vec![],
        };
        let lenses = Lenses::profile(&graph);
        assert_eq!(lenses.places.len(), 3);
        assert_eq!(lenses.days[&d], [1, 2, 3]);
        assert_eq!(lenses.texts.len(), 3);
        let plot = lenses.project(&graph).unwrap();
        assert_eq!(plot.len(), 3);
        assert!(
            plot.iter()
                .all(|p| (0.0..=1.).contains(&p.x) && (0.0..=1.).contains(&p.y))
        );
    }
}
