//! Issue #62. Change only disposable copies of the fixtures.
mod support;

use std::path::Path;

use relatitor_core::engine::RelateEngine;
use relatitor_core::ontology::{self, ConfirmedEdit, Document, PINNED_SCHEMA_URI};
use relatitor_core::session::{Location, RunOptions, Session, SessionError};

const SOURCE: &str = include_str!("../../../fixtures/src/ontology.yaml");

fn load(path: &Path) -> Option<String> {
    let session = Session::open_snapshot(&RelateEngine, &Location::path(path)).unwrap();
    assert!(session.ontology_preview());
    ontology::get(&session, RunOptions::background())
        .wait()
        .unwrap()
}

#[test]
fn source_and_stored_documents_round_trip_in_their_own_notation() {
    let Some(fixture) = support::fixture("ontology") else {
        return;
    };
    let yaml = load(&fixture).expect("ontology");
    for source in [SOURCE, &yaml] {
        let doc = Document::parse(source).unwrap();
        let model = doc.model();
        assert_eq!(model.schema, PINNED_SCHEMA_URI);
        assert_eq!(model.nodes["person"].properties.len(), 4);
        assert!(!model.nodes["person"].constraints.is_empty());
        assert_eq!(model.relationships["knows"].properties.len(), 1);
        assert_eq!(doc.updated(model).unwrap().source(), source);
        assert_eq!(Document::from_model(model).unwrap().model(), model);
    }
}

#[test]
fn a_file_is_reviewed_before_it_is_saved_and_apply_is_separate() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.rl");
    let input = temp.path().join("input.yaml");
    let yaml = format!(
        "schema: {PINNED_SCHEMA_URI}\nversion: '1'\nid: actors\nnodes:\n  actor:\n    label: Actor\n    properties:\n      name:\n        type: STRING\n        must_exist: true\n"
    );
    std::fs::write(&input, &yaml).unwrap();
    let doc = Document::from_file(&input).unwrap();
    std::fs::write(&input, "").unwrap();
    assert!(Document::from_file(&input).is_err());
    drop(relate::Database::open(path.to_str().unwrap()).unwrap());
    assert_eq!(load(&path), None);
    let commit = |expected, edit| ontology::commit(&path, expected, edit, RunOptions::background());
    commit(None, ConfirmedEdit::Save(&doc)).expect("set");
    let stored = load(&path).expect("saved");
    assert_eq!(Document::parse(&stored).unwrap().model(), doc.model());
    let applied = commit(Some(&stored), ConfirmedEdit::ApplyGraphType).expect("apply");
    let created = applied.column_index("constraintsCreated").unwrap();
    assert!(matches!(applied.rows[0][created], relatitor_core::result::Value::Integer(n) if n > 0));
    commit(Some(&stored), ConfirmedEdit::Drop).expect("drop");
    assert_eq!(load(&path), None);
}

#[test]
fn a_writer_blocks_every_edit_and_the_lease_is_released_afterwards() {
    for bundle in [true, false] {
        let Some(source) = support::fixture("ontology") else {
            return;
        };
        let temp = tempfile::tempdir().unwrap();
        let path = temp
            .path()
            .join(if bundle { "ontology.rl" } else { "ontology" });
        let uri = path.to_str().unwrap();
        relate::Database::clone(source.to_str().unwrap(), uri, Default::default()).unwrap();
        let before = load(&path).expect("stored");
        let draft = Document::parse(SOURCE.replace("relatitor-basic", "changed")).unwrap();
        let writer = relate::Database::open(uri).unwrap();
        let commit =
            |expected, edit| ontology::commit(&path, expected, edit, RunOptions::background());
        for edit in [
            ConfirmedEdit::Save(&draft),
            ConfirmedEdit::Drop,
            ConfirmedEdit::ApplyGraphType,
        ] {
            assert_eq!(
                commit(Some(&before), edit).unwrap_err(),
                SessionError::Locked { path: path.clone() }
            );
        }
        drop(writer);
        assert_eq!(load(&path).as_deref(), Some(before.as_str()));
        commit(Some(&before), ConfirmedEdit::Save(&draft)).expect("save after unlock");
        let saved = load(&path).expect("saved");
        assert_eq!(Document::parse(&saved).unwrap().model(), draft.model());
        assert!(
            commit(Some(&before), ConfirmedEdit::Drop).is_err(),
            "stale diff"
        );
        assert_eq!(load(&path).as_deref(), Some(saved.as_str()));
        commit(Some(&saved), ConfirmedEdit::Drop).expect("drop");
        assert_eq!(load(&path), None);
        drop(relate::Database::open(uri).expect("released the writer"));
    }
}

#[test]
fn a_confirmed_edit_cannot_bootstrap_a_folder_or_vault() {
    let draft = Document::parse(SOURCE).unwrap();
    for notes in [false, true] {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path();
        let note = path.join("Person.md");
        let text = "---\ntype: Person\n---\nA note.\n";
        if notes {
            std::fs::write(&note, text).unwrap();
        }
        let refusal = ontology::commit(
            path,
            None,
            ConfirmedEdit::Save(&draft),
            RunOptions::background(),
        )
        .unwrap_err();
        if notes {
            assert!(
                matches!(refusal,SessionError::Unsupported { ref message } if message.contains("unbootstrapped") && message.contains("read-only")),
                "{refusal}"
            );
        } else {
            assert_eq!(refusal, SessionError::NotFound { path: path.into() });
        }
        assert_eq!(std::fs::read_dir(path).unwrap().count(), usize::from(notes));
        if notes {
            assert_eq!(std::fs::read_to_string(note).unwrap(), text);
        }
    }
}
