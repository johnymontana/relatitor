//! Ordered, reversible edits for one database. A stage is only data until
//! the user reviews and commits it (ADR-0036). Every change has one Cypher
//! statement, including changes to elements created in this same transaction.

pub mod bulk;
pub mod canvas;
mod commit;
mod compile;
mod generated;
pub mod preview;
pub mod recovery;
mod review;
pub use review::{CommittedTarget, Counts, endpoint_example, target_sample};
mod validation;
pub use validation::{Problem, PropertyDiff, Validation};
pub mod convert;
pub mod fields;
#[cfg(test)]
mod tests;

pub use commit::{ChangeResult, Commit, CommitFailure};
pub use compile::CompiledChange;

use std::sync::Arc;

use crate::result::{Map, Value};

/// An id local to a stage. Never encoded as a negative database id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TempId(u64);

impl TempId {
    pub fn get(self) -> u64 {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ElementId {
    Stored(i64),
    Temporary(TempId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Target {
    Node(ElementId),
    Relationship(ElementId),
}

/// A proposal made together, such as applying a property to a selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GroupId(u64);

#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    CreateNode {
        temporary: TempId,
        labels: Vec<String>,
        properties: Map,
    },
    CreateRelationship {
        temporary: TempId,
        start: ElementId,
        end: ElementId,
        kind: String,
        properties: Map,
    },
    DeleteNode {
        id: ElementId,
        detach: bool,
    },
    DeleteRelationship {
        id: ElementId,
    },
    SetProperty {
        target: Target,
        key: String,
        value: Value,
    },
    RemoveProperty {
        target: Target,
        key: String,
    },
    AddLabel {
        id: ElementId,
        label: String,
    },
    RemoveLabel {
        id: ElementId,
        label: String,
    },
}

impl Change {
    fn target(&self) -> Target {
        match self {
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

    pub fn deletes(&self) -> bool {
        matches!(
            self,
            Self::DeleteNode { .. } | Self::DeleteRelationship { .. }
        )
    }

    /// Only consecutive sets to the same field outside a bulk group merge.
    /// Moving writes past another change can affect constraints or targets.
    fn replaces(&self, previous: &Self) -> bool {
        matches!((self, previous),
            (Self::SetProperty { target, key, .. }, Self::SetProperty { target: other, key: name, .. })
                if target == other && key == name)
    }
}

pub(crate) trait Precommit: std::fmt::Debug + Send + Sync {
    fn check(
        &self,
        engine: &mut dyn crate::engine::EngineSession,
        cancel: &crate::session::CancelToken,
    ) -> Result<(), crate::session::SessionError>;
}

#[derive(Debug, Default)]
pub(crate) struct GroupPolicy {
    pub indivisible: bool,
    pub exclusive: bool,
    pub precommit: Option<Arc<dyn Precommit>>,
}

// Entries and their undo patches share the same group and its check.
#[derive(Debug)]
struct Group {
    id: GroupId,
    policy: GroupPolicy,
}

#[derive(Debug, Clone)]
struct Entry {
    change: Change,
    group: Option<Arc<Group>>,
}

impl Entry {
    fn group_id(&self) -> Option<GroupId> {
        self.group.as_ref().map(|group| group.id)
    }

    fn indivisible_group(&self) -> Option<GroupId> {
        self.group
            .as_ref()
            .filter(|g| g.policy.indivisible)
            .map(|g| g.id)
    }
}

/// A contiguous replacement. History holds only the part that changed,
/// including the old value when a repeated field edit merged.
#[derive(Debug, Clone)]
struct Patch {
    at: usize,
    before: Vec<Entry>,
    after: Vec<Entry>,
}

#[derive(Debug, Clone, Default)]
pub struct Stage {
    entries: Vec<Entry>,
    undo: Vec<Patch>,
    redo: Vec<Patch>,
    next_id: u64,
    next_group: u64,
    revision: u64,
}

impl Stage {
    pub fn new() -> Self {
        Self::default()
    }

    /// Changes on every edit, including undo and redo, so a late validation
    /// answer can be ignored without comparing every property on every frame.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn changes(&self) -> impl ExactSizeIterator<Item = &Change> {
        self.entries.iter().map(|entry| &entry.change)
    }

    pub fn group(&self, index: usize) -> Option<GroupId> {
        self.entries.get(index)?.group_id()
    }

    /// When present, Review must offer removal only for the whole group.
    pub fn indivisible_group(&self, index: usize) -> Option<GroupId> {
        self.entries.get(index)?.indivisible_group()
    }

    pub fn checkpoint_by_default(&self) -> bool {
        self.changes().any(Change::deletes)
    }

    /// Allocate an id ahead of a group, or use the create helpers below.
    /// Undo and discard never reuse ids, so a stale selection cannot silently
    /// name a different new element.
    pub fn temporary_id(&mut self) -> TempId {
        let id = self.next_temporary_id();
        self.next_id = id.get();
        id
    }

    fn next_temporary_id(&self) -> TempId {
        TempId(self.next_id + 1)
    }

    pub fn create_node(&mut self, labels: Vec<String>, properties: Map) -> ElementId {
        let temporary = self.temporary_id();
        self.push(Change::CreateNode {
            temporary,
            labels,
            properties,
        });
        ElementId::Temporary(temporary)
    }

    pub fn create_relationship(
        &mut self,
        start: ElementId,
        end: ElementId,
        kind: String,
        properties: Map,
    ) -> ElementId {
        let temporary = self.temporary_id();
        self.push(Change::CreateRelationship {
            temporary,
            start,
            end,
            kind,
            properties,
        });
        ElementId::Temporary(temporary)
    }

    pub fn push(&mut self, change: Change) {
        let merge = self
            .entries
            .last()
            .is_some_and(|last| last.group.is_none() && change.replaces(&last.change));
        self.replace(
            self.len() - usize::from(merge),
            usize::from(merge),
            vec![Entry {
                change,
                group: None,
            }],
        );
    }

    pub fn push_group(&mut self, changes: impl IntoIterator<Item = Change>) -> Option<GroupId> {
        self.push_group_with(changes, GroupPolicy::default())
    }

    pub(crate) fn push_group_with(
        &mut self,
        changes: impl IntoIterator<Item = Change>,
        policy: GroupPolicy,
    ) -> Option<GroupId> {
        let group = Arc::new(Group {
            id: GroupId(self.next_group),
            policy,
        });
        let entries: Vec<_> = changes
            .into_iter()
            .map(|change| Entry {
                change,
                group: Some(group.clone()),
            })
            .collect();
        if entries.is_empty() {
            return None;
        }
        self.next_group += 1;
        self.replace(self.len(), 0, entries);
        Some(group.id)
    }

    pub fn remove(&mut self, index: usize) -> bool {
        if index >= self.len() {
            return false;
        }
        if let Some(group) = self.indivisible_group(index) {
            return self.remove_group(group);
        }
        self.replace(index, 1, Vec::new());
        true
    }

    pub fn remove_group(&mut self, group: GroupId) -> bool {
        let Some(at) = self
            .entries
            .iter()
            .position(|entry| entry.group_id() == Some(group))
        else {
            return false;
        };
        let count = self.entries[at..]
            .iter()
            .take_while(|entry| entry.group_id() == Some(group))
            .count();
        self.replace(at, count, Vec::new());
        true
    }

    /// Revert a field to its initial value even if edits to other fields
    /// intervened. Undo restores the entire field history in its old order.
    pub fn revert_property(&mut self, target: Target, key: &str) -> bool {
        self.revert(|change| matches!(change,
            Change::SetProperty { target: t, key: k, .. } | Change::RemoveProperty { target: t, key: k }
            if *t == target && k == key))
    }

    pub fn revert_label(&mut self, id: ElementId, label: &str) -> bool {
        self.revert(|change| {
            matches!(change,
            Change::AddLabel { id: i, label: l } | Change::RemoveLabel { id: i, label: l }
            if *i == id && l == label)
        })
    }

    fn revert(&mut self, matches: impl Fn(&Change) -> bool) -> bool {
        let groups: std::collections::HashSet<_> = self
            .entries
            .iter()
            .filter_map(|entry| entry.indivisible_group().filter(|_| matches(&entry.change)))
            .collect();
        let remove = |entry: &Entry| {
            matches(&entry.change) || entry.group_id().is_some_and(|id| groups.contains(&id))
        };
        let mut positions = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(i, entry)| remove(entry).then_some(i));
        let Some(first) = positions.next() else {
            return false;
        };
        let last = positions.next_back().unwrap_or(first);
        let keep = self.entries[first..=last]
            .iter()
            .filter(|entry| !remove(entry))
            .cloned()
            .collect();
        self.replace(first, last - first + 1, keep);
        true
    }

    fn replace(&mut self, at: usize, count: usize, after: Vec<Entry>) {
        self.revision += 1;
        let before = self
            .entries
            .splice(at..at + count, after.iter().cloned())
            .collect();
        self.undo.push(Patch { at, before, after });
        self.redo.clear();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some(patch) = self.undo.pop() else {
            return false;
        };
        self.entries.splice(
            patch.at..patch.at + patch.after.len(),
            patch.before.iter().cloned(),
        );
        self.revision += 1;
        self.redo.push(patch);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(patch) = self.redo.pop() else {
            return false;
        };
        self.entries.splice(
            patch.at..patch.at + patch.before.len(),
            patch.after.iter().cloned(),
        );
        self.revision += 1;
        self.undo.push(patch);
        true
    }

    /// Call after a successful commit, or on explicit discard. History must
    /// no longer be able to bring back a change that already ran.
    pub fn clear(&mut self) {
        self.revision += 1;
        self.entries.clear();
        self.undo.clear();
        self.redo.clear();
    }
}
