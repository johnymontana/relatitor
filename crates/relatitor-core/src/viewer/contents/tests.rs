use super::*;
use crate::result::{Column, ColumnType, QueryKind};

fn mapping(mode: Comparison, id: u32) -> Mapping {
    Mapping {
        source: Source::new(id.try_into().unwrap()),
        title: id.to_string(),
        mode,
        label: "Book".into(),
        key: "title".into(),
        field: "data".into(),
        model: "model".into(),
        other: "Place".into(),
        other_key: "name".into(),
    }
}

fn wire(records: Vec<Value>) -> String {
    let count = records.len() as u64;
    serde_json::to_string(&ResultSet {
        columns: vec![Column {
            name: "n".into(),
            column_type: ColumnType::Node,
        }],
        rows: records.into_iter().map(|n| vec![n]).collect(),
        total_rows: count,
        kept_rows: count,
        truncated: false,
        query_kind: QueryKind::Read,
        timings: Default::default(),
        plan: None,
        notifications: vec![],
    })
    .unwrap()
}

fn book(id: i64, data: Value, model: &str) -> Value {
    Value::Node(Node {
        id,
        labels: vec!["Book".into()],
        properties: [
            ("title".into(), Value::String("Red mars ".into())),
            ("data".into(), data),
            ("model".into(), Value::String(model.into())),
        ]
        .into(),
    })
}

fn vector(values: &[f64]) -> Value {
    Value::List(values.iter().copied().map(Value::Float).collect())
}

fn observe(mode: Comparison, id: u32, rows: Vec<Value>) -> Observation {
    Observation::read(mapping(mode, id), "v1".into(), &wire(rows)).unwrap()
}

#[test]
fn vector_scores_use_the_desktop_metric_and_exclude_ineligible_records() {
    let sample =
        |id, payload, model| observe(Comparison::Vectors, id, vec![book(5, payload, model)]);
    let first = sample(1, vector(&[1., 0.]), "one");
    for (vector, score) in [([1., 0.], 100.), ([0., 1.], 50.), ([-1., 0.], 0.)] {
        let other = sample(2, self::vector(&vector), "one");
        let report = pair(&first, &other, true).unwrap();
        assert!((report.percent.unwrap() - score).abs() < 1e-10);
        assert_eq!(report.shared, 1);
        assert_eq!(report.items[0].similarity, Some(score / 100.));
    }
    for (vector, model, reason) in [
        (vector(&[1.]), "one", "Different dimensions"),
        (vector(&[1., 0.]), "two", "Different models"),
        (vector(&[0., 0.]), "one", "No direction"),
        (vector(&[1., f64::NAN]), "one", "invalid"),
        (Value::Boolean(false), "one", "invalid"),
        (Value::Null, "one", "invalid"),
    ] {
        let report = pair(&first, &sample(2, vector, model), true).unwrap();
        assert_eq!(report.percent, None);
        assert_eq!(report.excluded, 1);
        assert!(report.items[0].group.reason.contains(reason));
    }
    let repeated = observe(
        Comparison::Vectors,
        2,
        vec![
            book(1, vector(&[1., 0.]), "one"),
            book(2, vector(&[1., 0.]), "one"),
        ],
    );
    let duplicates = pair(&first, &repeated, true).unwrap();
    assert_eq!(duplicates.percent, None);
    assert_eq!(duplicates.items[0].group.status, Status::Ambiguous);
}

#[test]
fn null_only_and_empty_are_not_agreement_and_distinct_types_do_not_collide() {
    let a = observe(Comparison::Values, 1, vec![book(1, Value::Null, "")]);
    let b = observe(Comparison::Values, 2, vec![book(2, Value::Null, "")]);
    let empty = observe(Comparison::Values, 3, vec![]);
    for (l, r, expected) in [
        (&a, &b, "Only NULL shared"),
        (&a, &empty, "Second empty"),
        (&empty, &empty, "Both empty"),
    ] {
        let report = pair(l, r, false).unwrap();
        assert_eq!(report.note, expected);
        assert_eq!(report.percent, None);
    }
    let a = observe(Comparison::Values, 1, vec![book(1, Value::Integer(1), "")]);
    let b = observe(Comparison::Values, 2, vec![book(1, Value::Float(1.), "")]);
    let report = pair(&a, &b, true).unwrap();
    assert_eq!(report.percent, Some(0.));
    assert_eq!(report.union, 2);
    let element = report
        .items
        .iter()
        .find_map(|i| i.group.baseline.first())
        .unwrap()
        .element;
    assert!(b.inspect(element).is_err());
    assert_eq!(a.inspect(element).unwrap().rows.len(), 1);
}

#[test]
fn bound_transfer_and_calculation_and_withhold_partial_scores() {
    let rules = mapping(Comparison::Vectors, 1);
    assert!(Observation::read(rules, "v".into(), &" ".repeat(MAX_BYTES + 1)).is_err());
    let records = (0..66)
        .map(|i| {
            book(
                i,
                Value::Vector(crate::result::Vector::float32(&[1.; 1000])),
                "",
            )
        })
        .collect();
    assert!(
        Observation::read(mapping(Comparison::Vectors, 1), "v".into(), &wire(records))
            .err()
            .unwrap()
            .contains("coordinates")
    );
    let a = observe(
        Comparison::Values,
        1,
        (0..=ROWS)
            .map(|i| book(i as i64, Value::Integer(2), ""))
            .collect(),
    );
    let b = observe(Comparison::Values, 2, vec![book(1, Value::Integer(3), "")]);
    assert_eq!(a.profile.rows, ROWS);
    assert!(a.profile.truncated);
    let report = pair(&a, &b, true).unwrap();
    assert_eq!(report.percent, None);
    assert!(
        report
            .items
            .iter()
            .all(|i| i.group.status == Status::Unknown)
    );
    let mut m = mapping(Comparison::Edges, 1);
    m.label = "bad`\n})".into();
    let plan = m.plan().unwrap();
    assert!(!plan.statement.contains("bad"));
    assert!(plan.parameters.contains("bad"));
}
