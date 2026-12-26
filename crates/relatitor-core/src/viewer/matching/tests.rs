use super::*;
use crate::result::Relationship;
use Status::*;

fn text(value: &str) -> Value {
    Value::String(value.into())
}

fn node(id: i64, label: &str, fields: &[(&str, Value)]) -> Value {
    Value::Node(Node {
        id,
        labels: vec![label.into()],
        properties: fields
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect(),
    })
}

fn book(id: i64, key: Value) -> Value {
    node(id, "Book", &[("isbn", key)])
}

fn place(id: i64, name: &str) -> Value {
    node(id, "Place", &[("name", text(name))])
}

fn edge(id: i64, start: i64, end: i64, weight: i64) -> Value {
    Value::Relationship(Relationship {
        id,
        start,
        end,
        rel_type: "SET_IN".into(),
        properties: Map::from([("weight".into(), Value::Integer(weight))]),
    })
}

fn input(a: Vec<Value>, b: Vec<Value>) -> Input {
    let side = |id: u32, rows| Side {
        source: Source::new(id.try_into().unwrap()),
        label: format!("Source {id}"),
        version: id.to_string(),
        complete: true,
        error: None,
        rows: vec![rows],
        rules: vec![
            Rule {
                label: "Book".into(),
                property: "isbn".into(),
                mode: Mode::Exact,
            },
            Rule {
                label: "Place".into(),
                property: "name".into(),
                mode: Mode::Normalized,
            },
        ],
    };
    Input {
        baseline: side(1, a),
        candidate: side(2, b),
    }
}

#[test]
fn only_explicit_mappings_link_records() {
    for (a, b, statuses) in [
        (book(77, text("1")), book(4, text("1")), vec![Unchanged]),
        (
            book(77, text("1")),
            book(77, Value::Integer(1)),
            vec![Added, Removed],
        ),
        (
            book(1, text("ABC")),
            book(1, text("abc")),
            vec![Removed, Added],
        ),
        (
            place(1, "Earth"),
            place(1, "Mars (Planet)"),
            vec![Removed, Added],
        ),
        (
            book(1, text("earth")),
            place(1, "Earth"),
            vec![Removed, Added],
        ),
        (
            book(1, Value::Null),
            node(1, "Book", &[]),
            vec![Unknown, Unknown],
        ),
        (
            place(1, " "),
            node(1, "Place", &[("name", Value::Integer(1))]),
            vec![Unknown, Unknown],
        ),
        (
            place(1, "  New\tYORK "),
            place(55, "new york"),
            vec![Changed],
        ),
    ] {
        let report = compare(&input(vec![a.clone()], vec![b.clone()])).unwrap();
        assert_eq!(
            report.nodes.iter().map(|g| g.status).collect::<Vec<_>>(),
            statuses
        );
        if report.nodes.len() == 1 {
            let g = &report.nodes[0];
            assert_eq!(g.baseline[0].value, a);
            assert_eq!(g.candidate[0].value, b);
            assert_eq!(g.baseline[0].element.source, report.baseline.source);
            assert_eq!(g.candidate[0].element.source, report.candidate.source);
        }
    }
    let mut data = input(
        vec![book(2, text("1"))],
        vec![node(2, "Work", &[("code", text("1"))])],
    );
    let result = compare(&data).unwrap();
    assert!(result.nodes[1].reason.contains("No label mapping"));
    data.candidate.rules[0].label = "Work".into();
    data.candidate.rules[0].property = "code".into();
    let result = compare(&data).unwrap();
    assert_eq!(result.nodes.len(), 1);
    assert_eq!(result.nodes[0].key, Some(text("1")));
}

#[test]
fn absent_null_and_typed_properties_survive_two_captures_of_one_source() {
    let a = node(
        1,
        "Book",
        &[
            ("isbn", text("1")),
            ("x", Value::Null),
            ("y", Value::Integer(2)),
        ],
    );
    let b = node(
        1,
        "Book",
        &[("isbn", text("1")), ("y", text("2")), ("z", Value::Null)],
    );
    let mut data = input(vec![a], vec![b]);
    data.candidate.source = data.baseline.source;
    let report = compare(&data).unwrap();
    assert_eq!(report.baseline.source, report.candidate.source);
    assert_ne!(report.baseline.version, report.candidate.version);
    let g = &report.nodes[0];
    assert_eq!(g.status, Changed);
    let changes = g
        .changes
        .iter()
        .map(|c| (c.property.as_str(), c.before.clone(), c.after.clone()))
        .collect::<Vec<_>>();
    assert_eq!(
        changes,
        [
            ("x", Some(Value::Null), None),
            ("y", Some(Value::Integer(2)), Some(text("2"))),
            ("z", None, Some(Value::Null)),
        ]
    );
}

#[test]
fn reversed_direction_multiplicity_and_loops_are_distinct() {
    let mut data = input(
        vec![
            book(1, text("1")),
            place(2, "Earth"),
            edge(1, 1, 2, 0),
            edge(2, 1, 1, 1),
            edge(3, 1, 1, 2),
            edge(4, 2, 2, 3),
        ],
        vec![
            book(2, text("1")),
            place(1, "Earth"),
            edge(1, 1, 2, 0),
            edge(2, 2, 2, 5),
            edge(3, 2, 2, 1),
            edge(4, 1, 1, 3),
            edge(5, 1, 1, 3),
        ],
    );
    // Repeated rows in a result are not additional edges.
    data.baseline.rows.push(vec![edge(4, 2, 2, 3)]);
    let report = compare(&data).unwrap();
    let edges = &report.relationships;
    assert_eq!(
        edges.iter().map(|g| g.status).collect::<Vec<_>>(),
        [Unchanged, Changed, Removed, Added, Unchanged, Added]
    );
    assert_eq!(edges[0].baseline[0].element.id, 2);
    assert_eq!(edges[0].candidate[0].element.id, 3);
    assert_eq!(edges[1].changes[0].before, Some(Value::Integer(2)));
    assert_eq!(edges[1].changes[0].after, Some(Value::Integer(5)));
    assert!(edges[2].reason.contains("Reverse direction"));
    assert!(edges[3].reason.contains("Reverse direction"));
    assert!(!edges[5].reason.contains("Reverse direction"));
    data.baseline.rows.reverse();
    data.candidate.rows[0].reverse();
    assert_eq!(
        encoded(&report).unwrap(),
        encoded(&compare(&data).unwrap()).unwrap()
    );
}

#[test]
fn partial_coverage_cannot_establish_additions_or_removals() {
    let mut data = input(vec![place(2, "Earth"), edge(1, 2, 2, 1)], vec![]);
    for (status, complete, error) in [
        (Removed, true, None),
        (Unknown, false, None),
        (Unknown, true, Some("locked".into())),
    ] {
        data.candidate.complete = complete;
        data.candidate.error = error;
        let report = compare(&data).unwrap();
        assert_eq!(report.nodes[0].status, status);
        assert_eq!(report.relationships[0].status, status);
        assert_eq!(report.candidate.complete, status != Unknown);
        std::mem::swap(&mut data.baseline, &mut data.candidate);
        let reversed = compare(&data).unwrap();
        let expected = if status == Removed { Added } else { Unknown };
        assert_eq!(reversed.nodes[0].status, expected);
        assert_eq!(reversed.relationships[0].status, expected);
        std::mem::swap(&mut data.baseline, &mut data.candidate);
    }
}

#[test]
fn duplicates_are_linear_and_ambiguous_endpoints_stay_separate() {
    let many = || {
        (0..5000)
            .map(|id| book(id, text("1")))
            .chain([edge(1, 1, 2, 0)])
            .collect()
    };
    let report = compare(&input(many(), many())).unwrap();
    assert_eq!(report.nodes.len(), 1);
    let group = &report.nodes[0];
    assert_eq!(group.status, Ambiguous);
    assert_eq!((group.baseline.len(), group.candidate.len()), (5000, 5000));
    assert_eq!(report.relationships.len(), 2);
    assert!(report.relationships.iter().all(|g| g.status == Unknown));
    let too_many = (0..=MAX_ELEMENTS as i64)
        .map(|id| book(id, text("1")))
        .collect();
    assert!(
        compare(&input(too_many, vec![]))
            .unwrap_err()
            .contains("Narrow")
    );
}

#[test]
fn multiple_unmatched_parallel_properties_cannot_be_paired_by_id() {
    let side = |n| vec![place(1, "Earth"), edge(1, 1, 1, n), edge(2, 1, 1, n + 1)];
    let report = compare(&input(side(1), side(3))).unwrap();
    let group = &report.relationships[0];
    assert_eq!(group.status, Ambiguous);
    assert_eq!((group.baseline.len(), group.candidate.len()), (2, 2));
    assert!(group.changes.is_empty());
}

#[test]
fn overlay_scopes_ids_and_preserves_parallel_edges_loops_and_ambiguity() {
    use crate::viewer::overlay::project;
    let pair = input(
        vec![
            book(0, text("ISBN")),
            place(2, "Earth"),
            edge(1, 0, 2, 2),
            edge(2, 0, 2, 2),
            edge(3, 2, 2, 3),
        ],
        vec![
            book(1, text("ISBN")),
            place(3, "Earth"),
            place(2, "Mars"),
            edge(1, 1, 3, 2),
            edge(2, 3, 3, 3),
            edge(3, 1, 2, 4),
        ],
    );
    let report = compare(&pair).unwrap();
    let both = project(&report, [true, true]).unwrap();
    assert_eq!(both.model.nodes().len(), 3);
    assert_eq!(both.model.relationships().len(), 4);
    assert_eq!(
        both.model
            .relationships()
            .iter()
            .filter(|r| r.from == r.to)
            .count(),
        1
    );
    assert_eq!(
        both.items
            .iter()
            .filter(|i| i.members == [Some(0), Some(0)])
            .count(),
        4
    );
    let left = project(&report, [true, false]).unwrap();
    assert_eq!(left.model.nodes().len(), 2);
    assert_eq!(left.model.relationships().len(), 3);
    for n in left.model.nodes() {
        assert_eq!(both.model.node(&n.id).unwrap().slot, n.slot);
    }
    let mut duplicate = pair;
    duplicate.baseline.rows[0].push(book(8, text("ISBN")));
    let ambiguous = project(&compare(&duplicate).unwrap(), [true, true]).unwrap();
    assert_eq!(ambiguous.model.nodes().len(), 5);
    assert_eq!(ambiguous.model.relationships().len(), 5);
    assert_eq!(
        ambiguous
            .items
            .iter()
            .filter(|item| item.kind == "node" && item.caption.contains("unresolved"))
            .count(),
        3
    );
}

#[test]
fn projection_over_budget_fails_without_a_partial_graph() {
    let input = input(
        (0..1001).map(|id| place(id, &id.to_string())).collect(),
        vec![],
    );
    let report = compare(&input).unwrap();
    assert!(
        matches!(crate::viewer::overlay::project(&report,[true,true]),Err(e) if e.contains("1,000"))
    );
}

#[test]
fn diff_reverses_and_keeps_filter_endpoints() {
    use crate::viewer::diff::{Capture, Pair, compare, project};
    let input = input(
        vec![book(0, text("ISBN"))],
        vec![book(1, text("ISBN")), place(2, "Earth"), edge(2, 1, 2, 3)],
    );
    let capture = |side| Capture {
        side,
        statement: "same".into(),
        parameters: "{}".into(),
        columns: vec![],
        stale: false,
    };
    let pair = || Pair {
        baseline: capture(input.baseline.clone()),
        candidate: capture(input.candidate.clone()),
    };
    let (report, warnings) = compare(pair()).unwrap();
    assert!(warnings.is_empty());
    let result = project(&report, [true, true], Some(Added)).unwrap();
    assert_eq!(result.items.len(), 3);
    assert_eq!(
        result
            .items
            .iter()
            .filter(|i| i.caption.starts_with("Added"))
            .count(),
        2
    );
    assert_eq!(result.model.nodes().len(), 2);
    assert_eq!(result.model.relationships().len(), 1);
    let mut reverse = pair();
    std::mem::swap(&mut reverse.baseline, &mut reverse.candidate);
    assert_eq!(compare(reverse).unwrap().0.relationships[0].status, Removed);
    let mut stale = pair();
    stale.baseline.stale = true;
    let (report, warnings) = compare(stale).unwrap();
    assert!(!warnings.is_empty());
    assert_eq!(report.relationships[0].status, Unknown);
    let mut filtered = pair();
    filtered.candidate.parameters = "{\"x\":2}".into();
    let (report, warnings) = compare(filtered).unwrap();
    assert!(!warnings.is_empty());
    assert!(
        report
            .nodes
            .iter()
            .chain(&report.relationships)
            .all(|g| g.status == Unknown)
    );
}

#[test]
fn diff_same_source_separate_versions_and_nulls() {
    use crate::viewer::diff::{Capture, Pair, compare};
    let a = book(0, text("ISBN"));
    let b = node(0, "Book", &[("isbn", text("ISBN")), ("x", Value::Null)]);
    let mut input = input(vec![a], vec![b]);
    input.candidate.source = input.baseline.source;
    let capture = |side| Capture {
        side,
        statement: "same".into(),
        parameters: "{}".into(),
        columns: vec![],
        stale: false,
    };
    let (report, _) = compare(Pair {
        baseline: capture(input.baseline),
        candidate: capture(input.candidate),
    })
    .unwrap();
    assert_ne!(report.baseline.version, report.candidate.version);
    assert_eq!(report.nodes[0].changes[0].before, None);
    assert_eq!(report.nodes[0].changes[0].after, Some(Value::Null));
}
