//! AF6 reviews use verified local checkpoints and bounded node ID sets.
use std::{fs, path::Path, time::SystemTime};

use relatitor_core::{
    fleet::{
        Registry, Row, Sources, Status,
        review::{self, State},
        table::Table,
    },
    result::Value,
    session::CancelToken,
    settings::{FleetEdit, SettingsStore},
};

fn write(path: &Path, statement: &str) {
    let db = relate::Database::open(path.to_str().unwrap()).unwrap();
    db.connect().unwrap().query(statement).unwrap();
    db.checkpoint().unwrap();
}

fn read(path: &Path) -> Row {
    Registry::default()
        .scan(&Sources {
            recents: vec![path.into()],
            ..Default::default()
        })
        .rows
        .remove(0)
}

#[test]
fn a_new_id_is_visible_but_a_property_edit_never_claims_an_addition() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("planner");
    write(
        &path,
        "CREATE (:Decision {id:'D-17', status:'private words'})",
    );
    let original = read(&path);
    let stop = CancelToken::new();
    let baseline = review::mark(&original, None, &stop).unwrap();
    assert!(
        !serde_json::to_string(&baseline)
            .unwrap()
            .contains("private words")
    );
    let state = |row| review::state(row, Some(&baseline), SystemTime::now());
    assert_eq!(state(&original), State::Unchanged);
    write(&path, "MATCH (n:Decision) SET n.status = 'approved'");
    let after = read(&path);
    assert_eq!(state(&after), State::Changed);
    assert!(
        review::additions(&after, &baseline, None, &stop)
            .unwrap()
            .nodes
            .is_empty()
    );
    write(&path, "CREATE (:Run {id:'A2'})");
    assert!(review::additions(&after, &baseline, None, &stop).is_err());
    let additions = review::additions(&read(&path), &baseline, None, &stop).unwrap();
    assert!(!additions.limited);
    assert_eq!(additions.nodes.len(), 1);
    assert_eq!(
        additions.nodes[0].properties["id"],
        Value::String("A2".into())
    );
}

#[test]
fn replacement_clock_reversal_missing_checkpoint_and_writer_stay_uncertain() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("planner");
    write(&path, "CREATE (:Run)");
    let original = read(&path);
    let stop = CancelToken::new();
    let baseline = review::mark(&original, None, &stop).unwrap();
    let state = |row| review::state(row, Some(&baseline), SystemTime::now());
    assert!(matches!(
        review::state(&original, Some(&baseline), SystemTime::UNIX_EPOCH),
        State::Uncertain(_)
    ));
    let mut busy = original.clone();
    busy.status = Status::WriterActive;
    assert!(matches!(state(&busy), State::Uncertain(_)));
    assert!(review::mark(&busy, None, &stop).is_err());
    let mut missing = original.clone();
    missing.metadata = None;
    assert!(matches!(state(&missing), State::Uncertain(_)));
    fs::rename(&path, dir.path().join("old")).unwrap();
    write(&path, "CREATE (:Run)");
    let replacement = read(&path);
    assert!(matches!(state(&replacement), State::Uncertain(_)));
    assert!(review::mark(&original, None, &stop).is_err());
    assert!(review::additions(&replacement, &baseline, None, &stop).is_err());
}

#[test]
fn partial_baselines_never_produce_false_additions_and_long_lists_are_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("coder");
    write(&path, "CREATE (:Run)");
    let stop = CancelToken::new();
    let small = review::mark(&read(&path), None, &stop).unwrap();
    write(&path, "UNWIND range(1,1024) AS i CREATE (:Note {id:i})");
    let row = read(&path);
    let large = review::mark(&row, None, &stop).unwrap();
    assert!(!large.has_ids());
    assert!(review::additions(&row, &large, None, &stop).is_err());
    let added = review::additions(&row, &small, None, &stop).unwrap();
    assert!(added.limited);
    assert_eq!(added.nodes.len(), 20);
}

#[test]
fn filter_and_saved_reviews_respect_other_targets_and_concurrent_edits() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.rl");
    let b = dir.path().join("b.rl");
    write(&a, "CREATE (:Decision)");
    write(&b, "CREATE (:Decision)");
    let sources = Sources {
        recents: vec![a, b],
        ..Default::default()
    };
    let mut table = Table::default();
    table.replace(Registry::default().scan(&sources));
    let [first, second]: [Row; 2] = table.snapshot().rows.clone().try_into().unwrap();
    let stop = CancelToken::new();
    let baseline = review::mark(&first, None, &stop).unwrap();
    let first_key = first.identity();
    table.click(0, true, false);
    table.click(1, true, false);
    table.restore_reviews([(first.path.clone(), baseline.clone())]);
    table.filter_since_review(true);
    assert_eq!(table.preview(), Some(&second));
    assert_eq!(table.targets().as_slice(), std::slice::from_ref(&second));
    assert_eq!(table.review_state(&second), State::New);

    let settings = dir.path().join("settings");
    let one = SettingsStore::at(&settings);
    let two = SettingsStore::at(&settings);
    let mut renamed = first.context.clone();
    renamed.correction = Some("Planner".into());
    one.save_fleet_edit(&first_key, &renamed, FleetEdit::Name);
    one.save_fleet_edit(
        &first_key,
        &first.context,
        FleetEdit::MarkReviewed(baseline.clone()),
    );
    one.flush().unwrap();
    let saved = two.fleet_preferences().unwrap();
    assert!(!saved.contains_key(&second.identity()));
    assert_eq!(
        saved[&first_key].context.correction.as_deref(),
        Some("Planner")
    );
    assert_eq!(saved[&first_key].review.as_ref(), Some(&baseline));
    let newer = review::mark(&first, None, &stop).unwrap();
    two.save_fleet_edit(
        &first_key,
        &first.context,
        FleetEdit::MarkReviewed(newer.clone()),
    );
    two.flush().unwrap();
    let drained = table.clear_reviews();
    assert_eq!(drained.len(), 1);
    assert_eq!(table.entries().len(), 2);
    one.save_fleet_edit(
        &first_key,
        &Default::default(),
        FleetEdit::ForgetReview(baseline),
    );
    one.flush().unwrap();
    assert_eq!(
        one.fleet_preferences().unwrap()[&first_key].review.as_ref(),
        Some(&newer)
    );
    one.save_fleet_edit(
        &first_key,
        &Default::default(),
        FleetEdit::ForgetReview(newer),
    );
    one.flush().unwrap();
    let saved = two.fleet_preferences().unwrap();
    assert_eq!(
        saved[&first_key].context.correction.as_deref(),
        Some("Planner")
    );
    assert!(saved[&first_key].review.is_none());
}
