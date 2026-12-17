//! One change for each distinct selected element (#71). A filter means
//! every matching node, independent of the lens sample, page or row limit.

mod impact;
pub use impact::DetachImpact;

use std::collections::HashSet;
use std::fmt;

use super::{Change, ElementId, GroupId, Stage, Target};
use crate::explore::filter::{Filter, Output, compile};
use crate::inspect::parse_element_id;
use crate::result::Value;
use crate::session::{Pending, RunOptions, Session, SessionError};
use crate::shell::{Selected, SelectedElements};

/// Provisional. Large selections require a second, explicit decision.
pub const CONFIRM_ABOVE: usize = 25;
const PAGE: usize = 1024;

#[derive(Debug, Clone, PartialEq)]
pub enum BulkEdit {
    SetProperty { key: String, value: Value },
    RemoveProperty { key: String },
    AddLabel { label: String },
    RemoveLabel { label: String },
    Delete { detach: bool },
}

impl BulkEdit {
    pub fn title(&self) -> String {
        match self {
            Self::SetProperty { key, .. } => format!("Set {key}"),
            Self::RemoveProperty { key } => format!("Remove property {key}"),
            Self::AddLabel { label } => format!("Add label {label}"),
            Self::RemoveLabel { label } => format!("Remove label {label}"),
            Self::Delete { detach: true } => "Delete including incident relationships".into(),
            Self::Delete { detach: false } => "Delete selected elements".into(),
        }
    }

    fn change(&self, target: Target) -> Result<Change, BulkError> {
        let name = |name: &str| {
            if name.trim().is_empty() {
                Err(BulkError::EmptyName)
            } else {
                Ok(name.to_owned())
            }
        };
        Ok(match (self, target) {
            (
                Self::SetProperty {
                    value: Value::Null, ..
                },
                _,
            ) => return Err(BulkError::NullValue),
            (Self::SetProperty { key, value }, _) => Change::SetProperty {
                target,
                key: name(key)?,
                value: value.clone(),
            },
            (Self::RemoveProperty { key }, _) => Change::RemoveProperty {
                target,
                key: name(key)?,
            },
            (Self::AddLabel { label }, Target::Node(id)) => Change::AddLabel {
                id,
                label: name(label)?,
            },
            (Self::RemoveLabel { label }, Target::Node(id)) => Change::RemoveLabel {
                id,
                label: name(label)?,
            },
            (Self::Delete { detach }, Target::Node(id)) => Change::DeleteNode {
                id,
                detach: *detach,
            },
            (Self::Delete { .. }, Target::Relationship(id)) => Change::DeleteRelationship { id },
            _ => return Err(BulkError::NodesOnly),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BulkError {
    NoElements,
    InvalidSelection,
    EmptyName,
    NullValue,
    NodesOnly,
    Confirm(usize),
}

impl fmt::Display for BulkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoElements => f.write_str("No elements match."),
            Self::InvalidSelection => f.write_str("Select only nodes or relationships."),
            Self::EmptyName => f.write_str("Enter a property or label name."),
            Self::NullValue => f.write_str("Use Remove property to remove a value."),
            Self::NodesOnly => {
                f.write_str("Labels apply only to nodes. Select nodes without relationships.")
            }
            Self::Confirm(n) => write!(f, "Confirm before staging {n} changes."),
        }
    }
}

/// Immutable target ids for review. A node and a relationship can have the
/// same numeric id, so deduplicate by type as well.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Targets(Vec<Target>);

impl Targets {
    pub fn from_selection(elements: &SelectedElements) -> Result<Self, BulkError> {
        let mut targets = Vec::new();
        let mut seen = HashSet::new();
        for element in elements.items() {
            let id = parse_element_id(element.key())
                .filter(|id| *id >= 0)
                .map(ElementId::Stored)
                .ok_or(BulkError::InvalidSelection)?;
            let target = match element {
                Selected::Node(_) => Target::Node(id),
                Selected::Relationship(_) => Target::Relationship(id),
                _ => return Err(BulkError::InvalidSelection),
            };
            if seen.insert(target) {
                targets.push(target);
            }
        }
        if targets.is_empty() {
            return Err(BulkError::NoElements);
        }
        Ok(Self(targets))
    }

    pub fn count(&self) -> usize {
        self.0.len()
    }

    pub fn node_count(&self) -> usize {
        self.0
            .iter()
            .filter(|t| matches!(t, Target::Node(_)))
            .count()
    }

    /// Use the same typed ids as Review, even when two elements share a caption.
    pub fn sample(&self, graph: Option<&crate::graph::GraphModel>) -> String {
        let mut examples = self
            .0
            .iter()
            .take(3)
            .map(|&target| {
                let description = super::review::target(target);
                if let Target::Node(ElementId::Stored(id)) = target
                    && let Some(node) = graph.and_then(|graph| graph.node(&id.to_string()))
                {
                    return format!("{} ({description})", node.caption);
                }
                description
            })
            .collect::<Vec<_>>();
        if examples.len() < self.count() {
            examples.push("…".into());
        }
        examples.join(", ")
    }

    /// All ids in order from the same editor, in one session job.
    /// Only exact polygon matches can enter the target list.
    pub fn from_filter(session: &Session, filter: Filter, options: RunOptions) -> Pending<Self> {
        let editing = session.is_editor();
        session.submit(move |engine, cancel| {
            if !editing {
                return Err(SessionError::Unsupported {
                    message: "Enter edit mode first.".into(),
                });
            }
            let options = RunOptions {
                safe_mode: None,
                ..options.as_background()
            };
            let mut targets = Vec::new();
            loop {
                if cancel.is_cancelled() {
                    return Err(SessionError::Cancelled);
                }
                let query = compile(
                    &filter,
                    &Output::IdPage {
                        skip: targets.len(),
                        limit: PAGE,
                    },
                )
                .map_err(|e| SessionError::Unsupported {
                    message: e.to_string(),
                })?;
                if query.second_step.is_some() {
                    let mut runner = crate::explore::Runner::new(engine, &options, cancel);
                    let inside = runner.polygon_ids(&query)?;
                    return Ok(Self(
                        inside
                            .ids
                            .into_iter()
                            .map(|id| Target::Node(ElementId::Stored(id)))
                            .collect(),
                    ));
                }
                let page = engine.run(&query.statement, &query.params, &options, cancel)?;
                for row in &page.rows {
                    let [Value::Integer(id)] = row.as_slice() else {
                        return Err(SessionError::Engine {
                            message: "Filter returned an invalid node id.".into(),
                        });
                    };
                    targets.push(Target::Node(ElementId::Stored(*id)));
                }
                if page.rows.len() < PAGE {
                    break;
                }
            }
            Ok(Self(targets))
        })
    }

    /// Validate the whole edit before modifying the stage. Delete selected
    /// relationships first so deleting a selected end does not invalidate
    /// a later relationship deletion.
    pub fn stage(
        &self,
        stage: &mut Stage,
        edit: &BulkEdit,
        confirmed: bool,
    ) -> Result<GroupId, BulkError> {
        let first = self.0.first().ok_or(BulkError::NoElements)?;
        edit.change(*first)?;
        if !confirmed
            && (self.count() > CONFIRM_ABOVE || matches!(edit, BulkEdit::Delete { detach: true }))
        {
            return Err(BulkError::Confirm(self.count()));
        }
        let mut changes = self
            .0
            .iter()
            .map(|target| edit.change(*target))
            .collect::<Result<Vec<_>, _>>()?;
        if matches!(edit, BulkEdit::Delete { .. }) {
            changes.sort_by_key(|c| matches!(c, Change::DeleteNode { .. }));
        }
        stage.push_group(changes).ok_or(BulkError::NoElements)
    }
}

/// Whole result rows select just the graph elements shown as cells. A
/// scalar, list or path is never reinterpreted as an id for editing.
pub fn row_selection<'a>(rows: impl IntoIterator<Item = &'a [Value]>) -> SelectedElements {
    SelectedElements::from_items(rows.into_iter().flatten().filter_map(|cell| match cell {
        Value::Node(node) => Some(Selected::Node(node.id.to_string())),
        Value::Relationship(rel) => Some(Selected::Relationship(rel.id.to_string())),
        _ => None,
    }))
}

#[cfg(test)]
mod tests;
