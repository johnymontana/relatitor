//! Cross-store evidence and clarification review against real local sessions.
mod support;

use std::fs;
use std::path::Path;

use relatitor_core::{
    catalog::Owner,
    edit::{Change, ElementId, Stage, Target},
    engine::RelateEngine,
    explore::lines::PathStep,
    fleet::references::{Issue, MAX_EXCERPT, Origin, RecordRef, TaskRef},
    inspect::NEIGHBOUR_PAGE,
    result::{Map, Value},
    session::{Location, Params, RunOptions, Session},
};
use support::builder::agent_context;

fn open(path: &Path) -> Session {
    Session::open_snapshot(&RelateEngine, &Location::path(path)).unwrap()
}

fn one(session: &Session, statement: &str) -> Value {
    let result = session
        .run(statement, Params::new(), RunOptions::background())
        .wait()
        .unwrap();
    result.rows[0][0].clone()
}

fn node(session: &Session, statement: &str, label: &str) -> RecordRef {
    Origin::capture(session, None)
        .unwrap()
        .record(
            Owner::Label(label.into()),
            one(session, statement),
            &["id".into()],
        )
        .unwrap()
}

fn id(record: &RecordRef) -> i64 {
    let Value::Node(n) = record.value() else {
        panic!("expected node")
    };
    n.id
}

const TASK: &str = "MATCH (t:Task) RETURN t LIMIT 1";
const DECISION: &str = "MATCH (d:Decision) RETURN d LIMIT 1";

fn review(session: &Session) -> TaskRef {
    TaskRef::capture(
        session,
        &node(session, TASK, "Task"),
        PathStep {
            rel_type: "ABOUT".into(),
            forward: false,
            to: "Note".into(),
        },
    )
    .wait()
    .unwrap()
    .unwrap()
}

fn set(session: &Session, id: i64, key: &str, text: &str) {
    let mut stage = Stage::new();
    stage.push(Change::SetProperty {
        target: Target::Node(ElementId::Stored(id)),
        key: key.into(),
        value: Value::String(text.into()),
    });
    stage
        .commit(session, false, RunOptions::background())
        .wait()
        .unwrap();
}

#[test]
fn local_numbers_belong_to_one_store_element_kind_and_read() {
    let temp = tempfile::tempdir().unwrap();
    let stores = agent_context(&temp.path().join("stores")).unwrap();
    let docs = open(&stores.docs);
    let coding = open(&stores.coding);
    let statement = node(&docs, "MATCH (s:Statement) RETURN s LIMIT 1", "Statement");
    let task = review(&coding);
    assert_eq!(id(&statement), id(task.record()));
    assert_eq!(
        statement.resolve(&coding).wait().unwrap(),
        Err(Issue::Unverifiable)
    );
    assert_eq!(
        task.recheck(&docs).wait().unwrap(),
        Err(Issue::Unverifiable)
    );

    let link = one(&docs, "MATCH ()-[r:EXTRACTED_FROM]->() RETURN r LIMIT 1");
    let Value::Relationship(r) = &link else {
        panic!("expected link")
    };
    assert_eq!(r.id, id(&statement));
    let source = statement
        .origin()
        .record(Owner::RelationshipType(r.rel_type.clone()), link, &[])
        .unwrap();
    assert_eq!(source.resolve(&docs).wait().unwrap(), Ok(()));
    drop(docs);
    let fresh = open(&stores.docs);
    assert_eq!(
        source.resolve(&fresh).wait().unwrap(),
        Err(Issue::Unverifiable)
    );
    assert_eq!(statement.resolve(&fresh).wait().unwrap(), Ok(()));
}

#[test]
fn after_fleet_closes_its_reader_a_keyless_task_requires_selection_in_the_editor() {
    let temp = tempfile::tempdir().unwrap();
    let stores = agent_context(&temp.path().join("stores")).unwrap();
    let keyed = review(&open(&stores.coding));
    let task = keyed.record();
    let keyless = task
        .origin()
        .record(task.owner().clone(), task.value().clone(), &[])
        .unwrap();
    let editor = open(&stores.coding).enter_edit().unwrap();
    assert_eq!(keyed.recheck(&editor).wait().unwrap(), Ok(id(task)));
    assert_eq!(
        keyless.resolve(&editor).wait().unwrap(),
        Err(Issue::Unverifiable)
    );
    let selected = Origin::capture(&editor, None)
        .unwrap()
        .record(task.owner().clone(), one(&editor, TASK), &[])
        .unwrap();
    let current = TaskRef::capture(&editor, &selected, keyed.link().clone())
        .wait()
        .unwrap()
        .unwrap();
    assert_eq!(current.recheck(&editor).wait().unwrap(), Ok(id(task)));
}

#[test]
fn a_replaced_store_with_identical_data_is_not_the_selected_destination() {
    let temp = tempfile::tempdir().unwrap();
    let stores = agent_context(&temp.path().join("stores")).unwrap();
    let task = review(&open(&stores.coding));
    let old = temp.path().join("previous.rl");
    fs::rename(&stores.coding, &old).unwrap();
    assert_eq!(task.record().origin().check_path(), Err(Issue::Missing));
    fs::copy(&old, &stores.coding).unwrap();
    let replacement = open(&stores.coding).enter_edit().unwrap();
    assert_eq!(
        task.recheck(&replacement).wait().unwrap(),
        Err(Issue::Unverifiable)
    );
    let alias = temp.path().join("settings.rl");
    fs::hard_link(&stores.coding, &alias).unwrap();
    assert_eq!(
        Origin::capture(&replacement, Some(&alias)),
        Err(Issue::Unverifiable)
    );
}

#[test]
fn recheck_compares_status_and_requires_unique_complete_keys_under_the_lease() {
    let temp = tempfile::tempdir().unwrap();
    let stores = agent_context(&temp.path().join("stores")).unwrap();
    let coding = open(&stores.coding);
    let task = review(&coding);
    let editor = coding.enter_edit().unwrap();
    let endpoint = task.recheck(&editor).wait().unwrap().unwrap();
    assert_eq!(endpoint, id(task.record()));
    assert_eq!(task.record().key()["id"], Value::String("T-42".into()));
    set(&editor, endpoint, "status", "Done");
    assert_eq!(task.recheck(&editor).wait().unwrap(), Err(Issue::Changed));

    let updated = review(&editor);
    let origin = updated.record().origin();
    let owner = updated.record().owner();
    let value = updated.record().value();
    let keyed = origin
        .record(
            owner.clone(),
            value.clone(),
            &["project".into(), "id".into()],
        )
        .unwrap();
    assert_eq!(
        origin.record(
            owner.clone(),
            value.clone(),
            &["id".into(), "missing".into()]
        ),
        Err(Issue::Unverifiable)
    );
    let mut duplicate = Stage::new();
    duplicate.create_node(
        vec!["Task".into()],
        Map::from([
            ("id".into(), Value::String("T-42".into())),
            ("project".into(), Value::String("Another".into())),
        ]),
    );
    duplicate
        .commit(&editor, false, RunOptions::background())
        .wait()
        .unwrap();
    assert_eq!(
        updated.recheck(&editor).wait().unwrap(),
        Err(Issue::Ambiguous)
    );
    assert_eq!(keyed.resolve(&editor).wait().unwrap(), Ok(()));
}

#[test]
fn equally_many_notes_with_a_changed_citation_beyond_the_first_page_stop_review() {
    let temp = tempfile::tempdir().unwrap();
    let stores = agent_context(&temp.path().join("stores")).unwrap();
    let editor = open(&stores.coding).enter_edit().unwrap();
    let task = review(&editor);
    assert_eq!(task.notes().len(), 1);
    let mut stage = Stage::new();
    for _ in 0..NEIGHBOUR_PAGE {
        let note = stage.create_node(
            vec!["Note".into()],
            Map::from([("citation".into(), Value::String("Docs · D-17".into()))]),
        );
        stage.create_relationship(
            note,
            ElementId::Stored(id(task.record())),
            "ABOUT".into(),
            Map::new(),
        );
    }
    stage
        .commit(&editor, false, RunOptions::background())
        .wait()
        .unwrap();
    assert_eq!(task.recheck(&editor).wait().unwrap(), Err(Issue::Changed));
    let all = review(&editor);
    assert_eq!(all.notes().len(), NEIGHBOUR_PAGE + 1);
    let cited = &all.notes()[1..];
    assert_ne!(cited[0].node.id, cited[1].node.id);
    assert_eq!(
        cited[0].node.properties["citation"],
        cited[1].node.properties["citation"]
    );
    set(&editor, cited.last().unwrap().node.id, "citation", "D-18");
    assert_eq!(all.recheck(&editor).wait().unwrap(), Err(Issue::Changed));
}

#[test]
fn only_the_explicit_reference_and_exact_utf8_slice_survive_source_loss() {
    let temp = tempfile::tempdir().unwrap();
    let stores = agent_context(&temp.path().join("stores")).unwrap();
    let docs = open(&stores.docs).enter_edit().unwrap();
    let original = node(&docs, DECISION, "Decision");
    let approved = "  café ☕️ — 保留\n";
    let prefix = "private ";
    let text = format!("{prefix}{approved}{}", "x".repeat(MAX_EXCERPT));
    set(&docs, id(&original), "text", &text);
    assert_eq!(original.resolve(&docs).wait().unwrap(), Err(Issue::Changed));
    let source = node(&docs, DECISION, "Decision");
    let reference = "Docs · Decision D-17";
    let start = prefix.len();
    let end = start + approved.len();
    let split = text.find('é').unwrap() + 1;
    for invalid in [
        start..split,
        split..end,
        start..start,
        end..start,
        start..usize::MAX,
        0..text.len(),
    ] {
        assert!(source.citation(reference, "text", invalid).is_none());
    }
    assert!(source.citation("", "text", start..end).is_none());
    assert!(source.citation(reference, "date", start..end).is_none());
    let citation = source.citation(reference, "text", start..end).unwrap();
    drop(docs);
    fs::remove_file(&stores.docs).unwrap();
    assert_eq!(source.origin().check_path(), Err(Issue::Missing));
    assert_eq!(citation.reference(), reference);
    assert_eq!(citation.excerpt(), approved);
    let shared = serde_json::to_value(&citation).unwrap();
    assert_eq!(
        shared,
        serde_json::json!({"reference":reference, "excerpt":approved})
    );
    assert!(!shared.to_string().contains("site navigation"));
}

#[test]
fn deleting_then_recreating_the_same_key_and_text_does_not_retarget_a_citation() {
    let temp = tempfile::tempdir().unwrap();
    let stores = agent_context(&temp.path().join("stores")).unwrap();
    let docs = open(&stores.docs).enter_edit().unwrap();
    let decision = node(&docs, DECISION, "Decision");
    let Value::Node(original) = decision.value() else {
        panic!("expected decision")
    };
    let citation = decision.citation("Docs · D-17", "text", 0..4).unwrap();
    let mut delete = Stage::new();
    delete.push(Change::DeleteNode {
        id: ElementId::Stored(original.id),
        detach: true,
    });
    delete
        .commit(&docs, false, RunOptions::background())
        .wait()
        .unwrap();
    assert_eq!(decision.resolve(&docs).wait().unwrap(), Err(Issue::Missing));

    let mut copy = Stage::new();
    copy.create_node(original.labels.clone(), original.properties.clone());
    copy.commit(&docs, false, RunOptions::background())
        .wait()
        .unwrap();
    assert_eq!(decision.resolve(&docs).wait().unwrap(), Err(Issue::Changed));
    assert_eq!(citation.excerpt(), "Keep");
}
