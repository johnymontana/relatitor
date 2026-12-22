use super::*;
use crate::edit::{endpoint_example, target_sample};
use crate::engine::RelateEngine;
use crate::session::Location;

fn selected(count: usize) -> Targets {
    Targets::from_selection(&SelectedElements::from_items(
        (0..count).map(|id| Selected::Node(id.to_string().into())),
    ))
    .unwrap()
}

#[test]
fn bulk_selection_previews_the_staged_ids_in_order() {
    let one = Targets::from_selection(&SelectedElements::one(Selected::Node("20".into()))).unwrap();
    assert_eq!(target_sample(&one, None), "node #20");
    let mut stage = Stage::new();
    assert_eq!(
        one.stage(&mut stage, &BulkEdit::Delete { detach: true }, false),
        Err(BulkError::Confirm(1))
    );
    one.stage(
        &mut stage,
        &BulkEdit::RemoveProperty { key: "age".into() },
        false,
    )
    .unwrap();
    assert_eq!(stage.len(), 1);
    assert_eq!(
        stage.at(0),
        Some(&Change::RemoveProperty {
            target: Target::Node(ElementId::Stored(20)),
            key: "age".into(),
        })
    );
    assert_eq!(
        target_sample(&selected(30), None),
        "node #0, node #1, node #2, …"
    );
    assert_eq!(
        Targets::from_selection(&SelectedElements::none()),
        Err(BulkError::NoElements)
    );
}

#[test]
fn fifty_selected_nodes_stage_one_removable_and_reversible_group_only_after_confirmation() {
    let targets = selected(50);
    let mut stage = Stage::new();
    assert_eq!(
        targets.stage(
            &mut stage,
            &BulkEdit::SetProperty {
                key: "rank".into(),
                value: Value::Null
            },
            true
        ),
        Err(BulkError::NullValue)
    );
    let edit = BulkEdit::SetProperty {
        key: "rank".into(),
        value: Value::Integer(7),
    };
    assert_eq!(
        targets.stage(&mut stage, &edit, false),
        Err(BulkError::Confirm(50))
    );
    assert!(stage.is_empty());
    let group = targets.stage(&mut stage, &edit, true).unwrap();
    assert_eq!(stage.len(), 50);
    for (i, change) in stage.changes().enumerate() {
        assert_eq!(stage.group(i), Some(group));
        assert_eq!(
            change,
            &Change::SetProperty {
                target: Target::Node(ElementId::Stored(i as i64)),
                key: "rank".into(),
                value: Value::Integer(7)
            }
        );
    }
    assert!(!stage.checkpoint_by_default());
    assert!(stage.remove_group(group));
    assert!(stage.is_empty());
    assert!(stage.undo());
    assert_eq!(stage.len(), 50);
    assert!(stage.undo());
    assert!(stage.is_empty());
}

#[test]
fn mixed_selection_supports_properties_and_deletes_and_never_partially_applies_labels() {
    let selected = SelectedElements::from_items([
        Selected::Node("1".into()),
        Selected::Relationship("1".into()),
        Selected::Node("1".into()),
    ]);
    let targets = Targets::from_selection(&selected).unwrap();
    assert_eq!(targets.count(), 2);
    assert_eq!(target_sample(&targets, None), "node #1, relationship #1");
    let mut stage = Stage::new();
    assert_eq!(
        targets.stage(&mut stage, &BulkEdit::AddLabel { label: "L".into() }, true),
        Err(BulkError::NodesOnly)
    );
    assert!(stage.is_empty());
    targets
        .stage(
            &mut stage,
            &BulkEdit::RemoveProperty { key: "name".into() },
            false,
        )
        .unwrap();
    assert_eq!(stage.len(), 2);
    let group = targets
        .stage(&mut stage, &BulkEdit::Delete { detach: false }, false)
        .unwrap();
    assert!(stage.checkpoint_by_default());
    assert!(matches!(
        stage.changes().nth(2),
        Some(Change::DeleteRelationship { .. })
    ));
    assert!(stage.remove_group(group));
    assert_eq!(stage.len(), 2);
    assert!(!stage.checkpoint_by_default());
}

#[test]
fn the_current_filter_reads_every_page_even_with_a_tiny_display_limit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("places.rl");
    let db = relate::Database::open(path.to_str().unwrap()).unwrap();
    db.connect()
        .unwrap()
        .query("UNWIND range(1, 1100) AS i CREATE (:Place {rank:i})")
        .unwrap();
    drop(db);
    let reader = Session::open_snapshot(&RelateEngine, &Location::path(&path)).unwrap();
    let session = reader.enter_edit().unwrap();
    let options = RunOptions {
        row_limit: Some(2),
        ..RunOptions::default()
    };
    let mut filter = Filter::label("Place");
    let targets = Targets::from_filter(&session, filter.clone(), options)
        .wait()
        .unwrap();
    assert_eq!(targets.count(), 1100);
    filter.equals = Some(crate::explore::filter::PropertyEquals {
        property: "rank".into(),
        value: Value::Integer(28),
    });
    let targets = Targets::from_filter(&session, filter, options)
        .wait()
        .unwrap();
    assert_eq!(targets.count(), 1);
    let mut stage = Stage::new();
    targets
        .stage(
            &mut stage,
            &BulkEdit::AddLabel {
                label: "Selected".into(),
            },
            false,
        )
        .unwrap();
    targets
        .stage(
            &mut stage,
            &BulkEdit::RemoveLabel {
                label: "Place".into(),
            },
            false,
        )
        .unwrap();
    stage
        .commit(&session, false, options, None, None)
        .wait()
        .unwrap();
    let result = session
        .run(
            "MATCH (n:Selected) RETURN n.rank LIMIT 2",
            Default::default(),
            options,
        )
        .wait()
        .unwrap();
    assert_eq!(result.rows, [[Value::Integer(28)]]);
}

#[test]
fn row_selection_uses_only_graph_cells_and_deduplicates_shared_endpoints() {
    let n = Value::Node(crate::result::Node {
        id: 7,
        labels: vec![],
        properties: Default::default(),
    });
    let r = Value::Relationship(crate::result::Relationship {
        id: 7,
        start: 7,
        end: 2,
        rel_type: "KNOWS".into(),
        properties: Default::default(),
    });
    let rows = [vec![n.clone(), r], vec![n, Value::Integer(8)]];
    let selected = row_selection(rows.iter().map(Vec::as_slice));
    assert_eq!(
        selected.items(),
        &[
            Selected::Node("7".into()),
            Selected::Relationship("7".into())
        ]
    );
    let mut stage = Stage::new();
    let targets = Targets::from_selection(&selected).unwrap();
    assert_eq!(
        targets.stage(&mut stage, &BulkEdit::Delete { detach: true }, false),
        Err(BulkError::Confirm(2))
    );
    assert!(stage.is_empty());
}

fn editor(path: &std::path::Path) -> Session {
    let db = relate::Database::open(path.to_str().unwrap()).unwrap();
    db.connect()
        .unwrap()
        .query(
            "CREATE (a:Node), (b:Node), (c:Node), (:Isolated), \
         (a)-[:LOOP]->(a), (a)-[:LINK]->(b), (a)-[:LINK]->(b), (c)-[:BACK]->(b)",
        )
        .unwrap();
    drop(db);
    Session::open_snapshot(&RelateEngine, &Location::path(path))
        .unwrap()
        .enter_edit()
        .unwrap()
}

#[test]
fn detach_impact_counts_each_identity_once_and_applies_the_stage() {
    let dir = tempfile::tempdir().unwrap();
    let session = editor(&dir.path().join("impact.rl"));
    let options = RunOptions {
        row_limit: Some(1),
        ..RunOptions::default()
    };
    let mut stage = Stage::new();
    let targets = selected(2);
    let read = |stage: &Stage, held: Option<&Targets>| {
        stage
            .detach_impact(&session, held, options)
            .unwrap()
            .wait()
            .unwrap()
    };
    let all = read(&stage, Some(&targets));
    assert_eq!((all.nodes, all.direct, all.incident()), (2, 0, 4));
    assert_eq!(
        all.by_type["LOOP"],
        (1, (ElementId::Stored(0), ElementId::Stored(0)))
    );
    assert_eq!(
        all.by_type["LINK"],
        (2, (ElementId::Stored(0), ElementId::Stored(1)))
    );
    assert_eq!(
        all.by_type["BACK"],
        (1, (ElementId::Stored(2), ElementId::Stored(1)))
    );
    let mut mixed = targets;
    mixed.0.push(Target::Relationship(ElementId::Stored(1)));
    stage.push(Change::DeleteRelationship {
        id: ElementId::Stored(2),
    });
    let new = stage.create_node(vec![], Default::default());
    stage.create_relationship(ElementId::Stored(1), new, "NEW".into(), Default::default());
    let extra = stage.create_relationship(
        ElementId::Stored(1),
        new,
        "OTHER".into(),
        Default::default(),
    );
    stage.push(Change::DeleteRelationship { id: extra });
    let proposed = read(&stage, Some(&mixed));
    assert_eq!((proposed.direct, proposed.incident()), (1, 3));
    let (count, ends) = proposed.by_type["NEW"];
    assert_eq!(count, 1);
    assert!(matches!(
        ends,
        (ElementId::Stored(1), ElementId::Temporary(_))
    ));
    assert_eq!(endpoint_example(ends), "#1 → new #1");
    assert!(!proposed.by_type.contains_key("LINK"));
    assert!(!proposed.by_type.contains_key("OTHER"));
    mixed
        .stage(&mut stage, &BulkEdit::Delete { detach: true }, true)
        .unwrap();
    let reviewed = read(&stage, None);
    assert_eq!(reviewed.by_type, proposed.by_type);
    assert_eq!((reviewed.nodes, reviewed.direct), (2, 3));
    assert!(stage.checkpoint_by_default());
    let remaining = Targets(vec![Target::Node(ElementId::Stored(2))]);
    assert_eq!(read(&stage, Some(&remaining)).incident(), 0);
    assert!(stage.undo());
    assert!(stage.detach_impact(&session, None, options).is_none());
    assert_eq!(read(&stage, Some(&remaining)).incident(), 1);
}

#[test]
fn detach_impact_distinguishes_isolation_from_an_incomplete_read() {
    let dir = tempfile::tempdir().unwrap();
    let session = editor(&dir.path().join("impact.rl"));
    let stage = Stage::new();
    let read = |id| {
        let targets = Targets(vec![Target::Node(ElementId::Stored(id))]);
        stage
            .detach_impact(&session, Some(&targets), RunOptions::default())
            .unwrap()
            .wait()
    };
    assert_eq!(read(3).unwrap().incident(), 0);
    assert!(read(4).is_err());
    assert!(
        stage
            .detach_impact(&session, Some(&selected(10_001)), RunOptions::default())
            .unwrap()
            .wait()
            .is_err()
    );
}

#[test]
fn detach_impact_cancels_queued_work_and_observes_timeout() {
    use std::time::Duration;
    let dir = tempfile::tempdir().unwrap();
    let session = editor(&dir.path().join("impact.rl"));
    let stage = Stage::new();
    let targets = selected(2);
    let (tx, rx) = std::sync::mpsc::channel();
    let blocked = session.submit(move |_, _| {
        rx.recv().unwrap();
        Ok(())
    });
    let pending = stage
        .detach_impact(&session, Some(&targets), RunOptions::default())
        .unwrap();
    pending.cancel();
    tx.send(()).unwrap();
    blocked.wait().unwrap();
    assert_eq!(pending.wait(), Err(SessionError::Cancelled));
    let options = RunOptions {
        timeout: Some(Duration::from_nanos(1)),
        ..RunOptions::default()
    };
    assert!(matches!(
        stage
            .detach_impact(&session, Some(&targets), options)
            .unwrap()
            .wait(),
        Err(SessionError::TimedOut { .. })
    ));
}
