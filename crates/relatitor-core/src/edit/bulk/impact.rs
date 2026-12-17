//! The extra relationships removed by a proposed or staged DETACH DELETE.
//! The editor holds the writer lease, so committed endpoints cannot move
//! between the bounded read and the decision.
use std::collections::{BTreeMap, HashSet};

use super::{Change, ElementId, Stage, Target, Targets};
use crate::edit::review::element;
use crate::engine::EngineSession;
use crate::result::Value;
use crate::session::{CancelToken, Params, Pending, RunOptions, Session, SessionError};
use ElementId::{Stored, Temporary};

// A partial count is unsafe. Read one extra row to distinguish the boundary.
const LIMIT: usize = 10_000;
// Also return isolated nodes so missing targets never look like zero edges.
const INCIDENT: &str = "MATCH (n) WHERE id(n) IN $ids OPTIONAL MATCH (n)-[r]-() \
     RETURN id(n), id(r), type(r), id(startNode(r)), id(endNode(r)) LIMIT $limit";

#[derive(Debug, Default, PartialEq, Eq)]
pub struct DetachImpact {
    pub nodes: usize,
    pub direct: usize,
    /// Including implicit removals. Review knows these ids before a
    /// successful detach makes the relationships impossible to look up.
    pub(in crate::edit) removed: HashSet<ElementId>,
    /// Distinct additional relationships and one directed example per type.
    pub by_type: BTreeMap<String, (usize, String)>,
}

impl DetachImpact {
    pub fn incident(&self) -> usize {
        self.by_type.values().map(|(count, _)| count).sum()
    }

    fn add(&mut self, kind: &str, start: ElementId, end: ElementId) {
        let (count, _) = self
            .by_type
            .entry(kind.to_owned())
            .or_insert_with(|| (0, format!("{} → {}", element(start), element(end))));
        *count += 1;
    }
}

impl Stage {
    /// With held targets, measure just the new proposal against the stage.
    /// Without them, review the entire stage, even after removal or undo.
    pub fn detach_impact(
        &self,
        session: &Session,
        proposed: Option<&Targets>,
        options: RunOptions,
    ) -> Option<Pending<DetachImpact>> {
        // Snapshot identities and endpoints only. A staged relationship may
        // carry large properties unrelated to the number of incident edges.
        let mut nodes = HashSet::new();
        let mut handled = HashSet::new();
        let mut created = Vec::new();
        for change in self.changes() {
            match change {
                Change::DeleteNode { id, detach: true } => {
                    nodes.insert(*id);
                }
                Change::DeleteRelationship { id } => {
                    handled.insert(*id);
                }
                Change::CreateRelationship {
                    temporary,
                    start,
                    end,
                    kind,
                    ..
                } => created.push((Temporary(*temporary), kind.clone(), *start, *end)),
                _ => {}
            }
        }
        if proposed.is_none() && nodes.is_empty() {
            return None;
        }
        let editing = session.is_editor();
        let proposed = proposed.cloned();
        Some(session.submit(move |engine, cancel| {
            if !editing {
                return Err(unknown());
            }
            let mut prior = HashSet::new();
            let mut direct = handled.len();
            if let Some(targets) = proposed {
                // An earlier detach has already removed edges at either end.
                prior = std::mem::take(&mut nodes);
                direct = targets.count() - targets.node_count();
                for target in targets.0 {
                    if cancel.is_cancelled() {
                        return Err(SessionError::Cancelled);
                    }
                    match target {
                        Target::Node(id) if !prior.contains(&id) => {
                            nodes.insert(id);
                        }
                        Target::Relationship(id) if handled.insert(id) => {}
                        _ => return Err(unknown()),
                    }
                }
            }
            if nodes.len() > LIMIT {
                return Err(unknown());
            }
            let mut impact = DetachImpact {
                nodes: nodes.len(),
                direct,
                removed: handled,
                ..Default::default()
            };
            // The same id can arrive from both selected ends or a loop.
            // Explicit relationship deletes are already in the set.
            let mut include = |id, kind: &str, start, end| {
                if !prior.contains(&start)
                    && !prior.contains(&end)
                    && (nodes.contains(&start) || nodes.contains(&end))
                    && impact.removed.insert(id)
                {
                    impact.add(kind, start, end);
                }
            };
            read_incident(engine, options, cancel, &nodes, &mut include)?;
            for (id, kind, start, end) in created {
                if cancel.is_cancelled() {
                    return Err(SessionError::Cancelled);
                }
                include(id, &kind, start, end);
            }
            Ok(impact)
        }))
    }
}

fn unknown() -> SessionError {
    SessionError::Unsupported {
        message: "Could not verify the full set of incident relationships.".into(),
    }
}

fn read_incident(
    engine: &mut dyn EngineSession,
    options: RunOptions,
    cancel: &CancelToken,
    nodes: &HashSet<ElementId>,
    mut include: impl FnMut(ElementId, &str, ElementId, ElementId),
) -> Result<(), SessionError> {
    let mut missing: HashSet<_> = nodes
        .iter()
        .filter_map(|id| match id {
            Stored(n) => Some(*n),
            Temporary(_) => None,
        })
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    let ids = missing.iter().copied().map(Value::Integer).collect();
    let result = engine.run(
        INCIDENT,
        &Params::from([
            ("ids".into(), Value::List(ids)),
            ("limit".into(), Value::Integer((LIMIT + 1) as i64)),
        ]),
        &RunOptions {
            safe_mode: None,
            ..options.as_background()
        },
        cancel,
    )?;
    if result.truncated || result.rows.len() > LIMIT {
        return Err(unknown());
    }
    for row in result.rows {
        if cancel.is_cancelled() {
            return Err(SessionError::Cancelled);
        }
        let [Value::Integer(node), edge @ ..] = row.as_slice() else {
            return Err(unknown());
        };
        missing.remove(node);
        match edge {
            [Value::Null, Value::Null, Value::Null, Value::Null] => {}
            [
                Value::Integer(id),
                Value::String(kind),
                Value::Integer(start),
                Value::Integer(end),
            ] => include(Stored(*id), kind, Stored(*start), Stored(*end)),
            _ => return Err(unknown()),
        }
    }
    if !missing.is_empty() {
        return Err(unknown());
    }
    Ok(())
}
