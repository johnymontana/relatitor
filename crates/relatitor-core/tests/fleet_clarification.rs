//! A reviewed excerpt crosses the database boundary only on Commit.
#[path = "support/fleet.rs"]
mod fleet;
#[path = "support/store.rs"]
mod store;

use std::path::{Path, PathBuf};

use fleet::{DECISION, TASK, node, one, open};
use relatitor_core::{
    edit::{Change, ElementId, Stage, Target},
    explore::lines::PathStep,
    fleet::{
        clarification::{Draft, Mapping, Preview},
        references::Issue,
    },
    ontology::{self, ConfirmedEdit, Review},
    result::{Map, Value},
    session::{Params, RunOptions, Session, SessionError},
    settings::{SettingsStore, StoreIdentity},
};

const NOTES: &str = "MATCH (n:Note) RETURN count(n)";
const REFERENCE: &str = "Docs · Decision D-17";
const EXCERPT: &str = "Keep the legacy download endpoint";
const WORDING: &str = " Keep the export API through 2.4. Revisit removal after 2.4. ";

fn draft(docs: &Session, dest: &Session) -> Draft {
    Draft {
        task: node(dest, TASK, "Task"),
        wording: WORDING.into(),
        citation: node(docs, DECISION, "Decision")
            .citation(REFERENCE, "text", 0..EXCERPT.len())
            .unwrap(),
    }
}

fn mapping() -> Mapping {
    Mapping::new(
        PathStep {
            rel_type: "ABOUT".into(),
            forward: false,
            to: "Note".into(),
        },
        "text".into(),
        "citation".into(),
        "excerpt".into(),
    )
}

fn preview(draft: &Draft, session: &Session) -> Preview {
    draft.preview(session, mapping()).wait().unwrap().unwrap()
}

fn ontology(session: &Session) -> Option<String> {
    ontology::get(session, RunOptions::background())
        .wait()
        .unwrap()
}

fn build(dir: &Path, script: &str, yaml: Option<&str>) -> PathBuf {
    std::fs::write(dir.join("target.cypher"), script).unwrap();
    if let Some(yaml) = yaml {
        std::fs::write(dir.join("types.yaml"), yaml).unwrap();
    }
    let path = dir.join("destination");
    store::build_store(dir, "target.cypher", yaml.map(|_| "types.yaml"), &path).unwrap();
    path
}

const CODING: &str = include_str!("../../../fixtures/src/agent-context/coding.cypher");
const TYPES: &str = include_str!("../../../fixtures/src/agent-context/coding.yaml");

#[test]
fn only_the_reviewed_note_and_link_commit_and_their_ids_are_inspectable() {
    let temp = tempfile::tempdir().unwrap();
    let stores = store::agent_context(&temp.path().join("stores")).unwrap();
    let docs = open(&stores.docs);
    let dest = open(&stores.coding);
    let decision = one(&docs, DECISION);
    let original = one(&dest, TASK);
    let before = ontology(&dest);
    let draft = draft(&docs, &dest);
    let vocab = draft.inspect(&dest).wait().unwrap().unwrap();
    let map = mapping();
    assert_eq!(
        vocab.links[&map.link]
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["citation", "excerpt", "text"]
    );
    vocab.validate(&map).unwrap();
    let review = preview(&draft, &dest);
    assert_eq!(review.target().notes().len(), 1);
    assert_eq!(review.target().record().value(), &original);
    assert_eq!(review.mapping(), &map);
    assert_eq!(review.draft().wording, WORDING);
    assert_eq!(review.duplicates().count(), 0);
    assert!(review.stage(&dest).wait().is_err());
    let editor = dest.enter_edit().unwrap();
    let stage = review.stage(&editor).wait().unwrap().unwrap();
    assert_eq!(stage.counts().creates, 2);
    assert_eq!(stage.group_heading(0).unwrap().1, 2);
    assert_eq!(stage.group(0), stage.group(1));
    assert_eq!(one(&editor, TASK), original);
    assert_eq!(one(&editor, NOTES), Value::Integer(1));
    assert_eq!(ontology(&editor), before);
    assert_eq!(one(&docs, DECISION), decision);
    let opts = RunOptions::background();
    assert!(
        stage
            .validate(&editor, opts)
            .wait()
            .unwrap()
            .problems()
            .is_empty()
    );
    let compiled = stage.compile();
    assert_eq!(compiled[0].params.len(), 3);
    assert!(!compiled[0].statement.contains(WORDING));
    assert!(!compiled[0].statement.contains(REFERENCE));
    assert!(!compiled[0].statement.contains(EXCERPT));
    assert_eq!(compiled[1].bindings["start"], compiled[0].creates.unwrap());
    let ids = stage
        .commit(&editor, false, opts, None, None)
        .wait()
        .unwrap();
    assert_eq!(ids.len(), 2);
    assert!(ids.iter().all(|result| result.created.is_some()));
    let rows = editor.run(
        "MATCH (n:Note)-[r:ABOUT]->(t:Task) WHERE id(n) = $note AND id(r) = $edge RETURN n, r, t LIMIT 1",
        Params::from([("note".into(), Value::Integer(ids[0].id)), ("edge".into(), Value::Integer(ids[1].id))]), opts
    ).wait().unwrap().rows;
    let [Value::Node(node), Value::Relationship(link), selected] = &rows[0][..] else {
        panic!()
    };
    assert_eq!(
        node.properties,
        Map::from([
            ("text".into(), Value::String(WORDING.into())),
            ("citation".into(), Value::String(REFERENCE.into())),
            ("excerpt".into(), Value::String(EXCERPT.into())),
        ])
    );
    assert!(link.properties.is_empty());
    assert_eq!(selected, &original);
    assert_eq!(ontology(&editor), before);
    assert_eq!(one(&docs, DECISION), decision);
    assert!(!docs.is_editor());
    assert!(
        stage
            .commit(&editor, false, opts, None, None)
            .wait()
            .is_err()
    );
    assert_eq!(one(&editor, NOTES), Value::Integer(2));
}

#[test]
fn one_group_for_removal_undo_discard_and_transaction_rollback() {
    let temp = tempfile::tempdir().unwrap();
    let stores = store::agent_context(&temp.path().join("stores")).unwrap();
    let dest = open(&stores.coding);
    let review = preview(&draft(&open(&stores.docs), &dest), &dest);
    let original = one(&dest, TASK);
    let editor = dest.enter_edit().unwrap();
    let mut stage = review.stage(&editor).wait().unwrap().unwrap();
    let opts = RunOptions::background();
    for index in [0, 1] {
        assert!(stage.remove(index));
        assert!(stage.is_empty());
        assert!(
            stage
                .commit(&editor, false, opts, None, None)
                .wait()
                .unwrap()
                .is_empty()
        );
        assert!(stage.undo());
        assert_eq!(stage.len(), 2);
    }
    assert!(stage.undo());
    assert!(stage.is_empty());
    assert!(stage.redo());
    assert_eq!(stage.len(), 2);
    stage.create_node(vec!["Note".into()], Map::new());
    let mixed = stage
        .commit(&editor, false, opts, None, None)
        .wait()
        .unwrap_err();
    assert!(mixed.to_string().contains("on its own"));
    assert!(stage.undo());
    // Feed the same two typed changes to the transaction with a missing
    // endpoint to exercise a failure *after* the CREATE has run.
    let mut changes: Vec<_> = stage.changes().cloned().collect();
    let Change::CreateRelationship { end, .. } = &mut changes[1] else {
        panic!()
    };
    *end = ElementId::Stored(i64::MAX);
    let mut broken = Stage::new();
    broken.push_group(changes);
    // A missing endpoint may also produce an ontology warning.
    let report = broken.validate(&editor, opts).wait().unwrap();
    let failure = broken
        .commit(&editor, false, opts, Some(report), None)
        .wait()
        .unwrap_err();
    assert_eq!(failure.index, Some(1), "{failure}");
    assert!(
        failure.to_string().contains("target element was not found"),
        "{failure}"
    );
    assert_eq!(one(&editor, NOTES), Value::Integer(1));
    assert_eq!(one(&editor, TASK), original);
    stage.clear();
    assert!(!stage.undo());
    assert!(stage.is_empty());
    assert_eq!(one(&editor, NOTES), Value::Integer(1));
    assert_eq!(
        one(&editor, "MATCH ()-[r:ABOUT]->() RETURN count(r)"),
        Value::Integer(1)
    );
    assert_eq!(one(&editor, TASK), original);
}

#[test]
fn proposals_require_a_separate_save_and_fresh_review_for_both_first_and_existing_documents() {
    for prior in [None, Some(TYPES)] {
        let temp = tempfile::tempdir().unwrap();
        let stores = store::agent_context(&temp.path().join("stores")).unwrap();
        let path = build(
            temp.path(),
            "CREATE CONSTRAINT keep_key FOR (n:Task) REQUIRE n.id IS UNIQUE;
             CREATE (:Task {id:'T-42', title:'Keep task'});",
            prior,
        );
        let reader = open(&path);
        let constraints = one(&reader, "SHOW CONSTRAINTS YIELD name RETURN name");
        assert_eq!(constraints, Value::String("keep_key".into()));
        let draft = draft(&open(&stores.docs), &reader);
        let vocab = draft.inspect(&reader).wait().unwrap().unwrap();
        let map = Mapping::new(
            PathStep {
                rel_type: "HAS_UPDATE".into(),
                forward: true,
                to: "Update".into(),
            },
            "guidance".into(),
            "citation".into(),
            "excerpt".into(),
        );
        assert!(vocab.validate(&map).is_err());
        let proposal = vocab.propose(&map).unwrap();
        let review = Review::new(vocab.original(), proposal.document().clone()).unwrap();
        assert_eq!(review.original().is_some(), prior.is_some());
        assert!(review.text_diff().contains("HAS_UPDATE"));
        if prior.is_some() {
            assert!(proposal.document().model().nodes.contains_key("note"));
            assert!(
                proposal
                    .document()
                    .model()
                    .relationships
                    .contains_key("about")
            );
        }
        assert_eq!(ontology(&reader).as_deref(), vocab.original());
        assert!(draft.preview(&reader, map.clone()).wait().is_err());
        drop(reader);
        let opts = RunOptions::background();
        let confirmed = draft
            .confirm_types(
                map.clone(),
                &review,
                &StoreIdentity::from_path(&path, None),
                &SettingsStore::at(temp.path()),
                opts,
            )
            .unwrap();
        let reader = open(&path);
        let saved = ontology(&reader);
        let review = confirmed.refresh(&reader).wait().unwrap().unwrap();
        assert_eq!(review.mapping(), &map);
        assert_eq!(review.target().record(), &review.draft().task);
        let editor = reader.enter_edit().unwrap();
        let mut stage = review.stage(&editor).wait().unwrap().unwrap();
        stage.clear();
        assert_eq!(ontology(&editor), saved);
        assert_eq!(
            one(&editor, "MATCH (n:Update) RETURN count(n)"),
            Value::Integer(0)
        );
        let stage = review.stage(&editor).wait().unwrap().unwrap();
        stage
            .commit(&editor, false, opts, None, None)
            .wait()
            .unwrap();
        assert_eq!(
            one(
                &editor,
                "MATCH (:Task)-[:HAS_UPDATE]->(u:Update) RETURN u.guidance LIMIT 1"
            ),
            Value::String(WORDING.into())
        );
        assert_eq!(ontology(&editor), saved);
        assert_eq!(
            one(&editor, "SHOW CONSTRAINTS YIELD name RETURN name"),
            constraints
        );
    }
}

#[test]
fn only_a_confirmed_save_can_refresh_an_unchanged_keyed_task_in_the_original_file() {
    for case in ["same", "replacement", "keyless", "changed"] {
        let temp = tempfile::tempdir().unwrap();
        let stores = store::agent_context(&temp.path().join("stores")).unwrap();
        let path = &stores.coding;
        let reader = open(path);
        let mut draft = draft(&open(&stores.docs), &reader);
        if case == "keyless" {
            draft.task = draft
                .task
                .origin()
                .record(draft.task.owner().clone(), draft.task.value().clone(), &[])
                .unwrap();
        }
        let original = draft.task.clone();
        let vocab = draft.inspect(&reader).wait().unwrap().unwrap();
        let mut map = mapping();
        map.link.to = "Update".into();
        map.link.rel_type = "HAS_UPDATE".into();
        let proposal = vocab.propose(&map).unwrap();
        let review = Review::new(vocab.original(), proposal.document().clone()).unwrap();
        drop(reader);
        let saved = draft
            .confirm_types(
                map,
                &review,
                &StoreIdentity::from_path(path, None),
                &SettingsStore::at(temp.path()),
                RunOptions::background(),
            )
            .unwrap();
        match case {
            "replacement" => {
                let old = temp.path().join("old.rl");
                std::fs::rename(path, &old).unwrap();
                std::fs::copy(old, path).unwrap();
            }
            "changed" => {
                let db = relate::Database::open(path.to_str().unwrap()).unwrap();
                db.connect()
                    .unwrap()
                    .query("MATCH (t:Task) SET t.title = 'Different'")
                    .unwrap();
            }
            "same" => std::fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(std::time::SystemTime::UNIX_EPOCH)
                .unwrap(),
            _ => {}
        }
        let reader = open(path);
        let result = saved.refresh(&reader).wait().unwrap();
        match case {
            "same" => {
                assert_eq!(
                    original.resolve(&reader).wait().unwrap(),
                    Err(Issue::Unverifiable)
                );
                assert_eq!(result.unwrap().draft().task.value(), original.value());
            }
            "changed" => assert_eq!(result.unwrap_err(), Issue::Changed),
            _ => assert_eq!(result.unwrap_err(), Issue::Unverifiable),
        }
    }
}

#[test]
fn busy_writer_or_changed_task_before_the_lease_stops_the_review() {
    let temp = tempfile::tempdir().unwrap();
    let stores = store::agent_context(&temp.path().join("stores")).unwrap();
    let path = build(temp.path(), CODING, Some(TYPES));
    let reader = open(&path);
    let review = preview(&draft(&open(&stores.docs), &reader), &reader);
    let writer = relate::Database::open(path.to_str().unwrap()).unwrap();
    let refused = reader.enter_edit().unwrap_err();
    assert!(matches!(refused.reason, SessionError::Locked { .. }));
    let reader = refused.reader.unwrap();
    assert!(review.stage(&reader).wait().is_err());
    writer
        .connect()
        .unwrap()
        .query("MATCH (n:Task) SET n.status = 'Done'")
        .unwrap();
    writer.checkpoint().unwrap();
    drop(writer);
    let editor = reader.enter_edit().unwrap();
    assert_eq!(
        review.stage(&editor).wait().unwrap().unwrap_err(),
        Issue::Changed
    );
    assert_eq!(one(&editor, NOTES), Value::Integer(1));
}

#[test]
fn a_duplicate_needs_explicit_review_and_a_changed_note_invalidates_it() {
    let temp = tempfile::tempdir().unwrap();
    let stores = store::agent_context(&temp.path().join("stores")).unwrap();
    let reader = open(&stores.coding);
    let mut draft = draft(&open(&stores.docs), &reader);
    let original = preview(&draft, &reader);
    let editor = reader.enter_edit().unwrap();
    let opts = RunOptions::background();
    original
        .stage(&editor)
        .wait()
        .unwrap()
        .unwrap()
        .commit(&editor, false, opts, None, None)
        .wait()
        .unwrap();
    assert_eq!(
        original.stage(&editor).wait().unwrap().unwrap_err(),
        Issue::Changed
    );
    draft.wording = "Different guidance with the same reference.".into();
    let mut duplicate = preview(&draft, &editor);
    assert_eq!(duplicate.duplicates().count(), 1);
    assert!(!duplicate.duplicates_reviewed());
    assert!(duplicate.needs_duplicate_review());
    assert!(duplicate.stage(&editor).wait().is_err());
    duplicate.acknowledge_duplicates();
    assert!(duplicate.duplicates_reviewed());
    assert!(!duplicate.needs_duplicate_review());
    let mut stage = duplicate.stage(&editor).wait().unwrap().unwrap();
    assert!(stage.remove(1));
    let mut correction = Stage::new();
    correction.push(Change::SetProperty {
        target: Target::Node(ElementId::Stored(
            duplicate.duplicates().next().unwrap().node.id,
        )),
        key: "excerpt".into(),
        value: Value::String("Changed.".into()),
    });
    correction
        .commit(&editor, false, opts, None, None)
        .wait()
        .unwrap();
    assert_eq!(
        duplicate.stage(&editor).wait().unwrap().unwrap_err(),
        Issue::Changed
    );
    assert!(stage.undo());
    assert_eq!(stage.len(), 2);
    assert!(
        stage
            .commit(&editor, false, opts, None, None)
            .wait()
            .is_err()
    );
    assert_eq!(one(&editor, NOTES), Value::Integer(2));
    assert!(preview(&draft, &editor).stage(&editor).wait().is_err());
}

#[test]
fn wrong_replaced_ambiguous_and_missing_targets_are_refused() {
    let temp = tempfile::tempdir().unwrap();
    let stores = store::agent_context(&temp.path().join("stores")).unwrap();
    let dest = open(&stores.coding);
    let docs = open(&stores.docs);
    let mut draft = draft(&docs, &dest);
    let review = preview(&draft, &dest);
    draft.task = node(&docs, DECISION, "Decision");
    assert_eq!(
        draft.inspect(&docs).wait().unwrap().unwrap_err(),
        Issue::Unverifiable
    );
    let other = open(&stores.compatibility).enter_edit().unwrap();
    assert_eq!(
        review.stage(&other).wait().unwrap().unwrap_err(),
        Issue::Unverifiable
    );
    let editor = dest.enter_edit().unwrap();
    let stage = review.stage(&editor).wait().unwrap().unwrap();
    let opts = RunOptions::background();
    assert!(
        stage
            .commit(&other, false, opts, None, None)
            .wait()
            .is_err()
    );
    let mut duplicate = Stage::new();
    duplicate.create_node(
        vec!["Task".into()],
        Map::from([("id".into(), Value::String("T-42".into()))]),
    );
    duplicate
        .commit(&editor, false, opts, None, None)
        .wait()
        .unwrap();
    assert_eq!(
        review.stage(&editor).wait().unwrap().unwrap_err(),
        Issue::Ambiguous
    );
    drop(editor);
    let db = relate::Database::open(stores.coding.to_str().unwrap()).unwrap();
    db.connect()
        .unwrap()
        .query("MATCH (n:Task) DETACH DELETE n")
        .unwrap();
    drop(db);
    let editor = open(&stores.coding).enter_edit().unwrap();
    assert_eq!(
        review.stage(&editor).wait().unwrap().unwrap_err(),
        Issue::Missing
    );
    drop(editor);
    let old = temp.path().join("old.rl");
    std::fs::rename(&stores.coding, &old).unwrap();
    std::fs::copy(old, &stores.coding).unwrap();
    let editor = open(&stores.coding).enter_edit().unwrap();
    assert_eq!(
        review.stage(&editor).wait().unwrap().unwrap_err(),
        Issue::Unverifiable
    );
}

#[test]
fn bad_directions_unknown_fields_and_stale_ontology_cannot_authorize_a_link() {
    let temp = tempfile::tempdir().unwrap();
    let stores = store::agent_context(&temp.path().join("stores")).unwrap();
    let path = build(temp.path(), CODING, Some(TYPES));
    let dest = open(&path);
    let draft = draft(&open(&stores.docs), &dest);
    let vocab = draft.inspect(&dest).wait().unwrap().unwrap();
    let mut wrong = mapping();
    wrong.link.forward = true;
    assert!(vocab.validate(&wrong).is_err());
    assert!(draft.preview(&dest, wrong).wait().is_err());
    let mut wrong = mapping();
    wrong.link.to = "Task".into();
    assert!(vocab.validate(&wrong).is_err());
    for excerpt in ["other", "text", ""] {
        let wrong = Mapping::new(
            mapping().link,
            "text".into(),
            "citation".into(),
            excerpt.into(),
        );
        assert!(vocab.validate(&wrong).is_err());
    }
    let old = preview(&draft, &dest);
    let updated = ontology::Document::parse(
        TYPES.replace("A proposed project change.", "A revised definition."),
    )
    .unwrap();
    ontology::commit(
        &path,
        vocab.original(),
        ConfirmedEdit::Save(&updated),
        RunOptions::background(),
    )
    .unwrap();
    let editor = dest.enter_edit().unwrap();
    assert_eq!(
        old.stage(&editor).wait().unwrap().unwrap_err(),
        Issue::Changed
    );
    assert_eq!(one(&editor, NOTES), Value::Integer(1));
}

#[test]
fn a_constraint_blocks_even_an_acknowledged_review() {
    let temp = tempfile::tempdir().unwrap();
    let stores = store::agent_context(&temp.path().join("stores")).unwrap();
    let path = build(
        temp.path(),
        &format!("{CODING}\nCREATE CONSTRAINT one_text FOR (n:Note) REQUIRE n.text IS UNIQUE;"),
        Some(TYPES),
    );
    let reader = open(&path);
    let mut draft = draft(&open(&stores.docs), &reader);
    draft.wording = "Check the migration guide before closing this task.".into();
    let mut review = preview(&draft, &reader);
    assert_eq!(review.duplicates().count(), 1);
    review.acknowledge_duplicates();
    let editor = reader.enter_edit().unwrap();
    let stage = review.stage(&editor).wait().unwrap().unwrap();
    let opts = RunOptions::background();
    let report = stage.validate(&editor, opts).wait().unwrap();
    assert!(report.blocked());
    assert!(
        stage
            .commit(&editor, false, opts, Some(report), None)
            .wait()
            .is_err()
    );
    assert_eq!(one(&editor, NOTES), Value::Integer(1));
}

#[test]
fn observed_fields_work_without_an_ontology_and_warnings_belong_to_one_revision() {
    for prior in [None, Some(TYPES)] {
        let temp = tempfile::tempdir().unwrap();
        let stores = store::agent_context(&temp.path().join("stores")).unwrap();
        let path = build(
            temp.path(),
            "CREATE (:Note {text:'x', citation:'other', quote:'old'})-[:ABOUT]->(:Task {id:'T-42'});",
            prior,
        );
        let reader = open(&path);
        let draft = draft(&open(&stores.docs), &reader);
        let map = Mapping::new(
            mapping().link,
            "text".into(),
            "citation".into(),
            "quote".into(),
        );
        let review = draft.preview(&reader, map).wait().unwrap().unwrap();
        let editor = reader.enter_edit().unwrap();
        let mut stage = review.stage(&editor).wait().unwrap().unwrap();
        let opts = RunOptions::background();
        let report = stage.validate(&editor, opts).wait().unwrap();
        assert!(!report.blocked());
        if prior.is_some() {
            assert!(
                report
                    .problems()
                    .iter()
                    .any(|p| p.message.contains("quote"))
            );
            assert!(
                stage
                    .commit(&editor, false, opts, None, None)
                    .wait()
                    .is_err()
            );
            assert!(stage.undo() && stage.redo());
            assert!(
                stage
                    .commit(&editor, false, opts, Some(report), None)
                    .wait()
                    .is_err()
            );
        } else {
            assert!(report.problems().is_empty());
        }
        let accepted = stage.validate(&editor, opts).wait().unwrap();
        stage
            .commit(&editor, false, opts, Some(accepted), None)
            .wait()
            .unwrap();
        assert_eq!(one(&editor, NOTES), Value::Integer(2));
    }
}
