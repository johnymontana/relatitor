use super::super::{Change, ElementId, Target};
use super::Problem;
use crate::result::{Map, ResultSet, Value};
use crate::session::{Params, SessionError};
use std::collections::{BTreeMap, BTreeSet};

pub(super) type Overlay = BTreeMap<Target, Entity>;

#[derive(Default)]
pub(super) struct Entity {
    pub owners: Vec<String>,
    pub properties: Map,
    pub ends: Option<(ElementId, ElementId)>,
    /// Index of the change responsible for this property or label.
    pub changed: BTreeMap<String, usize>,
    pub labels: Option<usize>,
    pub added: BTreeMap<String, usize>,
    pub deleted: bool,
}

impl Entity {
    pub fn index(&self, key: &str) -> Option<usize> {
        self.changed.get(key).copied().or(self.labels)
    }
}

fn target(change: &Change) -> Target {
    match change {
        Change::CreateNode { temporary, .. } => Target::Node(ElementId::Temporary(*temporary)),
        Change::CreateRelationship { temporary, .. } => {
            Target::Relationship(ElementId::Temporary(*temporary))
        }
        Change::DeleteNode { id, .. }
        | Change::AddLabel { id, .. }
        | Change::RemoveLabel { id, .. } => Target::Node(*id),
        Change::DeleteRelationship { id } => Target::Relationship(*id),
        Change::SetProperty { target, .. } | Change::RemoveProperty { target, .. } => *target,
    }
}

pub(super) fn overlay(
    changes: &[Change],
    check_ends: bool,
    read: &mut impl FnMut(&str, &Params) -> Result<ResultSet, SessionError>,
    problems: &mut Vec<Problem>,
) -> Result<Overlay, SessionError> {
    let mut graph = Overlay::new();
    let mut nodes = BTreeSet::new();
    let mut rels = BTreeSet::new();
    for change in changes {
        match target(change) {
            Target::Node(id) => {
                nodes.insert(id);
            }
            Target::Relationship(id) => {
                rels.insert(id);
            }
        }
        if let Change::CreateRelationship { start, end, .. } = change {
            nodes.extend([*start, *end]);
        }
    }
    if check_ends {
        // Relabelling either end can invalidate an otherwise unchanged edge.
        // Page through ids only, then read each affected element once below.
        let changed: BTreeSet<_> = changes
            .iter()
            .filter_map(|change| match change {
                Change::AddLabel {
                    id: ElementId::Stored(id),
                    ..
                }
                | Change::RemoveLabel {
                    id: ElementId::Stored(id),
                    ..
                } => Some(*id),
                _ => None,
            })
            .collect();
        let ids: Vec<_> = changed.into_iter().map(Value::Integer).collect();
        for batch in ids.chunks(512) {
            let mut after = -1;
            loop {
                let rows = read(
                    "MATCH (a)-[r]->(b) WHERE id(r) > $after AND (id(a) IN $ids OR id(b) IN $ids) RETURN id(r) AS rid ORDER BY rid LIMIT 512",
                    &Params::from([
                        ("ids".into(), Value::List(batch.to_vec())),
                        ("after".into(), Value::Integer(after)),
                    ]),
                )?;
                for row in &rows.rows {
                    let Some(Value::Integer(id)) = row
                        .first()
                        .filter(|v| matches!(v, Value::Integer(id) if *id>after))
                    else {
                        return Err(SessionError::Engine {
                            message: "Could not read incident relationships in order.".into(),
                        });
                    };
                    rels.insert(ElementId::Stored(*id));
                    after = *id;
                }
                if rows.rows.len() < 512 {
                    break;
                }
            }
        }
    }
    for relationships in [true, false] {
        let ids: Vec<_> = if relationships { &rels } else { &nodes }
            .iter()
            .filter_map(|id| match id {
                ElementId::Stored(n) => Some(Value::Integer(*n)),
                _ => None,
            })
            .collect();
        let query = if relationships {
            "MATCH ()-[r]->() WHERE id(r) IN $ids RETURN r LIMIT $limit"
        } else {
            "MATCH (n) WHERE id(n) IN $ids RETURN n LIMIT $limit"
        };
        for batch in ids.chunks(512) {
            let rows = read(
                query,
                &Params::from([
                    ("ids".into(), Value::List(batch.to_vec())),
                    ("limit".into(), Value::Integer(batch.len() as i64)),
                ]),
            )?;
            for row in rows.rows {
                match row.into_iter().next() {
                    Some(Value::Node(n)) => {
                        graph.insert(
                            Target::Node(ElementId::Stored(n.id)),
                            Entity {
                                owners: n.labels,
                                properties: n.properties,
                                ..Default::default()
                            },
                        );
                    }
                    Some(Value::Relationship(r)) => {
                        let ends = (ElementId::Stored(r.start), ElementId::Stored(r.end));
                        nodes.extend([ends.0, ends.1]);
                        graph.insert(
                            Target::Relationship(ElementId::Stored(r.id)),
                            Entity {
                                owners: vec![r.rel_type],
                                properties: r.properties,
                                ends: Some(ends),
                                ..Default::default()
                            },
                        );
                    }
                    _ => {
                        return Err(SessionError::Engine {
                            message: "The edit target could not be read.".into(),
                        });
                    }
                }
            }
        }
    }
    for (i, change) in changes.iter().enumerate() {
        let at = target(change);
        match change {
            Change::CreateNode {
                labels, properties, ..
            } => {
                graph.insert(
                    at,
                    Entity {
                        owners: labels.clone(),
                        added: labels.iter().map(|l| (l.clone(), i)).collect(),
                        properties: properties.clone(),
                        labels: Some(i),
                        ..Default::default()
                    },
                );
                continue;
            }
            Change::CreateRelationship {
                start,
                end,
                kind,
                properties,
                ..
            } => {
                graph.insert(
                    at,
                    Entity {
                        owners: vec![kind.clone()],
                        properties: properties.clone(),
                        ends: Some((*start, *end)),
                        labels: Some(i),
                        ..Default::default()
                    },
                );
                continue;
            }
            _ => {}
        }
        let Some(entity) = graph.get_mut(&at).filter(|e| !e.deleted) else {
            problems.push(Problem::new(
                i,
                true,
                "Edit target",
                "The target no longer exists.",
                "Remove this change or restore its creation.",
            ));
            continue;
        };
        match change {
            Change::SetProperty { key, value, .. } if value != &Value::Null => {
                entity.properties.insert(key.clone(), value.clone());
                entity.changed.insert(key.clone(), i);
            }
            Change::SetProperty { key, .. } | Change::RemoveProperty { key, .. } => {
                entity.properties.remove(key);
                entity.changed.insert(key.clone(), i);
            }
            Change::AddLabel { label, .. } => {
                if !entity.owners.contains(label) {
                    entity.owners.push(label.clone());
                    entity.added.insert(label.clone(), i);
                    entity.labels = Some(i);
                }
            }
            Change::RemoveLabel { label, .. } => {
                entity.owners.retain(|l| l != label);
                entity.added.remove(label);
                entity.labels = Some(i);
            }
            Change::DeleteNode { .. } | Change::DeleteRelationship { .. } => entity.deleted = true,
            _ => unreachable!("creates handled first"),
        }
    }
    Ok(graph)
}
