use super::super::{ElementId, Target};
use super::*;
use crate::engine::RelateEngine;
use crate::result::{Map, Value};
use crate::session::Location;

fn editor() -> (tempfile::TempDir, Session) {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("checks");
    {
        let db = relate::Database::open_with(
            path.to_str().unwrap(),
            relate::OpenOptions::with_mode(relate::OpenMode::Writable),
        )
        .unwrap();
        let mut conn = db.connect().unwrap();
        for statement in [
            "CREATE CONSTRAINT code_unique FOR (b:Book) REQUIRE b.code IS UNIQUE",
            "CREATE CONSTRAINT title_required FOR (b:Book) REQUIRE b.title IS NOT NULL",
            "CREATE CONSTRAINT year_type FOR (b:Book) REQUIRE b.year IS :: INTEGER",
            "CREATE (:Book {code: 7, title:'First', year:2026})",
        ] {
            conn.query(statement).unwrap();
        }
        drop(conn);
        db.checkpoint().unwrap();
    }
    let reader = Session::open_snapshot(&RelateEngine, &Location::path(path)).unwrap();
    (temp, reader.enter_edit().unwrap())
}

fn book(stage: &mut Stage, code: i64) -> ElementId {
    stage.create_node(
        vec!["Book".into()],
        Map::from([
            ("title".into(), Value::String("A book".into())),
            ("code".into(), Value::Integer(code)),
        ]),
    )
}

#[test]
fn matches_stored_and_pending_keys_and_never_commits_a_blocker() {
    let (_dir, session) = editor();
    let mut stage = Stage::new();
    book(&mut stage, 7);
    book(&mut stage, 9);
    book(&mut stage, 9);
    let options = RunOptions::default();
    let report = stage.validate(&session, options).wait().unwrap();
    assert!(report.blocked());
    assert_eq!(
        report
            .problems()
            .iter()
            .map(|p| p.index)
            .collect::<Vec<_>>(),
        [0, 2]
    );
    assert!(
        report
            .problems()
            .iter()
            .all(|p| p.rule == "code_unique" && !p.fix.is_empty())
    );
    let err = stage
        .commit_reviewed(&session, false, options, Some(report))
        .wait()
        .unwrap_err();
    assert_eq!(err.index, Some(0));
    let rows = session
        .run("MATCH (b:Book) RETURN count(b)", Params::new(), options)
        .wait()
        .unwrap();
    assert_eq!(rows.rows, [[Value::Integer(1)]]);
}

#[test]
fn required_fields_and_declared_types_use_the_proposed_properties() {
    let (_dir, session) = editor();
    let mut stage = Stage::new();
    let id = book(&mut stage, 8);
    let target = Target::Node(id);
    stage.push(Change::RemoveProperty {
        target,
        key: "title".into(),
    });
    stage.push(Change::SetProperty {
        target,
        key: "year".into(),
        value: Value::String("2026".into()),
    });
    let report = stage
        .validate(&session, RunOptions::default())
        .wait()
        .unwrap();
    assert_eq!(
        report
            .problems()
            .iter()
            .map(|p| (p.index, p.rule.as_str()))
            .collect::<Vec<_>>(),
        [(1, "title_required"), (2, "year_type")]
    );
    assert!(stage.undo() && stage.undo());
    assert_eq!(stage.revision(), report.revision() + 2);
    assert!(
        stage
            .validate(&session, RunOptions::default())
            .wait()
            .unwrap()
            .problems()
            .is_empty()
    );
}

#[test]
fn a_stored_value_released_before_the_next_create_is_available() {
    let (_dir, session) = editor();
    let mut stage = Stage::new();
    let opts = RunOptions::default();
    let rows = session
        .run("MATCH (b:Book) RETURN id(b) LIMIT 1", Params::new(), opts)
        .wait()
        .unwrap();
    let Value::Integer(id) = rows.rows[0][0] else {
        panic!("expected id")
    };
    stage.push(Change::SetProperty {
        target: Target::Node(ElementId::Stored(id)),
        key: "code".into(),
        value: Value::Integer(8),
    });
    book(&mut stage, 7);
    assert!(!stage.validate(&session, opts).wait().unwrap().blocked());
    assert_eq!(stage.commit(&session, false, opts).wait().unwrap().len(), 2);
}
