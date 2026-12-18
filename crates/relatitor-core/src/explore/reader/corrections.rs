//! Reader corrections only build changes in the database's shared stage.
//! A merge reads all incident edges and uses a non-detaching delete. A new
//! or missed edge must fail commit instead of disappearing.
use super::{Document, Entity, MAX_LINKS, checked, fail, id_list, limit};
use crate::{
    edit::{Change, ElementId, Stage, Target, fields::Changes},
    result::{Node, Relationship, Value},
    session::{Pending, RunOptions, Session},
};
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// A view over one writer's stage. The source, highlights and comparison
/// records always come from the unmodified document.
#[derive(Default)]
pub struct Corrections<'a> {
    fields: BTreeMap<Target, Changes<'a>>,
    new_links: HashSet<ElementId>,
    replacements: HashSet<ElementId>,
}

#[derive(Default, Debug, PartialEq, Eq)]
pub struct PendingCorrection<'a> {
    pub name: Option<&'a str>,
    pub blocked: Option<&'static str>,
}

impl<'a> Corrections<'a> {
    pub fn new(stage: &'a Stage) -> Self {
        let mut new_links = HashSet::new();
        let mut replacements = HashSet::new();
        let mut merge = None;
        for (index, change) in stage.changes().enumerate() {
            // A merge deletes the source before replacing its incident
            // links in the same group. An ordinary new edge only precludes
            // another merge, not a name correction.
            if let Change::DeleteNode { detach: false, .. } = change {
                merge = stage.group(index);
            }
            if let Change::CreateRelationship { start, end, .. } = change {
                new_links.extend([*start, *end]);
                if merge.is_some() && stage.group(index) == merge {
                    replacements.extend([*start, *end]);
                }
            }
        }
        Self {
            fields: Changes::by_target(stage),
            new_links,
            replacements,
        }
    }

    /// A node's name follows it across the document. A removed link
    /// belongs only to the occurrence that supplied its relationship id.
    pub fn pending(&self, entity: &Entity) -> PendingCorrection<'a> {
        let id = ElementId::Stored(entity.id);
        let fields = self.fields.get(&Target::Node(id));
        let value = fields.and_then(|f| f.properties.get(entity.name_key.as_str()));
        let name = match value {
            Some(Some(Value::String(text))) => Some(text.as_str()),
            _ => None,
        };
        let blocked = if fields.is_some_and(|f| f.deleted) {
            Some("Entity deletion")
        } else if entity.links.iter().any(|link| {
            self.fields
                .get(&Target::Relationship(ElementId::Stored(*link)))
                .is_some_and(|f| f.deleted)
        }) {
            Some("Link removal")
        } else if self.replacements.contains(&id) {
            // A merge may have moved more links to this entity. Removing
            // only the stored links would leave the new ones behind.
            Some("Links changing")
        } else if value.is_some() && name.is_none() {
            Some("Name changed")
        } else {
            None
        };
        PendingCorrection { name, blocked }
    }

    fn node_changed(&self, id: ElementId) -> bool {
        self.fields.contains_key(&Target::Node(id)) || self.new_links.contains(&id)
    }

    /// Omit both sides of a pending merge and entities with edits to
    /// any of their source links, including links on other chunks.
    /// A blocked source has no picker. Otherwise offer each eligible
    /// entity once, ordered by display name and stored id.
    pub fn merge_targets(&self, doc: &Document, source: i64) -> Option<BTreeSet<(String, i64)>> {
        let conflicts: HashSet<_> = doc
            .chunks
            .iter()
            .flat_map(|c| &c.entities)
            .filter(|e| {
                self.node_changed(ElementId::Stored(e.id))
                    || e.links.iter().any(|id| {
                        self.fields
                            .contains_key(&Target::Relationship(ElementId::Stored(*id)))
                    })
            })
            .map(|e| e.id)
            .collect();
        if conflicts.contains(&source) {
            return None;
        }
        Some(
            doc.chunks
                .iter()
                .flat_map(|c| &c.entities)
                .filter(|e| e.id != source && !conflicts.contains(&e.id))
                .map(|e| (e.name.clone(), e.id))
                .collect(),
        )
    }
}

fn editable_name<'a>(stage: &'a Stage, entity: &'a Entity) -> Result<&'a str, String> {
    let pending = Corrections::new(stage).pending(entity);
    if let Some(reason) = pending.blocked {
        return Err(format!(
            "{reason} pending. Review the staged changes first."
        ));
    }
    Ok(pending.name.unwrap_or(&entity.name))
}

pub fn rename(stage: &mut Stage, entity: &Entity, name: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() || name == editable_name(stage, entity)? {
        return Err("Enter a different, non-empty name.".into());
    }
    let id = ElementId::Stored(entity.id);
    stage.push(Change::SetProperty {
        target: Target::Node(id),
        key: entity.name_key.clone(),
        value: Value::String(name.into()),
    });
    Ok(())
}

pub fn unlink(stage: &mut Stage, entity: &Entity) -> Result<(), String> {
    editable_name(stage, entity)?;
    let ids: Vec<_> = entity
        .links
        .iter()
        .map(|id| ElementId::Stored(*id))
        .collect();
    if ids.is_empty() {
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
        let changes = Corrections::new(stage);
        if changes.node_changed(from)
            || changes.node_changed(keep)
            || self.edges.keys().any(|id| {
                changes
                    .fields
                    .contains_key(&Target::Relationship(ElementId::Stored(*id)))
            })
        {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn place(id: i64, link: i64) -> Entity {
        Entity {
            id,
            links: vec![link],
            name: "mill".into(),
            name_key: "title".into(),
            kind: "Place".into(),
        }
    }

    #[test]
    fn reader_pending_follows_typed_ids_and_the_last_write_to_the_name_key() {
        let mut stage = Stage::new();
        let first = place(5, 8);
        let later = place(5, 9);
        let other = place(8, 5);
        rename(&mut stage, &first, "Old Mill").unwrap();
        assert!(rename(&mut stage, &later, " Old Mill ").is_err());
        rename(&mut stage, &later, "New Mill").unwrap();
        assert_eq!(stage.len(), 1);
        assert_eq!(
            Corrections::new(&stage).pending(&first).name,
            Some("New Mill")
        );
        assert!(stage.undo());
        let changes = Corrections::new(&stage);
        assert_eq!(changes.pending(&later).name, Some("Old Mill"));
        assert_eq!(changes.pending(&other), PendingCorrection::default());
        assert!(stage.redo());
        assert_eq!(
            Corrections::new(&stage).pending(&later).name,
            Some("New Mill")
        );
        stage.push(Change::RemoveProperty {
            target: Target::Node(ElementId::Stored(5)),
            key: "title".into(),
        });
        let pending = Corrections::new(&stage).pending(&first);
        assert!(pending.name.is_none() && pending.blocked.is_some());
        stage.clear();
        assert_eq!(
            Corrections::new(&stage).pending(&later),
            PendingCorrection::default()
        );
    }

    #[test]
    fn reader_pending_unlink_blocks_only_its_occurrence_and_deletion_blocks_the_node() {
        let mut stage = Stage::new();
        let first = place(5, 8);
        let later = place(5, 9);
        unlink(&mut stage, &first).unwrap();
        assert!(rename(&mut stage, &first, "Wrong").is_err());
        let changes = Corrections::new(&stage);
        assert_eq!(changes.pending(&first).blocked, Some("Link removal"));
        assert_eq!(changes.pending(&later), PendingCorrection::default());
        assert_eq!(changes.pending(&place(8, 5)), PendingCorrection::default());
        stage.push(Change::DeleteNode {
            id: ElementId::Stored(5),
            detach: true,
        });
        assert!(unlink(&mut stage, &later).is_err());
        assert!(rename(&mut stage, &later, "Wrong").is_err());
        assert_eq!(stage.len(), 2);
    }
}
