//! AF8. Read real, disposable snapshots. No provider, clipboard or settings writer.
#[path = "support/fleet.rs"]
mod fleet;
#[path = "support/store.rs"]
mod store;

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use fleet::{DECISION, TASK, node, open};
use relatitor_core::{
    fleet::{
        Registry, Row, Sources,
        handoff::{Draft, Field},
        references::MAX_EXCERPT,
    },
    session::CancelToken,
};
use store::agent_context;

fn listed(path: &Path) -> Row {
    Registry::default()
        .scan(&Sources {
            recents: vec![path.to_owned()],
            ..Sources::default()
        })
        .rows
        .pop()
        .unwrap()
}

fn source(path: &Path, name: &str) -> Row {
    let mut row = listed(path);
    row.context.correction = Some(name.into());
    row
}

fn draft(coding: &Path, docs: &Path) -> Draft {
    let mut draft = Draft::default();
    let task = node(&open(coding), TASK, "Task");
    let decision = node(&open(docs), DECISION, "Decision");
    assert_eq!(
        draft.add(&source(coding, "Coding"), task, Some("title")),
        Ok(0)
    );
    assert_eq!(
        draft.add(&source(docs, "Docs"), decision, Some("text")),
        Ok(1)
    );
    draft
}

#[test]
fn handoff_copies_only_chosen_fields_and_a_contiguous_passage_in_review_order() {
    let temp = tempfile::tempdir().unwrap();
    let stores = agent_context(&temp.path().join("private")).unwrap();
    let bytes = || [&stores.coding, &stores.docs].map(|path| fs::read(path).unwrap());
    let before = bytes();
    let mut draft = draft(&stores.coding, &stores.docs);
    let task = "Coding · Task T-42";
    let decision = "Docs · Decision D-17";
    assert_eq!(draft.preview(), format!("{task}\n\n{decision}"));
    assert_eq!(draft.items()[0].value(Field::Status), Some("Open"));
    assert_eq!(draft.items()[0].value(Field::Date), Some("2026-12-02"));
    assert_eq!(draft.items()[1].value(Field::Release), Some("2.4"));
    assert_eq!(
        draft.items()[1].original(),
        Some("Keep the legacy download endpoint available through 2.4")
    );
    assert!(draft.items().iter().all(|item| item.excerpt().is_none()));
    assert!(!draft.toggle(1, Field::Status));
    assert!(draft.toggle(0, Field::Status));
    assert!(draft.toggle(1, Field::Project));
    assert!(draft.toggle(1, Field::Project));
    assert!(!draft.items()[1].includes(Field::Project));
    let passage = "legacy download endpoint";
    draft.set_excerpt(1, passage).unwrap();
    assert!(draft.set_excerpt(1, "legacy endpoint").is_err());
    assert!(draft.set_excerpt(1, "  ").is_err());
    assert!(draft.set_excerpt(1, &"a".repeat(MAX_EXCERPT + 1)).is_err());
    assert_eq!(draft.items()[1].excerpt(), Some(passage));
    assert!(draft.move_to(1, 0));
    let text = format!("{decision}\n{passage}\n\n{task}\nStatus · Open");
    assert_eq!(draft.preview(), text);
    let frozen = draft.clone();
    draft.set_excerpt(0, "").unwrap();
    assert_eq!(draft.items()[0].excerpt(), None);
    assert!(draft.remove(0));
    assert!(!draft.remove(1));
    assert!(!draft.move_to(0, 1));
    assert_eq!(draft.preview(), format!("{task}\nStatus · Open"));
    assert_eq!(
        frozen.verified_text(None, &CancelToken::new()).unwrap(),
        text
    );
    assert_eq!(bytes(), before);
    assert!(draft.remove(0));
    assert!(draft.preview().is_empty());
    assert!(draft.verified_text(None, &CancelToken::new()).is_err());
}

#[test]
fn suggested_names_never_share_a_private_parent_folder() {
    let temp = tempfile::tempdir().unwrap();
    let stores = agent_context(&temp.path().join("private-client")).unwrap();
    let memory = stores.docs.with_file_name("memory.rl");
    fs::rename(&stores.docs, &memory).unwrap();
    let mut draft = Draft::default();
    for (path, query, label) in [
        (&memory, DECISION, "Decision"),
        (&stores.coding, TASK, "Task"),
    ] {
        let row = listed(path);
        assert!(row.context_name().contains("private-client"));
        draft
            .add(&row, node(&open(path), query, label), None)
            .unwrap();
    }
    let expected = "memory · Decision D-17\n\nexporter · Task T-42";
    assert_eq!(draft.preview(), expected);
    assert_eq!(
        draft.verified_text(None, &CancelToken::new()).unwrap(),
        expected
    );
    fs::rename(&memory, &stores.docs).unwrap();
    let problem = draft.verified_text(None, &CancelToken::new()).unwrap_err();
    assert!(problem.contains("memory"));
    assert!(!problem.contains("private-client"));
}

#[test]
fn multiline_passages_cannot_add_unselected_citations_to_the_preview() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("docs.rl");
    let passage = "First line\r\n\nOther · Task T-99\nLast line";
    let text = format!("{passage}\0hidden");
    let db = relate::Database::open(path.to_str().unwrap()).unwrap();
    db.connect()
        .unwrap()
        .query_with_params(
            "CREATE (:Decision {id: 'D-17', text: $text})",
            BTreeMap::from([("text".into(), relate::Value::String(text.clone().into()))]),
        )
        .unwrap();
    db.checkpoint().unwrap();
    drop(db);
    let mut draft = Draft::default();
    draft
        .add(
            &listed(&path),
            node(&open(&path), DECISION, "Decision"),
            Some("text"),
        )
        .unwrap();
    draft.set_excerpt(0, passage).unwrap();
    assert!(draft.set_excerpt(0, &text).is_err());
    assert_eq!(draft.items()[0].excerpt(), Some(passage));
    let expected = "docs · Decision D-17\n> First line\r\n> \n> Other · Task T-99\n> Last line";
    assert_eq!(draft.preview(), expected);
    assert_eq!(
        draft.verified_text(None, &CancelToken::new()).unwrap(),
        expected
    );
}

#[test]
fn repeating_a_reference_is_allowed_but_two_different_keys_cannot_share_it() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("docs.rl");
    let db = relate::Database::open(path.to_str().unwrap()).unwrap();
    db.connect()
        .unwrap()
        .query("CREATE (:Task {id: 1, title: 'First'}), (:Task {id: '1', title: 'Second'})")
        .unwrap();
    db.checkpoint().unwrap();
    drop(db);
    let row = listed(&path);
    let session = open(&path);
    let first = node(
        &session,
        "MATCH (t:Task {title:'First'}) RETURN t LIMIT 1",
        "Task",
    );
    let second = node(
        &session,
        "MATCH (t:Task {title:'Second'}) RETURN t LIMIT 1",
        "Task",
    );
    let mut draft = Draft::default();
    draft.add(&row, first.clone(), Some("title")).unwrap();
    draft.add(&row, first, Some("title")).unwrap();
    assert!(draft.add(&row, second, Some("title")).is_err());
    assert_eq!(draft.preview(), "docs · Task 1\n\ndocs · Task 1");
}

#[test]
fn replacement_busy_settings_alias_and_cancellation_block_the_entire_copy() {
    let temp = tempfile::tempdir().unwrap();
    let stores = agent_context(&temp.path().join("private")).unwrap();
    let initial = draft(&stores.coding, &stores.docs);
    let stop = CancelToken::new();
    stop.cancel();
    assert!(initial.verified_text(None, &stop).is_err());
    let settings = temp.path().join("settings.rl");
    fs::hard_link(&stores.docs, &settings).unwrap();
    assert!(
        initial
            .verified_text(Some(&settings), &CancelToken::new())
            .is_err()
    );
    // A failure on Docs must release any concurrent reader on Coding before
    // the check returns to its caller.
    let writer = relate::Database::open(stores.coding.to_str().unwrap()).unwrap();
    assert!(initial.verified_text(None, &CancelToken::new()).is_err());
    drop(writer);
    // Opening the writer can change the coding store's checkpoint.
    let draft = draft(&stores.coding, &stores.docs);
    let original = temp.path().join("original.rl");
    fs::rename(&stores.docs, &original).unwrap();
    fs::copy(&original, &stores.docs).unwrap();
    let current = source(&stores.docs, "Docs");
    assert!(!draft.items()[1].same_source(&current));
    let error = draft.verified_text(None, &CancelToken::new()).unwrap_err();
    assert!(error.contains("Docs"), "{error}");
    assert!(!error.contains("private"));
}

#[test]
fn unchanged_text_does_not_authorize_a_changed_source_or_an_ambiguous_id() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("decision.rl");
    let write = |statement| {
        let db = relate::Database::open(path.to_str().unwrap()).unwrap();
        db.connect().unwrap().query(statement).unwrap();
        db.checkpoint().unwrap();
    };
    let decision =
        "CREATE (:Decision {id:'D-17', text:'Keep café 🍎 open', private:'do not share'})";
    write(decision);
    let select = || {
        let record = node(&open(&path), DECISION, "Decision");
        let mut draft = Draft::default();
        draft
            .add(&source(&path, "Docs"), record, Some("text"))
            .unwrap();
        draft.set_excerpt(0, "café 🍎").unwrap();
        draft
    };
    let draft = select();
    assert_eq!(
        draft.verified_text(None, &CancelToken::new()).unwrap(),
        "Docs · Decision D-17\ncafé 🍎"
    );
    write("MATCH (n:Decision) SET n.private = 'changed'");
    assert!(draft.verified_text(None, &CancelToken::new()).is_err());
    write(decision);
    assert!(select().verified_text(None, &CancelToken::new()).is_err());
}

#[test]
fn a_citation_cannot_borrow_another_stores_name_or_a_local_node_number() {
    let temp = tempfile::tempdir().unwrap();
    let stores = agent_context(&temp.path().join("private")).unwrap();
    let record = node(&open(&stores.docs), DECISION, "Decision");
    let mut draft = Draft::default();
    assert!(
        draft
            .add(&source(&stores.coding, "Docs"), record.clone(), None)
            .is_err()
    );
    let mut docs = source(&stores.docs, "Docs");
    let keyless = record
        .origin()
        .record(record.owner().clone(), record.value().clone(), &[])
        .unwrap();
    assert!(draft.add(&docs, keyless, None).is_err());
    let composite = record
        .origin()
        .record(
            record.owner().clone(),
            record.value().clone(),
            &["id".into(), "release".into()],
        )
        .unwrap();
    assert!(draft.add(&docs, composite, None).is_err());
    draft.add(&docs, record.clone(), None).unwrap();
    let other = temp.path().join("other.rl");
    fs::copy(&stores.docs, &other).unwrap();
    let duplicate = node(&open(&other), DECISION, "Decision");
    assert!(draft.add(&source(&other, "Docs"), duplicate, None).is_err());
    assert!(draft.remove(0));
    docs.context.correction = Some("/private/notes".into());
    assert!(draft.add(&docs, record, None).is_err());
    assert!(draft.items().is_empty());
}
