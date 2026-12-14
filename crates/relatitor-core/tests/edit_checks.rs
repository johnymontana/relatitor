//! Exercise checks with the real stored ontology on a disposable fixture.
mod support;
use relatitor_core::{
    edit::{Change, ElementId, Stage},
    engine::RelateEngine,
    result::{Map, Value},
    session::{Location, Params, RunOptions, Session},
};
#[test]
fn ontology_warnings_require_an_explicit_acknowledgement_of_this_exact_stage() {
    let Some(fixture) = support::fixture_rl("ontology") else {
        return;
    };
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("ontology.rl");
    std::fs::copy(fixture, &path).unwrap();
    let session = Session::open_snapshot(&RelateEngine, &Location::path(path))
        .unwrap()
        .enter_edit()
        .unwrap();
    let mut stage = Stage::new();
    let from = stage.create_node(
        vec!["Person".into()],
        Map::from([
            ("age".into(), Value::String("young".into())),
            ("extra".into(), Value::Boolean(true)),
        ]),
    );
    let to = stage.create_node(vec!["City".into()], Map::new());
    stage.create_relationship(from, to, "WORKS_AT".into(), Map::new());
    stage.create_relationship(from, to, "MISSING".into(), Map::new());
    stage.create_node(vec!["Unknown".into()], Map::new());
    let opts = RunOptions::default();
    let report = stage.validate(&session, opts).wait().unwrap();
    assert!(!report.blocked());
    for label in ["age", "extra", "WORKS_AT", "MISSING", "Unknown"] {
        assert!(
            report.problems().iter().any(|p| p.message.contains(label)),
            "{label}: {:?}",
            report.problems()
        );
    }
    assert!(stage.commit(&session, false, opts).wait().is_err());
    stage.remove(0);
    stage.clear();
    stage.create_node(vec!["Unknown".into()], Map::new());
    assert!(
        stage
            .commit_reviewed(&session, false, opts, Some(report))
            .wait()
            .is_err()
    );
    let accepted = stage.validate(&session, opts).wait().unwrap();
    let result = stage
        .commit_reviewed(&session, false, opts, Some(accepted))
        .wait()
        .unwrap();
    assert_eq!(result.len(), 1);
}

#[test]
fn relabelling_checks_existing_edges_and_points_to_the_offending_label() {
    let Some(fixture) = support::fixture_rl("ontology") else {
        return;
    };
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("ontology.rl");
    std::fs::copy(fixture, &path).unwrap();
    let session = Session::open_snapshot(&RelateEngine, &Location::path(path))
        .unwrap()
        .enter_edit()
        .unwrap();
    let options = RunOptions::default();
    let rows = session
        .run(
            "MATCH ()-[:WORKS_AT]->(c:Company) RETURN id(c) LIMIT 1",
            Params::new(),
            options,
        )
        .wait()
        .unwrap();
    let Value::Integer(id) = rows.rows[0][0] else {
        panic!("company id")
    };
    let id = ElementId::Stored(id);
    let mut stage = Stage::new();
    stage.push(Change::RemoveLabel {
        id,
        label: "Company".into(),
    });
    let report = stage.validate(&session, options).wait().unwrap();
    assert!(
        report
            .problems()
            .iter()
            .any(|p| p.index == 0 && p.message.contains("WORKS_AT")),
        "{:?}",
        report.problems()
    );
    stage.clear();
    stage.push(Change::AddLabel {
        id,
        label: "Bad".into(),
    });
    stage.push(Change::AddLabel {
        id,
        label: "City".into(),
    });
    let report = stage.validate(&session, options).wait().unwrap();
    assert!(
        report
            .problems()
            .iter()
            .any(|p| p.index == 0 && p.message.contains("Bad"))
    );
    assert!(
        !report
            .problems()
            .iter()
            .any(|p| p.message.contains("WORKS_AT"))
    );
}
