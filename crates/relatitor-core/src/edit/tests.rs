use super::*;
use crate::engine::{Engine, RelateEngine};
use crate::result::Date;
use crate::session::{Location, Params, RunOptions, Session};

fn set(target: Target, key: &str, value: Value) -> Change {
    Change::SetProperty {
        target,
        key: key.into(),
        value,
    }
}

fn date() -> Value {
    Value::Date(Date {
        year: 2026,
        month: 12,
        day: 14,
    })
}

#[test]
fn compilation_quotes_only_names_and_binds_all_values() {
    let mut stage = Stage::new();
    let a = stage.create_node(
        vec!["Tick`s".into(), "B".into()],
        Map::from([("First name".into(), Value::String("Ada".into()))]),
    );
    let b = ElementId::Stored(17);
    let rel = stage.create_relationship(
        a,
        b,
        "WORKS WITH".into(),
        Map::from([("since".into(), date())]),
    );
    stage.push(set(Target::Relationship(rel), "a`b", Value::Integer(12)));
    stage.push(Change::RemoveProperty {
        target: Target::Node(b),
        key: "a`b".into(),
    });
    stage.push(Change::AddLabel {
        id: b,
        label: "With space".into(),
    });
    stage.push(Change::RemoveLabel {
        id: b,
        label: "With space".into(),
    });
    stage.push(Change::DeleteRelationship {
        id: ElementId::Stored(72),
    });
    stage.push(Change::DeleteNode {
        id: b,
        detach: true,
    });
    stage.push(Change::DeleteNode {
        id: a,
        detach: false,
    });
    let plan = stage.compile();
    assert_eq!(
        plan[0].statement,
        "CREATE (n:`Tick``s`:`B` {`First name`: $p0}) RETURN id(n) AS id"
    );
    assert_eq!(plan[0].params["p0"], Value::String("Ada".into()));
    assert_eq!(
        plan[1].statement,
        "MATCH (a) WHERE id(a) = $start MATCH (b) WHERE id(b) = $end CREATE (a)-[r:`WORKS WITH` {`since`: $p0}]->(b) RETURN id(r) AS id LIMIT 1"
    );
    assert_eq!(plan[1].params["end"], Value::Integer(17));
    assert_eq!(plan[1].params["p0"], date());
    assert_eq!(Some(plan[1].bindings["start"]), plan[0].creates);
    assert_eq!(
        plan[2].statement,
        "MATCH ()-[e]->() WHERE id(e) = $id SET e.`a``b` = $value RETURN $id AS id LIMIT 1"
    );
    assert_eq!(plan[2].params["value"], Value::Integer(12));
    assert_eq!(Some(plan[2].bindings["id"]), plan[1].creates);
    for (i, action, id) in [
        (3, "REMOVE e.`a``b`", 17),
        (4, "SET e:`With space`", 17),
        (5, "REMOVE e:`With space`", 17),
        (6, "DELETE e", 72),
        (7, "DETACH DELETE e", 17),
    ] {
        let pattern = if i == 6 { "()-[e]->()" } else { "(e)" };
        assert_eq!(
            plan[i].statement,
            format!("MATCH {pattern} WHERE id(e) = $id {action} RETURN $id AS id LIMIT 1")
        );
        assert_eq!(
            plan[i].params,
            Params::from([("id".into(), Value::Integer(id))])
        );
    }
    assert_eq!(
        plan[8].statement,
        "MATCH (e) WHERE id(e) = $id DELETE e RETURN $id AS id LIMIT 1"
    );
    assert_eq!(Some(plan[8].bindings["id"]), plan[0].creates);
    assert!(stage.checkpoint_by_default());
}

#[test]
fn merging_and_removing_edits_are_reversible_and_groups_are_independent() {
    let mut stage = Stage::new();
    let node = Target::Node(ElementId::Stored(3));
    let edit = |n| set(node, "rank", Value::Integer(n));
    stage.push(edit(1));
    stage.push(edit(2));
    assert_eq!(stage.len(), 1);
    assert_eq!(stage.changes().next(), Some(&edit(2)));
    assert!(stage.undo());
    assert_eq!(stage.changes().next(), Some(&edit(1)));
    assert!(stage.redo());
    let group = stage.push_group([edit(3), edit(4)]).unwrap();
    stage.push(edit(5));
    assert_eq!(stage.len(), 4);
    assert_eq!(stage.group(1), Some(group));
    assert!(stage.remove_group(group));
    assert_eq!(stage.len(), 2);
    assert!(stage.undo());
    assert!(stage.can_redo());
    assert!(stage.remove(0));
    assert!(!stage.can_redo());
    assert_eq!(stage.changes().next(), Some(&edit(3)));
    stage.clear();
    assert!(stage.is_empty());
    assert!(!stage.can_undo());
    assert!(!stage.can_redo());
}

fn open() -> (tempfile::TempDir, Session) {
    open_at("stage.rl")
}

fn open_at(name: &str) -> (tempfile::TempDir, Session) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    drop(Session::create_writer(&RelateEngine, &path, true).unwrap());
    let reader = Session::open_snapshot(&RelateEngine, &Location::path(path)).unwrap();
    (dir, reader.enter_edit().unwrap())
}

fn read(editor: &Session, statement: &str) -> Vec<Vec<Value>> {
    editor
        .run(statement, Params::new(), RunOptions::background())
        .wait()
        .unwrap()
        .rows
}

fn node(stage: &mut Stage) -> ElementId {
    stage.create_node(vec!["Person".into()], Map::new())
}

#[test]
fn typed_diff_uses_the_lease_baseline_for_ask_groups_and_history_without_rules() {
    let (_dir, editor) = open();
    let options = RunOptions::default();
    let mut initial = Stage::new();
    let name = Value::String("Person 00".into());
    let person = initial.create_node(
        vec!["Person".into()],
        Map::from([
            ("name".into(), name.clone()),
            ("age".into(), Value::Integer(22)),
        ]),
    );
    let other = node(&mut initial);
    initial.create_relationship(
        person,
        other,
        "KNOWS".into(),
        Map::from([("age".into(), Value::Integer(3))]),
    );
    let ids = initial
        .commit(&editor, false, options, None, None)
        .wait()
        .unwrap();
    let target = Target::Node(ElementId::Stored(ids[0].id));
    let edge = Target::Relationship(ElementId::Stored(ids[2].id));
    let draft = crate::ask::Draft {
        statement: "MATCH (p:Person {name:$name}) SET p.age = $v".into(),
        params: Params::from([
            ("name".into(), name.clone()),
            ("v".into(), Value::String("22".into())),
        ]),
    };
    let mut stage = Stage::from_ask(&editor, draft, options).wait().unwrap();
    let check = |stage: &Stage| stage.validate(&editor, options).wait().unwrap();
    let first = check(&stage);
    let age = first.property_diff(0).unwrap();
    assert_eq!(age.caption, "(:Person) Person 00");
    assert_eq!(
        age.review_text(false),
        (r#"Net · INTEGER 22 → STRING "22""#.into(), false)
    );
    let group = stage
        .push_group([
            Change::RemoveProperty {
                target,
                key: "name".into(),
            },
            set(edge, "age", Value::Integer(4)),
            set(target, "age", Value::Integer(23)),
            set(target, "note", Value::String("long 🦀 ".repeat(30))),
        ])
        .unwrap();
    let script = stage.script();
    let report = check(&stage);
    for i in [0, 3] {
        let diff = report.property_diff(i).unwrap();
        assert_eq!(diff.caption, age.caption);
        assert_eq!(diff.last, 3);
        assert_eq!(diff.review_text(false).0, "Net · INTEGER 22 → INTEGER 23");
    }
    let removed = report.property_diff(1).unwrap();
    assert_eq!(removed.before, Some(&name));
    assert_eq!(removed.after, None);
    assert_eq!(
        report.property_diff(2).unwrap().before,
        Some(&Value::Integer(3))
    );
    let added = report.property_diff(4).unwrap();
    assert_eq!(added.before, None);
    assert!(added.review_text(false).0.ends_with('…'));
    assert!(added.review_text(true).0.contains(&"long 🦀 ".repeat(30)));
    assert_eq!(script, stage.script());
    assert!(stage.remove_group(group));
    assert_eq!(check(&stage).property_diff(0).unwrap().after, age.after);
    assert!(stage.undo());
    assert_eq!(check(&stage).property_diff(0).unwrap().last, 3);
    stage.push(set(target, "note", Value::Null));
    let report = check(&stage);
    assert_eq!(
        report.property_diff(4).unwrap().review_text(false).0,
        "Net · absent → NULL (removes property)"
    );
    stage.push(Change::DeleteNode {
        id: ElementId::Stored(ids[0].id),
        detach: true,
    });
    let report = check(&stage);
    assert!(report.property_diff(0).unwrap().deleted);
    assert!(report.property_diff(2).unwrap().deleted);
    stage.clear();
    assert!(check(&stage).property_diff(0).is_none());
}

#[test]
fn a_bundle_keeps_the_committed_stage_after_the_writer_releases_it() {
    let (_dir, editor) = open();
    let mut stage = Stage::new();
    let a = node(&mut stage);
    let b = node(&mut stage);
    stage.create_relationship(a, b, "KNOWS".into(), Map::new());
    stage
        .commit(&editor, false, RunOptions::default(), None, None)
        .wait()
        .unwrap();
    stage.clear();
    node(&mut stage);
    stage
        .commit(&editor, true, RunOptions::default(), None, None)
        .wait()
        .unwrap();
    let reader = editor.leave_edit().unwrap();
    assert_eq!(
        read(&reader, "MATCH (n:Person) RETURN count(n)"),
        [[Value::Integer(3)]]
    );
    assert_eq!(
        read(
            &reader,
            "MATCH (:Person)-[r:KNOWS]->(:Person) RETURN count(r)"
        ),
        [[Value::Integer(1)]]
    );
}

#[test]
fn one_transaction_connects_new_nodes_and_changes_new_elements_by_id() {
    // This test observes the last checkpoint through a separate cold read
    // while editing. A writer exclusively locks a bundle on Windows.
    let (_dir, editor) = open_at("stage");
    let mut stage = Stage::new();
    let a = node(&mut stage);
    let b = node(&mut stage);
    let r = stage.create_relationship(a, b, "KNOWS".into(), Map::new());
    stage.push(set(Target::Relationship(r), "since", date()));
    stage.push(set(Target::Node(a), "name", Value::String("Ada".into())));
    stage.push(Change::AddLabel {
        id: a,
        label: "Author".into(),
    });
    assert_eq!(
        read(&editor, "MATCH (n) RETURN count(n)"),
        [[Value::Integer(0)]]
    );
    let result = stage
        .commit(&editor, false, RunOptions::default(), None, None)
        .wait()
        .unwrap();
    assert_eq!(result.len(), 6);
    assert_ne!(result[0].id, result[1].id);
    assert_eq!(result[0].id, result[4].id);
    assert_eq!(result[2].id, result[3].id);
    assert_eq!(
        read(
            &editor,
            "MATCH (a:Author)-[r:KNOWS]->(b:Person) RETURN a.name, r.since LIMIT 1"
        ),
        [[Value::String("Ada".into()), date()]]
    );
    let a = ElementId::Stored(result[0].id);
    stage.clear();
    stage.push(Change::RemoveProperty {
        target: Target::Node(a),
        key: "name".into(),
    });
    stage.push(Change::RemoveLabel {
        id: a,
        label: "Author".into(),
    });
    stage.push(Change::DeleteRelationship {
        id: ElementId::Stored(result[2].id),
    });
    stage.push(Change::DeleteNode {
        id: a,
        detach: false,
    });
    let before = RelateEngine.checkpoint(&editor.store().location).unwrap();
    stage
        .commit(&editor, true, RunOptions::default(), None, None)
        .wait()
        .unwrap();
    assert!(RelateEngine.checkpoint(&editor.store().location).unwrap() > before);
    assert_eq!(
        read(&editor, "MATCH (n) RETURN count(n)"),
        [[Value::Integer(1)]]
    );
}

#[test]
fn a_failure_marks_the_change_and_rolls_back_everything() {
    let (_dir, editor) = open();
    let mut stage = Stage::new();
    let a = node(&mut stage);
    let b = node(&mut stage);
    stage.create_relationship(a, b, "KNOWS".into(), Map::new());
    stage.push(Change::DeleteNode {
        id: a,
        detach: false,
    });
    let failure = stage
        .commit(&editor, false, RunOptions::default(), None, None)
        .wait()
        .unwrap_err();
    assert_eq!(failure.index, Some(3), "{failure}");
    assert_eq!(
        read(&editor, "MATCH (n) RETURN count(n)"),
        [[Value::Integer(0)]]
    );
    assert!(stage.undo());
    stage.push(Change::DeleteNode {
        id: a,
        detach: true,
    });
    stage
        .commit(&editor, true, RunOptions::default(), None, None)
        .wait()
        .unwrap();
    assert_eq!(
        read(&editor, "MATCH (n) RETURN count(n)"),
        [[Value::Integer(1)]]
    );
}

#[test]
fn missing_targets_and_invalid_temporary_references_never_partially_commit() {
    let (_dir, editor) = open();
    let mut stage = Stage::new();
    let a = node(&mut stage);
    stage.push(Change::DeleteNode {
        id: ElementId::Stored(9000),
        detach: true,
    });
    assert_eq!(
        stage
            .commit(&editor, false, RunOptions::default(), None, None)
            .wait()
            .unwrap_err()
            .index,
        Some(1)
    );
    assert!(stage.undo());
    stage.push(Change::DeleteRelationship { id: a });
    assert_eq!(
        stage
            .commit(&editor, false, RunOptions::default(), None, None)
            .wait()
            .unwrap_err()
            .index,
        Some(1)
    );
    assert!(stage.undo());
    stage.push(set(Target::Node(a), "name", Value::String("Ada".into())));
    assert!(stage.remove(0));
    assert_eq!(
        stage
            .commit(&editor, false, RunOptions::default(), None, None)
            .wait()
            .unwrap_err()
            .index,
        Some(0)
    );
    assert_eq!(
        read(&editor, "MATCH (n) RETURN count(n)"),
        [[Value::Integer(0)]]
    );
    let reader = editor.leave_edit().unwrap();
    stage.clear();
    node(&mut stage);
    assert!(
        stage
            .commit(&reader, false, RunOptions::default(), None, None)
            .wait()
            .is_err()
    );
}

#[test]
fn field_revert_preserves_other_changes_and_undo_restores_their_order() {
    let mut stage = Stage::new();
    let id = ElementId::Stored(2);
    let target = Target::Node(id);
    stage.push(set(target, "name", Value::String("Ada".into())));
    stage.push(set(target, "birthday", date()));
    stage.push(Change::AddLabel {
        id,
        label: "Person".into(),
    });
    stage.push(Change::RemoveProperty {
        target,
        key: "name".into(),
    });
    let plan = stage.compile();
    assert!(stage.revert_property(target, "name"));
    assert!(!stage.revert_property(target, "name"));
    assert_eq!(stage.compile(), plan[1..3]);
    assert!(stage.revert_label(id, "Person"));
    assert_eq!(stage.compile(), plan[1..2]);
    assert!(stage.undo() && stage.undo());
    assert_eq!(stage.compile(), plan);
    assert!(stage.redo() && stage.redo());
    assert_eq!(stage.compile(), plan[1..2]);
}

#[test]
fn guarded_group_history_restores_the_check_and_keeps_ordinary_edits_independent() {
    #[derive(Debug)]
    struct Stale;
    impl Precommit for Stale {
        fn check(
            &self,
            _: &mut dyn crate::engine::EngineSession,
            _: &crate::session::CancelToken,
        ) -> Result<(), crate::session::SessionError> {
            Err(crate::session::SessionError::Unsupported {
                message: "Stale review".into(),
            })
        }
    }

    let (_dir, editor) = open();
    let commit = |stage: &Stage| {
        stage
            .commit(&editor, false, RunOptions::default(), None, None)
            .wait()
    };
    let mut stage = Stage::new();
    let create = |stage: &mut Stage| Change::CreateNode {
        temporary: stage.temporary_id(),
        labels: vec!["Person".into()],
        properties: Map::new(),
    };
    let changes = [create(&mut stage), create(&mut stage), create(&mut stage)];
    let guarded = stage
        .push_group_with(
            changes,
            GroupPolicy {
                indivisible: true,
                exclusive: true,
                precommit: Some(Arc::new(Stale)),
            },
        )
        .unwrap();
    assert!(stage.undo());
    assert!(commit(&stage).unwrap().is_empty());
    assert!(stage.redo());
    assert_eq!(stage.group_heading(0), Some((guarded, 3)));
    assert!(
        commit(&stage)
            .unwrap_err()
            .to_string()
            .contains("Stale review")
    );

    let ordinary = [create(&mut stage), create(&mut stage)];
    stage.push_group(ordinary);
    assert!(stage.remove(3));
    assert_eq!(stage.len(), 4);
    assert!(
        commit(&stage)
            .unwrap_err()
            .to_string()
            .contains("on its own")
    );
    assert!(stage.remove(1));
    assert_eq!(stage.len(), 1);
    assert!(stage.undo());
    assert!(stage.undo());
    assert!(stage.undo());
    assert!(
        commit(&stage)
            .unwrap_err()
            .to_string()
            .contains("Stale review")
    );
    assert!(stage.redo() && stage.redo() && stage.redo());
    assert_eq!(commit(&stage).unwrap().len(), 1);
    assert!(stage.undo());
    stage.clear();
    assert!(!stage.undo() && !stage.redo());
    node(&mut stage);
    assert_eq!(commit(&stage).unwrap().len(), 1);
    assert_eq!(
        read(&editor, "MATCH (n) RETURN count(n)"),
        vec![vec![Value::Integer(2)]]
    );
}

#[test]
fn atomic_clarification_removal_policy_survives_undo_only_for_the_guarded_group() {
    let mut stage = Stage::new();
    let target = Target::Node(ElementId::Stored(1));
    let pair = || [set(target, "a", date()), set(target, "b", date())];
    let group = stage
        .push_group_with(
            pair(),
            GroupPolicy {
                indivisible: true,
                ..Default::default()
            },
        )
        .unwrap();
    stage.push_group(pair());
    assert_eq!(stage.indivisible_group(0), Some(group));
    assert_eq!(stage.indivisible_group(1), Some(group));
    assert_eq!(stage.indivisible_group(2), None);
    assert!(stage.remove_group(group));
    assert_eq!(stage.indivisible_group(0), None);
    assert!(stage.remove(0));
    assert_eq!(stage.len(), 1);
    assert!(stage.undo() && stage.undo());
    assert_eq!(stage.indivisible_group(1), Some(group));
    assert_eq!(stage.len(), 4);
}

#[test]
fn reverting_a_field_keeps_indivisible_groups_together() {
    let mut stage = Stage::new();
    let target = Target::Node(ElementId::Stored(1));
    stage.push_group_with(
        [set(target, "a", date()), set(target, "b", date())],
        GroupPolicy {
            indivisible: true,
            ..Default::default()
        },
    );
    assert!(stage.revert_property(target, "b"));
    assert!(stage.is_empty());
    assert!(stage.undo());
    assert_eq!(stage.len(), 2);
}

#[test]
fn commit_receipt_resolves_new_ids_and_groups_changes_by_element_kind() {
    use crate::shell::Selected;

    let (_dir, editor) = open();
    let mut stage = Stage::new();
    let a = node(&mut stage);
    let b = node(&mut stage);
    let relationship = stage.create_relationship(a, b, "KNOWS".into(), Map::new());
    stage.push(set(Target::Node(a), "reviewed", Value::Boolean(true)));
    stage.push(set(Target::Relationship(relationship), "since", date()));
    let changes = stage
        .commit(&editor, false, RunOptions::default(), None, None)
        .wait()
        .unwrap();
    let targets = stage.committed_targets(&changes, None);
    assert_eq!(targets.len(), 3);
    assert_eq!(
        targets[0].inspect,
        Some(Selected::Node(changes[0].id.to_string().into()))
    );
    assert_eq!(
        targets[2].inspect,
        Some(Selected::Relationship(changes[2].id.to_string().into()))
    );
    assert_eq!(
        targets[2].description,
        format!("Created relationship #{}", changes[2].id)
    );

    stage.clear();
    let rel = ElementId::Stored(changes[2].id);
    stage.push(set(Target::Relationship(rel), "n", Value::Integer(2)));
    stage.push(Change::DeleteNode {
        id: ElementId::Stored(changes[0].id),
        detach: true,
    });
    let options = RunOptions::default();
    let impact = stage
        .detach_impact(&editor, None, options)
        .unwrap()
        .wait()
        .unwrap();
    let changes = stage
        .commit(&editor, false, options, None, None)
        .wait()
        .unwrap();
    let targets = stage.committed_targets(&changes, Some(&impact));
    assert_eq!(targets.len(), 2);
    assert!(
        targets
            .iter()
            .all(|t| t.description.starts_with("Deleted ") && t.inspect.is_none())
    );
    let unknown = stage.committed_targets(&changes, None);
    assert_eq!(
        unknown[0].description,
        format!("Detach status unknown for relationship #{}", changes[0].id)
    );
    assert!(unknown[0].inspect.is_none());
    assert_eq!(
        targets[0].description,
        format!("Deleted relationship #{}", changes[0].id)
    );
}

#[test]
fn commit_receipt_hides_inspect_for_a_target_deleted_later_in_the_same_commit() {
    let (_dir, editor) = open();
    let mut stage = Stage::new();
    let id = node(&mut stage);
    stage.push(Change::DeleteNode { id, detach: false });
    let changes = stage
        .commit(&editor, false, RunOptions::default(), None, None)
        .wait()
        .unwrap();
    let targets = stage.committed_targets(&changes, None);
    assert_eq!(targets.len(), 1);
    assert_eq!(
        targets[0].description,
        format!("Deleted node #{}", changes[0].id)
    );
    assert!(targets[0].inspect.is_none());
}

#[test]
fn recovery_copy_refuses_bundle_and_occupied_destination() {
    use recovery::RecoveryPlan;
    let (_dir, bundle) = open();
    assert!(RecoveryPlan::review(&bundle, 1).is_err());
    let (_dir, editor) = open_at("source");
    let review = RecoveryPlan::review(&editor, 1).unwrap();
    let path = review.destination().to_owned();
    std::fs::write(&path, b"keep").unwrap();
    assert!(review.create().is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"keep");
    assert_ne!(
        RecoveryPlan::review(&editor, 1).unwrap().destination(),
        path
    );
}

#[test]
fn recovery_copy_checks_revision_lease_source_and_backup_before_writing() {
    use recovery::RecoveryPlan;
    let (_dir, session) = open_at("source");
    let opts = RunOptions::default();
    let create = |editor: &Session| {
        let mut stage = Stage::new();
        node(&mut stage);
        stage
            .commit(editor, false, opts, None, None)
            .wait()
            .unwrap()[0]
            .id
    };
    let mut stage = Stage::new();
    stage.push(Change::DeleteNode {
        id: ElementId::Stored(create(&session)),
        detach: true,
    });
    let backup = |stage: &Stage, editor: &Session| {
        Arc::new(
            RecoveryPlan::review(editor, stage.revision())
                .unwrap()
                .create()
                .unwrap(),
        )
    };
    let blocked = |stage: &Stage, editor: &Session, copy| {
        assert!(
            stage
                .commit(editor, true, opts, None, Some(copy))
                .wait()
                .is_err()
        );
    };
    let copy = backup(&stage, &session);
    stage.undo();
    stage.redo();
    blocked(&stage, &session, copy);
    let copy = backup(&stage, &session);
    create(&session); // same writer and review, different WAL
    blocked(&stage, &session, copy);
    let copy = backup(&stage, &session);
    std::fs::write(copy.path(), b"replaced").unwrap();
    blocked(&stage, &session, copy);
    let copy = backup(&stage, &session);
    let editor = session.leave_edit().unwrap().enter_edit().unwrap();
    blocked(&stage, &editor, copy);
    assert_eq!(
        read(&editor, "MATCH (n) RETURN count(n)"),
        vec![vec![Value::Integer(2)]]
    );
}

// This case renames the directory while its writer is still open.
#[test]
#[cfg(unix)]
fn recovery_copy_rejects_a_replaced_source_before_commit() {
    let (dir, editor) = open_at("source");
    let mut stage = Stage::new();
    node(&mut stage);
    let copy = recovery::RecoveryPlan::review(&editor, stage.revision())
        .unwrap()
        .create()
        .unwrap();
    let source = dir.path().join("source");
    let original = dir.path().join("original");
    std::fs::rename(&source, &original).unwrap();
    std::fs::create_dir(&source).unwrap();
    let failure = stage
        .commit(
            &editor,
            true,
            RunOptions::default(),
            None,
            Some(Arc::new(copy)),
        )
        .wait()
        .unwrap_err();
    std::fs::remove_dir(&source).unwrap();
    std::fs::rename(&original, &source).unwrap();
    assert!(
        failure
            .to_string()
            .contains("database or staged changes changed")
    );
    assert_eq!(stage.len(), 1);
    assert_eq!(
        read(&editor, "MATCH (n) RETURN count(n)"),
        vec![vec![Value::Integer(0)]]
    );
}

#[test]
fn recovery_copy_rejects_an_identical_backup_replacement_before_commit() {
    use std::fs;

    let (_dir, editor) = open_at("source");
    let mut stage = Stage::new();
    node(&mut stage);
    let copy = recovery::RecoveryPlan::review(&editor, stage.revision())
        .unwrap()
        .create()
        .unwrap();
    copy.check_backup().unwrap();

    // Keep the original file alive and match its size, contents and mtime.
    // Only the file ID can distinguish the new backup at the reviewed path.
    let path = copy.path();
    let original = path.with_extension("original");
    fs::rename(path, &original).unwrap();
    fs::copy(&original, path).unwrap();
    let modified = original.metadata().unwrap().modified().unwrap();
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    assert_eq!(path.metadata().unwrap().modified().unwrap(), modified);
    assert!(copy.check_backup().is_err());
    let failure = stage
        .commit(
            &editor,
            true,
            RunOptions::default(),
            None,
            Some(Arc::new(copy)),
        )
        .wait()
        .unwrap_err();
    assert!(failure.to_string().contains("The backup changed"));
    assert_eq!(
        read(&editor, "MATCH (n) RETURN count(n)"),
        vec![vec![Value::Integer(0)]]
    );
}

#[test]
fn recovery_copy_rejects_replacement_while_counting_the_source() {
    use crate::engine::EngineSession;
    use crate::session::{OpenConfig, SessionError, SnapshotFormat, Store};
    use std::{fs, path::Path};

    struct ReplaceDuringCount<'a>(&'a Path);

    impl Engine for ReplaceDuringCount<'_> {
        fn version(&self) -> &str {
            RelateEngine.version()
        }

        fn clone_store(
            &self,
            source: &Location,
            target: &Path,
            format: Option<SnapshotFormat>,
        ) -> Result<(), SessionError> {
            RelateEngine.clone_store(source, target, format)
        }

        fn describe(&self, location: &Location) -> Result<Store, SessionError> {
            // The worker has already counted and closed the copy when it
            // opens the source. Both counts will still match.
            if location.as_path() != Some(self.0) {
                fs::rename(self.0, self.0.with_extension("original")).unwrap();
                fs::write(self.0, b"replacement").unwrap();
            }
            RelateEngine.describe(location)
        }

        fn open(
            &self,
            store: &Store,
            config: OpenConfig,
        ) -> Result<Box<dyn EngineSession>, SessionError> {
            RelateEngine.open(store, config)
        }
    }

    let (_dir, editor) = open_at("source");
    let plan = recovery::RecoveryPlan::review(&editor, 1).unwrap();
    let target = plan.destination().to_owned();
    let result = plan.create_with(&ReplaceDuringCount(&target));
    assert_eq!(fs::read(target).unwrap(), b"replacement");
    assert!(matches!(result, Err(reason) if reason == "The backup changed or is unavailable."));
}

#[test]
fn recovery_copy_fails_closed_on_incomplete_source_or_missing_backup() {
    use std::fs;

    let (dir, editor) = open_at("source");
    let mut stage = Stage::new();
    node(&mut stage);
    let review = || recovery::RecoveryPlan::review(&editor, stage.revision()).unwrap();
    let blocked = |copy| {
        assert!(
            stage
                .commit(
                    &editor,
                    true,
                    RunOptions::default(),
                    None,
                    Some(Arc::new(copy))
                )
                .wait()
                .is_err()
        );
        assert_eq!(
            read(&editor, "MATCH (n) RETURN count(n)"),
            vec![vec![Value::Integer(0)]]
        );
    };
    let copy = review().create().unwrap();
    fs::remove_file(copy.path()).unwrap();
    assert!(copy.check_backup().is_err());
    blocked(copy);

    // Force a WAL enumeration failure without changing the live writer's WAL.
    let copy = review().create().unwrap();
    let invalid = dir.path().join("source/.cypherlite/wal");
    fs::create_dir_all(invalid.parent().unwrap()).unwrap();
    fs::write(&invalid, "not a directory").unwrap();
    assert!(review().create().is_err());
    blocked(copy);
}
