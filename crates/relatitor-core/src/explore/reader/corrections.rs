//! Reader corrections only build changes in the database's shared stage.
//! A merge reads all incident edges and uses a non-detaching delete. A new
//! or missed edge must fail commit instead of disappearing.
use super::{Entity, MAX_LINKS, checked, fail, id_list, limit};
use crate::{
    edit::{Change, ElementId, Stage, Target},
    result::{Node, Relationship, Value},
    session::{Pending, RunOptions, Session},
};
use std::collections::BTreeMap;

pub fn rename(stage: &mut Stage, entity: &Entity, name: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() || name == entity.name {
        return Err("Enter a different, non-empty name.".into());
    }
    let id = ElementId::Stored(entity.id);
    if stage
        .changes()
        .any(|c| matches!(c,Change::DeleteNode{id:n,..} if *n==id))
    {
        return Err("This entity is already staged for deletion.".into());
    }
    stage.push(Change::SetProperty {
        target: Target::Node(id),
        key: entity.name_key.clone(),
        value: Value::String(name.into()),
    });
    Ok(())
}

pub fn unlink(stage: &mut Stage, entity: &Entity) -> Result<(), String> {
    let ids: Vec<_> = entity
        .links
        .iter()
        .map(|id| ElementId::Stored(*id))
        .collect();
    if ids.is_empty()
        || stage
            .changes()
            .any(|change| matches!(change,Change::DeleteRelationship{id} if ids.contains(id)))
    {
        return Err("This link is missing or already staged for deletion.".into());
    }
    stage.push_group(ids.into_iter().map(|id| Change::DeleteRelationship { id }));
    Ok(())
}

#[derive(Debug)]
pub struct Merge {
    source: Node,
    survivor: Node,
    edges: BTreeMap<i64, Relationship>,
}

pub fn merge(session: &Session, source: i64, survivor: i64, options: RunOptions) -> Pending<Merge> {
    session.submit(move |engine, cancel| {
        let options = RunOptions {
            safe_mode: None,
            ..options.as_background()
        };
        let mut params = limit(2);
        params.insert("ids".into(), id_list([source, survivor]));
        let rows = engine
            .run(
                "MATCH (n) WHERE id(n) IN $ids RETURN n LIMIT $limit",
                &params,
                &options,
                cancel,
            )?
            .rows;
        let mut nodes: BTreeMap<_, _> = rows
            .into_iter()
            .filter_map(|mut row| match row.pop() {
                Some(Value::Node(n)) => Some((n.id, n)),
                _ => None,
            })
            .collect();
        let source = nodes
            .remove(&source)
            .ok_or_else(|| fail("The source node is missing."))?;
        let survivor = nodes
            .remove(&survivor)
            .ok_or_else(|| fail("Choose a different existing node to keep."))?;
        let mut params = limit(MAX_LINKS);
        params.insert("id".into(), Value::Integer(source.id));
        let rows = engine
            .run(
                "MATCH (n)-[r]-(m) WHERE id(n) = $id RETURN DISTINCT r LIMIT $limit",
                &params,
                &options,
                cancel,
            )?
            .rows;
        let mut edges = BTreeMap::new();
        for mut row in checked(rows, MAX_LINKS, "links to merge")? {
            let Some(Value::Relationship(edge)) = row.pop() else {
                return Err(fail("Unexpected relationship."));
            };
            edges.insert(edge.id, edge);
        }
        Ok(Merge {
            source,
            survivor,
            edges,
        })
    })
}

impl Merge {
    pub fn stage(self, stage: &mut Stage) -> Result<(), String> {
        let from = ElementId::Stored(self.source.id);
        let keep = ElementId::Stored(self.survivor.id);
        let node = |id: &ElementId| *id == from || *id == keep;
        let edge =
            |id: &ElementId| matches!(id,ElementId::Stored(id) if self.edges.contains_key(id));
        if stage.changes().any(|change| match change {
            Change::CreateNode { .. } => false,
            Change::CreateRelationship { start, end, .. } => node(start) || node(end),
            Change::DeleteNode { id, .. }
            | Change::AddLabel { id, .. }
            | Change::RemoveLabel { id, .. } => node(id),
            Change::DeleteRelationship { id } => edge(id),
            Change::SetProperty { target, .. } | Change::RemoveProperty { target, .. } => {
                match target {
                    Target::Node(id) => node(id),
                    Target::Relationship(id) => edge(id),
                }
            }
        }) {
            return Err(
                "Review the existing edits to these nodes and their links before merging.".into(),
            );
        }
        let mut changes = vec![];
        for edge in self.edges.values() {
            changes.push(Change::DeleteRelationship {
                id: ElementId::Stored(edge.id),
            });
        }
        changes.push(Change::DeleteNode {
            id: from,
            detach: false,
        });
        for label in self.source.labels {
            if !self.survivor.labels.contains(&label) {
                changes.push(Change::AddLabel { id: keep, label });
            }
        }
        for (key, value) in self.source.properties {
            if !self.survivor.properties.contains_key(&key) {
                changes.push(Change::SetProperty {
                    target: Target::Node(keep),
                    key,
                    value,
                });
            }
        }
        let redirect = |id| {
            if id == self.source.id {
                keep
            } else {
                ElementId::Stored(id)
            }
        };
        for r in self.edges.into_values() {
            changes.push(Change::CreateRelationship {
                temporary: stage.temporary_id(),
                start: redirect(r.start),
                end: redirect(r.end),
                kind: r.rel_type,
                properties: r.properties,
            });
        }
        stage.push_group(changes);
        Ok(())
    }
}
