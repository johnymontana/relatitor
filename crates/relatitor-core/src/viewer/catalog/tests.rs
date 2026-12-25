use super::*;
use crate::result::{Column, ColumnType, QueryKind};
use std::num::NonZeroU32;

fn wire(names: &[&str], rows: Vec<Vec<Value>>) -> String {
    let count = rows.len() as u64;
    serde_json::to_string(&ResultSet {
        columns: names
            .iter()
            .map(|name| Column {
                name: name.to_string(),
                column_type: ColumnType::Any,
            })
            .collect(),
        rows,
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

#[test]
fn exact_zero_stale_and_missing_are_distinct_and_never_cross_generations() {
    let source = Source::new(NonZeroU32::MIN);
    let mut catalog = Catalog::new(source);
    let zero = wire(&["count"], vec![vec![Value::Integer(0)]]);
    assert!(catalog.observe(source, Field::Nodes, 101, Ok(&zero)));
    assert!(catalog.observe(source, Field::Relationships, 102, Err("No counts".into())));
    assert!(catalog.observe(source, Field::Indexes, 103, Ok(&zero)));
    assert_eq!(catalog.facts[&Field::Nodes].coverage, Coverage::Exact);
    assert!(matches!(
        catalog.facts[&Field::Nodes].value,
        Some(Fact::Count(0))
    ));
    for field in [Field::Relationships, Field::Indexes] {
        assert_eq!(catalog.facts[&field].coverage, Coverage::Unsupported);
        assert!(catalog.facts[&field].value.is_none());
        assert!(catalog.facts[&field].error.is_some());
    }
    assert!(catalog.observe(source, Field::Nodes, 104, Err("Timeout".into())));
    assert!(!catalog.observe(source.reopened().unwrap(), Field::Nodes, 105, Ok(&zero)));
    assert_eq!(catalog.facts[&Field::Nodes].coverage, Coverage::Stale);
    assert_eq!(catalog.facts[&Field::Nodes].observed_at, 101);
    assert_eq!(
        catalog.facts[&Field::Nodes].error.as_deref(),
        Some("Timeout")
    );
    assert!(catalog.observe(source, Field::Nodes, 106, Ok(&zero)));
    assert_eq!(catalog.facts[&Field::Nodes].coverage, Coverage::Exact);
    assert_eq!(catalog.facts[&Field::Nodes].observed_at, 106);
}

#[test]
fn group_overflow_is_reported_and_schema_keys_stay_data() {
    let rows = wire(
        &["count", "name"],
        (0..=GROUP_LIMIT)
            .map(|n| vec![Value::Integer(1), Value::String(format!("L{n}"))])
            .collect(),
    );
    let (Fact::Groups(groups), coverage) = reduce(Field::Labels, &rows).unwrap() else {
        panic!("expected groups");
    };
    assert_eq!(groups.len(), GROUP_LIMIT);
    assert_eq!(coverage, Coverage::Sampled);

    let key = "born` at. 'time'?";
    let rows = wire(
        &["relType", "propertyName", "propertyTypes", "mandatory"],
        vec![vec![
            Value::String("[:A/B]".into()),
            Value::String(key.into()),
            Value::List(vec![Value::String("STRING".into())]),
            Value::Boolean(true),
        ]],
    );
    let (Fact::Properties(properties), coverage) =
        reduce(Field::RelationshipProperties, &rows).unwrap()
    else {
        panic!("expected properties");
    };
    assert_eq!(coverage, Coverage::Exact);
    assert_eq!(properties[0].key, key);
    assert_eq!(properties[0].owner, "A/B");
    assert_eq!(properties[0].types, ["STRING"]);
    assert!(SUMMARY.iter().all(|(_, text)| !text.contains(key)));
}

#[test]
fn lookup_checks_scope_and_kind_and_binds_exact_ids_and_limits() {
    let source = Source::new(NonZeroU32::MIN);
    let element = source.node(i64::MAX);
    let edge = Element {
        kind: Kind::Relationship,
        ..element
    };
    assert!(lookup(source.reopened().unwrap(), Lookup::Inspect(element)).is_err());
    assert!(lookup(source, Lookup::Neighbors(edge)).is_err());
    for item in [element, edge] {
        let read = lookup(source, Lookup::Inspect(item)).unwrap();
        assert!(read.statement.contains("= $id"));
        assert!(read.statement.ends_with("LIMIT 1"));
        assert!(!read.statement.contains(&i64::MAX.to_string()));
        assert_eq!(
            serde_json::from_str::<Params>(&read.parameters).unwrap()["id"],
            Value::Integer(i64::MAX)
        );
    }
    let hop = lookup(source, Lookup::Neighbors(element)).unwrap();
    assert!(hop.statement.ends_with("LIMIT $limit"));
    assert_eq!(
        serde_json::from_str::<Params>(&hop.parameters).unwrap()["limit"],
        Value::Integer(50)
    );
    assert!(
        lookup(source, Lookup::Sample)
            .unwrap()
            .statement
            .ends_with("LIMIT 200")
    );
}
