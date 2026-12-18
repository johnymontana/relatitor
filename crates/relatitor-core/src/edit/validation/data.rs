use super::super::{Change, ElementId, Target};
use super::{Problem, ReviewedFields};
use crate::result::{Map, ResultSet, Value, node_caption, relationship_caption};
use crate::session::{Params, SessionError};
use std::collections::{BTreeMap, BTreeSet};

pub(super) type Overlay = BTreeMap<Target, Entity>;

#[derive(Default)]
pub(super) struct Entity {
    pub caption: String,
    pub original: Map,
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

pub(super) fn load(
    changes: &[Change],
    check_ends: bool,
    read: &mut impl FnMut(&str, &Params) -> Result<ResultSet, SessionError>,
) -> Result<Overlay, SessionError> {
    let mut graph = Overlay::new();
    let mut nodes = BTreeSet::new();
    let mut rels = BTreeSet::new();
    for change in changes {
        match change.target() {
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
        incident_relationships(changes, read, &mut rels)?;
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
                                caption: node_caption(&n),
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
                                caption: relationship_caption(&r),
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
    Ok(graph)
}

fn incident_relationships(
    changes: &[Change],
    read: &mut impl FnMut(&str, &Params) -> Result<ResultSet, SessionError>,
    rels: &mut BTreeSet<ElementId>,
) -> Result<(), SessionError> {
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
    Ok(())
}

pub(super) fn replay(graph: &mut Overlay, changes: &[Change], problems: &mut Vec<Problem>) {
    for (i, change) in changes.iter().enumerate() {
        let at = change.target();
        match change {
            Change::CreateNode {
                labels, properties, ..
            } => {
                graph.insert(
                    at,
                    Entity {
                        caption: labels.join(", "),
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
                        caption: kind.clone(),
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
            Change::SetProperty { key, .. } | Change::RemoveProperty { key, .. } => {
                let prior = match change {
                    Change::SetProperty { value, .. } if value != &Value::Null => {
                        entity.properties.insert(key.clone(), value.clone())
                    }
                    _ => entity.properties.remove(key),
                };
                // Keep just the first displaced value, never an intermediate
                // edit or an initializer from a pending CREATE.
                if entity.changed.insert(key.clone(), i).is_none()
                    && matches!(
                        at,
                        Target::Node(ElementId::Stored(_))
                            | Target::Relationship(ElementId::Stored(_))
                    )
                    && let Some(value) = prior
                {
                    entity.original.insert(key.clone(), value);
                }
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
}

// Project only explicitly edited fields. A detached endpoint also removes
// a relationship, even when no DELETE in the stage names the edge.
pub(super) fn reviewed_fields(
    graph: Overlay,
    changes: &[Change],
) -> BTreeMap<Target, ReviewedFields> {
    let detached = changes
        .iter()
        .filter_map(|change| match change {
            Change::DeleteNode { id, detach: true } => Some(*id),
            _ => None,
        })
        .collect::<BTreeSet<_>>();
    graph
        .into_iter()
        .filter(|(_, entity)| !entity.changed.is_empty())
        .map(|(target, entity)| {
            let deleted = entity.deleted
                || entity
                    .ends
                    .is_some_and(|(a, b)| detached.contains(&a) || detached.contains(&b));
            (
                target,
                ReviewedFields {
                    caption: entity.caption,
                    original: entity.original,
                    last: entity.changed,
                    deleted,
                },
            )
        })
        .collect()
}
