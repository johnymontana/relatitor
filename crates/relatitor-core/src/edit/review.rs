//! The review and clipboard export share the exact compiled changes.
//! Values stay typed, separate from the statement, including references
//! to ids the transaction has not allocated yet (#72).

use super::{
    Change, ChangeResult, ElementId, GroupId, Problem, PropertyDiff, Stage, Target,
    bulk::{DetachImpact, Targets},
    validation::{Marker, value_text},
};
use crate::result::{Value, fold_text};
use crate::shell::Selected;
use std::collections::HashSet;
use std::fmt::Write as _;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub creates: usize,
    pub updates: usize,
    pub deletes: usize,
}

impl Counts {
    pub fn total(&self) -> usize {
        self.creates + self.updates + self.deletes
    }
}

pub(super) fn element(id: ElementId) -> String {
    match id {
        ElementId::Stored(n) => format!("#{n}"),
        ElementId::Temporary(t) => format!("new #{}", t.get()),
    }
}

pub(super) fn target(t: Target) -> String {
    match t {
        Target::Node(n) => format!("node {}", element(n)),
        Target::Relationship(r) => format!("relationship {}", element(r)),
    }
}

/// Use the same typed ids as Review, even when two elements share a caption.
pub fn target_sample(targets: &Targets, graph: Option<&crate::graph::GraphModel>) -> String {
    let mut examples = targets
        .iter()
        .take(3)
        .map(|held| {
            let description = target(held);
            if let Target::Node(ElementId::Stored(id)) = held
                && let Some(node) = graph.and_then(|graph| graph.node(&id.to_string()))
            {
                return format!("{} ({description})", node.caption);
            }
            description
        })
        .collect::<Vec<_>>();
    if examples.len() < targets.count() {
        examples.push("…".into());
    }
    examples.join(", ")
}

/// Display the example in the stored relationship direction.
pub fn endpoint_example((start, end): (ElementId, ElementId)) -> String {
    format!("{} → {}", element(start), element(end))
}

fn typed_value(value: Option<&Value>, expanded: bool) -> (String, bool) {
    let Some(value) = value else {
        return ("absent".to_owned(), false);
    };
    if value == &Value::Null {
        return ("NULL".to_owned(), false);
    }
    typed_text(value.type_name(), &value_text(value), expanded)
}

fn typed_text(kind: &str, raw: &str, expanded: bool) -> (String, bool) {
    let folded = fold_text(raw, 1, 40);
    let (shown, suffix) = if !expanded && folded.is_folded() {
        (folded.shown, "…")
    } else {
        (raw, "")
    };
    let typed = if kind == "STRING" {
        format!("STRING {shown:?}{suffix}")
    } else {
        format!("{kind} {shown}{suffix}")
    };
    (typed, folded.is_folded())
}

impl Problem {
    /// Distinguish individual issues even when they share one statement.
    pub fn review_marker(&self) -> String {
        match &self.marker {
            Marker::Message => self.message.clone(),
            Marker::Missing(key) => format!("Missing required property · {key}"),
            Marker::Value { key, kind, sample } => {
                let (typed, _) = typed_text(kind, sample, false);
                format!("Check {key} · {typed}")
            }
        }
    }
}

impl PropertyDiff<'_> {
    /// Keep the type visible even when the value is folded. The flag
    /// indicates whether this row offers a local disclosure.
    pub fn review_text(&self, expanded: bool) -> (String, bool) {
        let (before, mut long) = typed_value(self.before, expanded);
        let after = if self.deleted {
            "target deleted".to_owned()
        } else if self.after == Some(&Value::Null) {
            "NULL (removes property)".to_owned()
        } else {
            let (text, folded) = typed_value(self.after, expanded);
            long |= folded;
            text
        };
        (format!("Net · {before} → {after}"), long)
    }
}

impl Change {
    pub fn description(&self) -> String {
        match self {
            Change::CreateNode {
                temporary, labels, ..
            } => {
                let suffix = if labels.is_empty() {
                    String::new()
                } else {
                    format!(" · {}", labels.join(", "))
                };
                format!("Create node new #{}{suffix}", temporary.get())
            }
            Change::CreateRelationship {
                temporary,
                start,
                end,
                kind,
                ..
            } => format!(
                "Create {kind} relationship new #{} from {} to {}",
                temporary.get(),
                element(*start),
                element(*end)
            ),
            Change::SetProperty { target: t, key, .. } => format!("Set {key} on {}", target(*t)),
            Change::RemoveProperty { target: t, key } => {
                format!("Remove {key} from {}", target(*t))
            }
            Change::AddLabel { id, label } => format!("Add {label} to node {}", element(*id)),
            Change::RemoveLabel { id, label } => {
                format!("Remove {label} from node {}", element(*id))
            }
            Change::DeleteNode { id, detach: true } => format!(
                "Delete node {} and its incident relationships",
                element(*id)
            ),
            Change::DeleteNode { id, detach: false } => format!("Delete node {}", element(*id)),
            Change::DeleteRelationship { id } => format!("Delete relationship {}", element(*id)),
        }
    }

    /// Keep a revealed row and its accessibility announcement in sync.
    pub fn review_target(&self, diff: Option<&PropertyDiff<'_>>) -> String {
        let mut target = self.description();
        if let Some(diff) = diff
            && !diff.caption.is_empty()
        {
            target.push_str(" · ");
            target.push_str(diff.caption);
        }
        target
    }

    /// A typed parameter block per statement avoids name collisions and
    /// preserves dates, vectors and other values that plain JSON would lose.
    pub fn review_text(&self) -> String {
        let change = self.compile();
        let mut text = String::new();
        if !change.params.is_empty() {
            let parameters =
                serde_json::to_string(&change.params).expect("serializable parameter values");
            let _ = writeln!(text, "// Parameters {parameters}");
        }
        for (name, temp) in &change.bindings {
            let _ = writeln!(
                text,
                "// Bind ${name} to the id returned for new #{}",
                temp.get()
            );
        }
        if let Some(temp) = change.creates {
            let _ = writeln!(text, "// Keep the returned id for new #{}", temp.get());
        }
        text.push_str(&change.statement);
        text.push(';');
        text
    }
}

/// One affected element, even when several statements modified it.
/// Only surviving targets can be inspected or opened in Query.
pub struct CommittedTarget {
    pub description: String,
    pub inspect: Option<Selected>,
}

enum Outcome {
    Deleted,
    UnknownAfterDetach,
    Present,
}

impl Stage {
    /// Pair this frozen stage with its successful transaction in script order.
    /// Keep the allocated ids, never the draft values or temporary ids.
    pub fn committed_targets(
        &self,
        results: &[ChangeResult],
        impact: Option<&DetachImpact>,
    ) -> Vec<CommittedTarget> {
        assert_eq!(self.len(), results.len());
        let deleted: HashSet<_> = self
            .changes()
            .filter(|c| c.deletes())
            .map(Change::target)
            .collect();
        let detach = self
            .changes()
            .any(|c| matches!(c, Change::DeleteNode { detach: true, .. }));
        let mut seen = HashSet::new();
        let mut targets = Vec::new();
        for (change, result) in self.changes().zip(results) {
            let at = change.target();
            if !seen.insert(at) {
                continue;
            }
            let id = result.id.to_string();
            let selected = match at {
                Target::Node(_) => Selected::Node(id.into()),
                Target::Relationship(_) => Selected::Relationship(id.into()),
            };
            let outcome = match at {
                _ if deleted.contains(&at) => Outcome::Deleted,
                Target::Relationship(key) if detach => match impact {
                    Some(i) if i.removed.contains(&key) => Outcome::Deleted,
                    Some(_) => Outcome::Present,
                    None => Outcome::UnknownAfterDetach,
                },
                _ => Outcome::Present,
            };
            let name = format!("{} #{}", selected.kind().to_lowercase(), selected.key());
            let (verb, suffix, inspect) = match outcome {
                Outcome::Deleted => ("Deleted", String::new(), None),
                Outcome::UnknownAfterDetach => ("Detach status unknown for", String::new(), None),
                Outcome::Present => {
                    let verb = if result.created.is_some() {
                        "Created"
                    } else {
                        "Updated"
                    };
                    let suffix = match change {
                        Change::SetProperty { key, .. } | Change::RemoveProperty { key, .. } => {
                            format!(
                                " · {}",
                                crate::graph::result_view::truncate_caption(key, 48)
                            )
                        }
                        _ => String::new(),
                    };
                    (verb, suffix, Some(selected))
                }
            };
            targets.push(CommittedTarget {
                description: format!("{verb} {name}{suffix}"),
                inspect,
            });
        }
        targets
    }

    pub fn counts(&self) -> Counts {
        let mut counts = Counts::default();
        for change in self.changes() {
            match change {
                Change::CreateNode { .. } | Change::CreateRelationship { .. } => {
                    counts.creates += 1
                }
                c if c.deletes() => counts.deletes += 1,
                _ => counts.updates += 1,
            }
        }
        counts
    }

    pub fn at(&self, index: usize) -> Option<&Change> {
        self.entries.get(index).map(|entry| &entry.change)
    }

    /// A group keeps its number when a preceding change is removed. Change
    /// numbers always refer to the current revision's clipboard script.
    pub fn review_position(&self, index: usize) -> Option<String> {
        let entry = self.entries.get(index)?;
        let change = format!("Change {} of {}", index + 1, self.len());
        Some(match entry.group_id() {
            Some(group) => format!("Group {} · {change}", group.0 + 1),
            None => change,
        })
    }

    /// Only the first row of a surviving group shows its heading. Removing
    /// one member or reverting a field does not split a group.
    pub fn group_heading(&self, index: usize) -> Option<(GroupId, usize)> {
        let group = self.group(index)?;
        if index > 0 && self.group(index - 1) == Some(group) {
            return None;
        }
        let count = self.entries[index..]
            .iter()
            .take_while(|e| e.group_id() == Some(group))
            .count();
        Some((group, count))
    }

    /// For review and replay with a parameter-aware client. Never interpolate
    /// values. The same parameter name can have a new value in the next step.
    pub fn script(&self) -> String {
        let mut script = String::new();
        for (index, change) in self.changes().enumerate() {
            if index > 0 {
                script.push('\n');
            }
            let _ = writeln!(script, "// Change {}", index + 1);
            let _ = writeln!(script, "{}", change.review_text());
        }
        script
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::result::{Date, Map, Value};

    #[test]
    fn folded_values_keep_the_disclosure_when_expanded() {
        let long = "λ".repeat(60);
        let (shown, folded) = typed_text("STRING", &long, false);
        assert!(folded && shown.ends_with("…"));
        assert_eq!(
            typed_text("STRING", &long, true),
            (format!("STRING {long:?}"), true)
        );
        assert_eq!(
            typed_text("INTEGER", "23", false),
            ("INTEGER 23".into(), false)
        );
    }

    #[test]
    fn review_list_group_numbers_survive_removal_and_positions_follow_the_script() {
        let mut stage = Stage::new();
        let remove = |n| Change::DeleteRelationship {
            id: ElementId::Stored(n),
        };
        stage.push(remove(10));
        let first = stage.push_group([remove(11), remove(12)]).unwrap();
        stage.push_group((13..43).map(remove));
        let script = stage.script();
        let revision = stage.revision();
        assert_eq!(stage.review_position(0).unwrap(), "Change 1 of 33");
        assert_eq!(
            stage.review_position(2).unwrap(),
            "Group 1 · Change 3 of 33"
        );
        assert_eq!(
            stage.review_position(32).unwrap(),
            "Group 2 · Change 33 of 33"
        );
        assert_eq!(stage.review_position(33), None);
        assert_eq!(stage.revision(), revision);
        assert_eq!(stage.script(), script);
        stage.remove_group(first);
        assert_eq!(
            stage.review_position(1).unwrap(),
            "Group 2 · Change 2 of 31"
        );
        stage.undo();
        assert_eq!(
            stage.review_position(3).unwrap(),
            "Group 2 · Change 4 of 33"
        );
    }

    #[test]
    fn review_is_the_compiled_batch_with_typed_bindings_and_no_value_interpolation() {
        let mut stage = Stage::new();
        let created = stage.create_node(
            vec!["Book".into()],
            Map::from([("title".into(), Value::String("a\nb".into()))]),
        );
        stage.create_relationship(created, ElementId::Stored(2), "BY".into(), Map::new());
        let group = stage
            .push_group([3, 4, 5].map(|n| Change::SetProperty {
                target: Target::Node(ElementId::Stored(n)),
                key: "published".into(),
                value: Value::Date(Date {
                    year: 2026,
                    month: 12,
                    day: 13,
                }),
            }))
            .unwrap();
        stage.push(Change::DeleteRelationship {
            id: ElementId::Stored(6),
        });
        assert_eq!(
            stage.counts(),
            Counts {
                creates: 2,
                updates: 3,
                deletes: 1
            }
        );
        assert_eq!(stage.group_heading(2), Some((group, 3)));
        assert_eq!(stage.group_heading(3), None);
        stage.remove(2);
        assert_eq!(stage.group_heading(2), Some((group, 2)));
        assert_eq!(
            stage.at(2).unwrap().description(),
            "Set published on node #4"
        );
        let script = stage.script();
        for compiled in stage.compile() {
            assert!(script.contains(&compiled.statement));
            assert!(!compiled.statement.contains("2026"));
        }
        assert!(script.contains("DATE"));
        assert!(script.contains("Bind $start to the id returned for new #"));
        assert!(script.contains("a\\nb"));
        assert!(!script.contains("a\nb"));
        assert_eq!(script.matches("// Change ").count(), stage.counts().total());
    }
}
