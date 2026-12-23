use super::*;
use crate::engine::RelateEngine;
use crate::engine::recording::assert_background_reads;
use crate::session::Location;

#[test]
fn default_context_reads_only_metadata_under_background_guardrails() {
    assert_background_reads(
        &[
            "CALL db.ontology.get()",
            "SHOW INDEXES",
            "CALL db.labels()",
            "CALL db.relationshipTypes()",
            "CALL db.schema.nodeTypeProperties()",
            "CALL db.schema.relTypeProperties()",
            catalog::OBSERVED,
        ],
        |session, options| {
            let empty = context(
                session,
                options,
                AiDataSwitches::default(),
                None,
                DEFAULT_CONTEXT_BYTES,
            )
            .wait()
            .unwrap();
            assert_eq!(empty.as_str(), "");
            assert!(!empty.truncated());
        },
    );
}

#[test]
fn draft_reads_constraints_locally_under_background_guardrails() {
    assert_background_reads(
        &[
            "CALL db.ontology.get()",
            "SHOW INDEXES",
            "CALL db.labels()",
            "CALL db.relationshipTypes()",
            "CALL db.schema.nodeTypeProperties()",
            "CALL db.schema.relTypeProperties()",
            catalog::OBSERVED,
            "SHOW CONSTRAINTS",
        ],
        |session, options| {
            let (shared, _, _, _) = draft_context(session, options, false).wait().unwrap();
            assert_eq!(shared.as_str(), "");
            assert_eq!((shared.samples(), shared.rows()), (0, 0));
        },
    );
}

#[test]
fn two_hundred_labels_fit_as_a_deterministic_prefix_of_complete_records() {
    let session = Session::open_writer(&RelateEngine, &Location::Memory, true).unwrap();
    let entries = (0..200)
        .rev()
        .map(|i| format!("(:Label{i:03} {{text: $text}})"))
        .collect::<Vec<_>>();
    session
        .run(
            format!("CREATE {}", entries.join(", ")),
            Params::from([("text".into(), Value::String("private".into()))]),
            RunOptions::default(),
        )
        .wait()
        .unwrap();
    let build = |bytes| {
        context(
            &session,
            RunOptions::background(),
            AiDataSwitches::default(),
            None,
            bytes,
        )
        .wait()
        .unwrap()
    };
    let full = build(64 * 1024);
    assert_eq!(full.as_str().lines().count(), 200);
    assert!(!full.truncated());
    assert!(!full.as_str().contains("private"));
    for budget in [
        0,
        1,
        512,
        DEFAULT_CONTEXT_BYTES,
        full.as_str().len() - 1,
        full.as_str().len(),
    ] {
        let got = build(budget);
        assert!(got.as_str().len() <= budget);
        assert!(full.as_str().starts_with(got.as_str()));
        assert_eq!(got.truncated(), budget < full.as_str().len());
        for (i, line) in got.as_str().lines().enumerate() {
            let record: serde_json::Value = serde_json::from_str(line).unwrap();
            assert_eq!(record["label"], format!("Label{i:03}"));
        }
    }
}

#[test]
fn oversized_ontology_uses_complete_lines_with_json_escaping() {
    let doc = "name: Ångström\ndescription: \"the \\n character\"\nnodes:\n";
    for budget in 0..=128 {
        let mut got = AskContext::new(ContextSource::Ontology);
        got.ontology(doc, budget);
        assert!(got.as_str().len() <= budget);
        if !got.as_str().is_empty() {
            let line: serde_json::Value = serde_json::from_str(got.as_str()).unwrap();
            let yaml = line["ontology"].as_str().unwrap();
            assert!(doc.starts_with(yaml));
            assert!(yaml.is_empty() || yaml.ends_with('\n'));
            assert_eq!(got.truncated(), yaml != doc);
            assert_eq!(line["partial"] == true, got.truncated());
        }
    }
}

#[test]
fn sample_keys_and_owner_names_do_not_become_expressions() {
    let session = Session::open_writer(&RelateEngine, &Location::Memory, true).unwrap();
    let value = "one\n{\"row\": \"not another record\"}";
    session
        .run(
            "CREATE (:`An`` Owner` {`a b`: $value})-[:`A TYPE` {`a b`: $value}]->(:End)",
            Params::from([("value".into(), Value::String(value.into()))]),
            RunOptions::default(),
        )
        .wait()
        .unwrap();
    let got = context(
        &session,
        RunOptions::background(),
        AiDataSwitches {
            sample_values: true,
            result_rows: false,
        },
        None,
        DEFAULT_CONTEXT_BYTES,
    )
    .wait()
    .unwrap();
    assert_eq!(got.samples(), 2);
    assert_eq!(got.rows(), 0);
    for line in got.as_str().lines() {
        let record: serde_json::Value = serde_json::from_str(line).unwrap();
        if record["sample"].is_object() {
            assert_eq!(record["property"], "a b");
            assert_eq!(record["sample"]["value"], value);
        }
    }
}

#[test]
fn generated_statements_cannot_run_on_a_writer() {
    use crate::model::{RecordedClient, RecordedReply};
    let writer = Session::open_writer(&RelateEngine, &Location::Memory, true).unwrap();
    let client = Arc::new(RecordedClient::new([RecordedReply::text(
        r#"{"statement":"RETURN $n","params":{"n":3}}"#,
    )]));
    let mut turn = Conversation::default().start(
        &writer,
        client.clone(),
        Question {
            text: "Return three".into(),
            model: "example".into(),
            switches: AiDataSwitches::default(),
            options: RunOptions::default(),
        },
    );
    let answer = turn.try_take(&writer).unwrap();
    assert!(matches!(answer.outcome, Err(AskError::ReadOnlyRequired)));
    assert!(answer.trace.context.is_none());
    assert!(answer.trace.run_time.is_none());
    assert!(client.take_requests().is_empty());
}

#[test]
fn a_skipped_draft_keeps_readable_cypher_and_separate_model_feedback() {
    let rejected = draft::parse(r#"{"statement":"RETURN 'Climate'","params":{}}"#)
        .err()
        .unwrap();
    assert_eq!(rejected.statement.as_deref(), Some("RETURN 'Climate'"));
    assert!(rejected.summary.contains("parameter"));
    assert!(!rejected.summary.contains("$parameters"));
    assert!(
        rejected
            .instruction
            .starts_with("Pass data values as $parameters")
    );
    let malformed = draft::parse("no JSON here").err().unwrap();
    assert!(malformed.statement.is_none());
    assert!(malformed.summary.contains("invalid response format"));
}

#[test]
fn drafts_are_one_statement_with_separate_json_values() {
    let valid = draft::parse(
        r#"{"statement":"RETURN $person AS p;","params":{"person":{"age":33,"names":["Ada","A;B"]}}}"#,
    ).unwrap();
    assert_eq!(valid.statement, "RETURN $person AS p");
    let Value::Map(person) = &valid.params["person"] else {
        panic!("expected map")
    };
    assert_eq!(person["age"], Value::Integer(33));
    assert!(matches!(&person["names"], Value::List(names) if names.len() == 2));
    for pattern in ["[*1..3]", "[:KNOWS*..2]", "[r:KNOWS*4]"] {
        let record = json!({"statement": format!("MATCH (n)-{pattern}->(m) RETURN m LIMIT 5"), "params": {}});
        assert!(draft::parse(&record.to_string()).is_ok());
    }
    for invalid in [
        r#"{"statement":"RETURN $name AS name","params":{}}"#,
        r#"{"statement":"RETURN $a","params":{"a":true,"extra":"value"}}"#,
        r#"{"statement":"RETURN 'literal'","params":{}}"#,
        r#"{"statement":"RETURN 42","params":{}}"#,
        r#"{"statement":"RETURN true","params":{}}"#,
        r#"{"statement":"RETURN $x; CREATE (:Test)","params":{"x":1}}"#,
        r#"{"statement":"/* hidden */ EXPLAIN CREATE (:Test)","params":{}}"#,
        r#"{"statement":"PROFILE CREATE (:Test)","params":{}}"#,
        r#"{"statement":" /* empty */ ","params":{}}"#,
        r#"{"statement":"RETURN $x","params":{},"run":true}"#,
        r#"{"statement":"MATCH ()-[:LINK*1..3 {amount: 2}]->(m) RETURN m LIMIT 5","params":{}}"#,
        r#"{"statement":"MATCH (n) RETURN n.age * 3 LIMIT 5","params":{}}"#,
        "an explanation",
    ] {
        assert!(draft::parse(invalid).is_err(), "{invalid}");
    }
}

#[test]
fn ask_preview_sections_keep_exact_records_and_only_count_what_fit() {
    let mut context = AskContext::new(ContextSource::Schema);
    let budget = 256;
    assert!(context.push(Section::Index, json!({"index": "names"}), budget));
    assert!(context.push(Section::Graph, json!({"label": "sample\nrow"}), budget));
    assert!(context.push(
        Section::Sample,
        json!({"sample": {"index": "nested"}}),
        budget
    ));
    for n in [1, 2] {
        assert!(context.push(Section::Row, json!({"row": [n]}), budget));
    }
    assert!(!context.push(Section::Row, json!({"row": ["x".repeat(budget)]}), budget));
    assert!(context.truncated());
    let parts = context.sections();
    assert_eq!(parts.graph, [r#"{"label":"sample\nrow"}"#]);
    assert_eq!(parts.indexes, [r#"{"index":"names"}"#]);
    assert_eq!(parts.samples, [r#"{"sample":{"index":"nested"}}"#]);
    assert_eq!(parts.rows, [r#"{"row":[1]}"#, r#"{"row":[2]}"#]);
    assert_eq!(
        [parts.indexes, parts.graph, parts.samples, parts.rows]
            .concat()
            .join("\n"),
        context.as_str()
    );
    for budget in [0, 48, 512] {
        let mut ontology = AskContext::new(ContextSource::Ontology);
        ontology.ontology("name: Example\nversion: 1\nnodes: []\n", budget);
        let parts = ontology.sections();
        assert_eq!(parts.graph.join("\n"), ontology.as_str());
        assert!(parts.indexes.is_empty());
    }
}

#[test]
fn correction_preview_can_be_polled_and_checked_while_the_worker_is_busy() {
    use crate::model::RecordedClient;
    let session = Session::open_snapshot(&RelateEngine, &Location::Memory).unwrap();
    let (release, wait) = std::sync::mpsc::channel();
    let blocker = session.submit(move |_, _| {
        wait.recv().unwrap();
        Ok(())
    });
    let client = Arc::new(RecordedClient::new([]));
    let switches = AiDataSwitches {
        sample_values: true,
        result_rows: true,
    };
    let options = RunOptions::default();
    let mut review = CorrectionPreview::new(
        &session,
        Question {
            text: "Fix".into(),
            model: "recorded".into(),
            switches,
            options,
        },
    );
    assert_eq!(
        review
            .preview()
            .change(&session, "Fix", "recorded", switches, options),
        PreviewChange::Unchanged
    );
    for _ in 0..2 {
        assert!(!review.poll());
        review = *review.check(client.clone()).err().expect("pending");
    }
    release.send(()).unwrap();
    blocker.wait().unwrap();
    // Queue a barrier after the preview so the final poll is deterministic.
    session.submit(|_, _| Ok(())).wait().unwrap();
    assert!(review.poll());
    assert!(review.preview().ready());
    assert!(client.take_requests().is_empty());
}

fn context_of(statement: &str) -> AskContext {
    let session = Session::open_writer(&RelateEngine, &Location::Memory, true).unwrap();
    session
        .run(statement, Params::new(), RunOptions::default())
        .wait()
        .unwrap();
    context(
        &session,
        RunOptions::background(),
        AiDataSwitches::default(),
        None,
        DEFAULT_CONTEXT_BYTES,
    )
    .wait()
    .unwrap()
}

#[test]
fn a_composed_database_names_every_reserved_property() {
    let got = context_of(
        "CREATE (:Task {name: 'hidden task', status: 'private status', rt_sources: ['A','B','C'], rt_status: 'agreed', rt_conflicts: '{}'})",
    );
    let line = got
        .as_str()
        .lines()
        .find(|l| l.contains("composed"))
        .expect("a composed section");
    for name in crate::graph::provenance::RESERVED {
        assert!(line.contains(name), "{name} missing from {line}");
    }
    assert!(line.contains("only one supplies a field"));
    assert!(line.contains("Return the element for inspection"));
    assert!(!got.as_str().contains("private status"));
    assert!(!got.as_str().contains("hidden task"));
}

#[test]
fn an_ordinary_database_has_no_composed_section() {
    let got = context_of("CREATE (:Task {name: 'a'})");
    assert!(!got.as_str().contains("composed"));
}
