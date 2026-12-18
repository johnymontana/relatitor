//! Every drift finding must reproduce its own count or show matching examples.
mod support;
use relatitor_core::{
    engine::RelateEngine,
    ontology::{
        Document,
        drift::{self, Kind, Report},
    },
    result::Value,
    session::{Location, RunOptions, Session},
};

fn fixture(statements: &[&str]) -> (tempfile::TempDir, Session) {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("db");
    {
        let db = relate::Database::open_with(
            path.to_str().unwrap(),
            relate::OpenOptions::with_mode(relate::OpenMode::Writable),
        )
        .unwrap();
        let mut conn = db.connect().unwrap();
        for stmt in statements {
            conn.query(stmt).unwrap();
        }
        drop(conn);
        db.checkpoint().unwrap();
    }
    let session = Session::open_snapshot(&RelateEngine, &Location::path(path)).unwrap();
    (tmp, session)
}

fn doc(extra: &str) -> Document {
    Document::parse(format!(
        "schema: https://neo4j.com/docs/ontology-graph-spec/1.2.0/schema.json
version: 1.0.0
id: test
nodes:
  p:
    label: Person
    properties:
      name:
        type: STRING
{extra}"
    ))
    .unwrap()
}

fn run(session: &Session, document: Option<Document>) -> Report {
    let opts = RunOptions::background();
    let report = drift::compare(session, document, opts)
        .wait()
        .unwrap()
        .unwrap();
    for finding in &report.findings {
        let evidence = &finding.evidence;
        let result = session
            .run(&evidence.statement, evidence.params.clone(), opts)
            .wait()
            .unwrap_or_else(|err| panic!("{evidence:?}: {err}"));
        if finding.count == 0 {
            assert_eq!(result.rows, [[Value::Integer(0)]], "{finding:?}")
        } else {
            assert_eq!(
                result.rows.len(),
                finding.count.min(25) as usize,
                "{finding:?}"
            )
        }
    }
    report
}

#[test]
fn a_type_wide_property_only_on_another_pair_is_an_inference_in_a_fresh_draft() {
    let (_tmp, session) = fixture(&[
        "CREATE (a:Author), (b:Book), (p:Award), (a)-[:WON]->(p), (b)-[:WON {year:2026}]->(p), (b)-[:WON]->(p)",
    ]);
    let opts = RunOptions::background();
    let draft = relatitor_core::ontology::draft::Request::from_schema(&session, opts)
        .wait()
        .unwrap();
    let doc = draft.document().clone();
    let report = drift::compare_inferred(&session, doc.clone(), opts)
        .wait()
        .unwrap()
        .unwrap();
    assert_eq!(report.findings.len(), 1, "{report:?}");
    let finding = &report.findings[0];
    assert_eq!(finding.kind, Kind::Inferred);
    assert!(finding.message.contains("WON.year"));
    assert!(finding.message.contains("Author → Award"));
    assert!(finding.message.contains("Remove year"));
    assert_eq!(finding.count, 0);

    // The same YAML after saving or editing has ordinary drift semantics.
    // Both paths retain the identical endpoint-specific, executable count.
    let ordinary = run(&session, Some(doc));
    assert_eq!(ordinary.findings.len(), 1, "{ordinary:?}");
    assert_eq!(ordinary.findings[0].kind, Kind::Unused);
    assert_eq!(finding.evidence, ordinary.findings[0].evidence);
}

#[test]
fn one_extra_label_and_one_unused_type_give_exactly_two_findings() {
    let (_tmp, session) = fixture(&["CREATE (:Person {name:'Kit'}), (:Extra {data:7})"]);
    let report = run(
        &session,
        Some(doc(
            "  city:\n    label: City\n    properties:\n      code:\n        type: STRING\n",
        )),
    );
    assert_eq!(report.findings.len(), 2, "{report:?}");
    assert!(report.findings[0].message.contains("City"));
    assert!(report.findings[1].message.contains("Extra"));
    assert!(
        drift::compare(&session, None, RunOptions::background())
            .wait()
            .unwrap()
            .is_none()
    );
}

#[test]
fn evidence_distinguishes_unset_keys_mixed_types_unknown_edges_and_wrong_endpoints() {
    let (_tmp, session) = fixture(&[
        "CREATE (a:Person {name:'A'}), (b:Person {name:2}), (c:Person {name:3, `strange key`:42}), (d:City), (a)-[:KNOWS {weight:42, other:true}]->(c), (a)-[:KNOWS {since:1990}]->(d), (a)-[:LIKES]->(d)",
    ]);
    let report = run(
        &session,
        Some(doc("      age:
        type: INTEGER
  c:
    label: City
relationships:
  k:
    type: KNOWS
    from:
      node: p
    to:
      node: p
    properties:
      weight:
        type: FLOAT
      since:
        type: INTEGER
  l:
    type: LIVES_IN
    from:
      node: p
    to:
      node: c
")),
    );
    for (kind, part, count) in [
        (Kind::Unused, "Person.age", 0),
        (Kind::Unused, "KNOWS.since", 0),
        (Kind::Unused, "LIVES_IN", 0),
        (Kind::Type, "name", 2),
        (Kind::Type, "weight", 1),
        (Kind::Undeclared, "strange key", 1),
        (Kind::Undeclared, "other", 1),
        (Kind::Undeclared, "LIKES", 1),
        (Kind::Endpoint, "KNOWS", 1),
    ] {
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.kind == kind && f.message.contains(part) && f.count == count),
            "{part} in {report:?}"
        );
    }
    assert_eq!(report.findings.len(), 9);
}

#[test]
fn stored_fixture_agrees_in_both_directions() {
    let Some(path) = support::fixture_rl("ontology") else {
        return;
    };
    let session = Session::open_snapshot(&RelateEngine, &Location::path(path)).unwrap();
    let report = run(&session, None);
    assert!(report.findings.is_empty(), "{report:?}");
}

#[test]
fn an_optional_label_does_not_inherit_fields_from_another_owner() {
    let (_tmp, session) = fixture(&[
        "CREATE (:Person:Active {name:'A', founded:2020}), (:Company:Active {founded:2001})",
    ]);
    let document = Document::parse(
        "schema: https://neo4j.com/docs/ontology-graph-spec/1.2.0/schema.json
version: 1.0.0
id: test
nodes:
  person:
    labels:
      identifier: Person
      optional: [Active]
    properties:
      name:
        type: STRING
  company:
    labels:
      identifier: Company
      optional: [Active]
    properties:
      founded:
        type: INTEGER
",
    )
    .unwrap();
    let report = run(&session, Some(document));
    assert_eq!(report.findings.len(), 1, "{report:?}");
    assert!(report.findings[0].message.contains("founded"));
}

#[test]
fn drift_uses_canonical_tokens_and_dimensions_and_rejects_unknown_types() {
    let (_tmp, session) = fixture(&[
        "CREATE (:Person {name:'Kit', unrestricted:42, location:'here', embedding:'text'})",
    ]);
    let definition = "      unrestricted: {}
      location:
        type: ZONED DATETIME
      embedding:
        type: VECTOR<FLOAT32>
        dimension: 4
";
    let document = doc(definition);
    let report = run(&session, Some(document.clone()));
    assert_eq!(report.findings.len(), 2, "{report:?}");
    for token in ["expected ZONED DATETIME", "expected VECTOR<FLOAT32>(4)"] {
        assert!(
            report
                .findings
                .iter()
                .any(|finding| finding.message.contains(token))
        );
    }
    assert_eq!(
        document.model().nodes["p"].properties["embedding"].dimension,
        Some(4),
    );
    let invalid = document
        .source()
        .replace("ZONED DATETIME", "UNSUPPORTED_TYPE");
    assert!(Document::parse(invalid).is_err());
}
