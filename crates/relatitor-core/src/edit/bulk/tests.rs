use super::*;
use crate::engine::RelateEngine;
use crate::session::Location;

fn selected(count: usize) -> Targets {
    Targets::from_selection(&SelectedElements::from_items(
        (0..count).map(|id| Selected::Node(id.to_string())),
    ))
    .unwrap()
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
    stage.commit(&session, false, options).wait().unwrap();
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
