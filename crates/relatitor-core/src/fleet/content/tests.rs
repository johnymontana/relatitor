use super::*;
use crate::catalog::PropertyEntry;

fn fields() -> (Mapping, FieldSchema) {
    let mapping = Mapping {
        label: "A`B".into(),
        name: "full name".into(),
        property: "my field".into(),
        ..Default::default()
    };
    let entry = |name: &str, kind: &str| PropertyEntry {
        name: name.into(),
        types: vec![kind.into()],
        mandatory: Some(false),
    };
    let schema = FieldSchema::from([(
        mapping.label.clone(),
        vec![
            entry(&mapping.name, "STRING"),
            entry(&mapping.property, "LIST<INTEGER>"),
        ],
    )]);
    (mapping, schema)
}

#[test]
fn each_mode_pages_its_own_projections_and_decodes_the_recorded_reads() {
    const NAMES: &str = "MATCH (n:`A``B`) RETURN n[$name] ORDER BY id(n)";
    const PROPERTY: &str = "MATCH (n:`A``B`) RETURN n[$name], n[$property] ORDER BY id(n)";
    const EDGES: &str =
        "MATCH (a:`A``B`)-[r]->(b:`A``B`) RETURN a[$name], type(r), b[$name] ORDER BY id(r)";
    let (mapping, schema) = fields();
    for (mode, projections) in [
        (Mode::Names, &[NAMES][..]),
        (Mode::Relationships, &[NAMES, EDGES]),
        (Mode::Values, &[PROPERTY]),
        (Mode::Vectors, &[PROPERTY]),
    ] {
        let mut reads = Vec::new();
        let facts = read_fields(&mapping, mode, &schema, &CancelToken::new(), |query| {
            let projection = projections[reads.len() / 2];
            let first = reads.len().is_multiple_of(2);
            reads.push(query);
            let name = Value::String(" Ada ".into());
            let field = Value::List(vec![Value::Integer(0), Value::Integer(1)]);
            let row = match projection {
                NAMES => vec![name],
                PROPERTY => vec![name, if first { field } else { Value::Null }],
                EDGES => vec![
                    name,
                    Value::String("Knows".into()),
                    if first {
                        Value::String("Ben".into())
                    } else {
                        Value::Null
                    },
                ],
                _ => unreachable!(),
            };
            Ok(vec![row; if first { 512 } else { 1 }])
        })
        .unwrap();
        assert_eq!(reads.len(), projections.len() * 2);
        for (pages, &projection) in reads.as_chunks::<2>().0.iter().zip(projections) {
            for (query, offset) in pages.iter().zip([0, 512]) {
                assert_eq!(
                    query.statement,
                    format!("{projection} SKIP $offset LIMIT $limit")
                );
                assert_eq!(query.params["name"], Value::String(mapping.name.clone()));
                assert_eq!(query.params["limit"], Value::Integer(512));
                assert_eq!(query.params["offset"], Value::Integer(offset));
                assert_eq!(
                    query.params.get("property").cloned(),
                    (projection == PROPERTY).then(|| Value::String(mapping.property.clone()))
                );
            }
        }
        assert_eq!(facts.profile.nodes, 513);
        assert_eq!(facts.profile.duplicates["ada"], 513);
        match mode {
            Mode::Names => assert_eq!(facts.names.len(), 1),
            Mode::Relationships => {
                assert_eq!(
                    facts.edges[&("ada".into(), "Knows".into(), "ben".into())],
                    512
                );
                assert_eq!(facts.profile.skipped_edges, 1);
            }
            Mode::Values => {
                assert_eq!(facts.profile.non_null, 512);
                assert!(
                    facts
                        .values
                        .values()
                        .any(|(text, n)| text == "NULL" && *n == 1)
                );
            }
            Mode::Vectors => {
                assert_eq!(facts.profile.dimensions[&2], 512);
                assert_eq!(facts.profile.skipped_vectors, 1);
            }
        }
    }
}

#[test]
fn cancellation_stops_before_the_next_page_or_edge_read() {
    let (mapping, schema) = fields();
    let cancel = CancelToken::new();
    let mut reads = Vec::new();
    let result = read_fields(&mapping, Mode::Relationships, &schema, &cancel, |query| {
        reads.push(query);
        cancel.cancel();
        Ok(vec![vec![Value::Null]; 512])
    });
    assert!(matches!(result, Err(SessionError::Cancelled)));
    assert_eq!(reads.len(), 1);
}

#[test]
fn malformed_rows_fail_the_read() {
    let (mapping, schema) = fields();
    for (mode, row) in [
        (Mode::Names, vec![Value::Null; 2]),
        (Mode::Relationships, vec![Value::Null; 3]),
        (Mode::Values, vec![Value::Null]),
        (Mode::Vectors, vec![Value::Null; 3]),
    ] {
        let result = read_fields(&mapping, mode, &schema, &CancelToken::new(), |query| {
            if mode == Mode::Relationships && !query.statement.contains("type(r)") {
                return Ok(vec![]);
            }
            Ok(vec![row.clone()])
        });
        assert_eq!(result.err(), Some(invalid()), "{mode:?}");
    }
}

#[test]
fn stopping_keeps_the_completed_pair_and_marks_only_pending_reads_cancelled() {
    use std::sync::mpsc;
    let (tx, rx) = mpsc::channel();
    let targets = ["A", "B", "C"].map(|name| Reviewed {
        name: name.into(),
        source: Source {
            path: name.into(),
            file_id: None,
        },
        mapping: Ok(fields().0),
        locked: false,
    });
    for i in [2, 0] {
        tx.send(Event::Done(
            i,
            Ok(Outcome {
                queries: vec![ReadJob::Names.query(&fields().0, 0)],
                schema: Some(fields().1),
                facts: Ok(Facts::default()),
            }),
        ))
        .unwrap();
    }
    let cancel = CancelToken::new();
    cancel.cancel();
    let report = finish_reads(
        targets.into(),
        vec![None, None, None],
        Reads::from_updates(rx),
        Mode::Names,
        &cancel,
    )
    .unwrap();
    assert_eq!(report.coverage(0, 2), Coverage::BothEmpty);
    assert_eq!(report.columns[2].queries.len(), 1);
    assert!(matches!(
        report.columns[1].facts,
        Err(SessionError::Cancelled)
    ));
    assert_eq!(report.coverage(0, 1), Coverage::Unavailable);
}

#[test]
fn desktop_and_browser_agree_on_normalized_names_and_duplicate_counts() {
    use crate::result::Node;
    use crate::viewer::{matching, source::Source};

    let mut facts = Facts::default();
    let mut rows = Vec::new();
    for (id, value) in [
        Value::String("  NEW\tYork ".into()),
        Value::String("new york".into()),
        Value::String("  MÜNCHEN".into()),
        Value::String("  ".into()),
        Value::Null,
        Value::Integer(42),
    ]
    .into_iter()
    .enumerate()
    {
        ReadJob::Names
            .decode(&mut facts, std::slice::from_ref(&value))
            .unwrap();
        rows.push(vec![Value::Node(Node {
            id: id as i64,
            labels: vec!["Place".into()],
            properties: [("name".into(), value)].into(),
        })]);
    }
    let side = |id: u32, rows| matching::Side {
        source: Source::new(id.try_into().unwrap()),
        label: id.to_string(),
        version: "1".into(),
        complete: true,
        error: None,
        rules: vec![matching::Rule {
            label: "Place".into(),
            property: "name".into(),
            mode: matching::Mode::Normalized,
        }],
        rows,
    };
    let report = matching::compare(&matching::Input {
        baseline: side(1, rows),
        candidate: side(2, vec![]),
    })
    .unwrap();
    let mut missing = 0;
    for group in report.nodes {
        if let Some(Value::String(key)) = group.key {
            assert_eq!(
                facts.names.remove(&key).unwrap().count,
                group.baseline.len()
            );
        } else {
            missing += group.baseline.len();
        }
    }
    assert!(facts.names.is_empty());
    assert_eq!(missing, facts.profile.unnamed);
}
