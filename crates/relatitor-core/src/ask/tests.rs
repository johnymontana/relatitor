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
            SCHEMA_VISUALIZATION,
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
