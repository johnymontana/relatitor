//! The inspector's pure parts: ids, the statements, type details from a
//! catalog, and what the copy buttons give. Running the statements against a
//! store is in `tests/inspect.rs`.

use super::*;
use crate::catalog::{CatalogSource, ConstraintKind, IndexKind, LabelEntry, RelationshipTypeEntry};
use crate::result::Map;

#[test]
fn element_ids_are_integers() {
    assert_eq!(parse_element_id("42"), Some(42));
    assert_eq!(
        parse_element_id(" 9007199254740993 "),
        Some(9_007_199_254_740_993)
    );
    assert_eq!(parse_element_id("-1"), Some(-1));
    assert_eq!(parse_element_id("n1"), None);
    assert_eq!(parse_element_id(""), None);
}

#[test]
fn every_statement_is_bounded_and_takes_its_values_as_parameters() {
    for statement in [NODE_BY_ID, RELATIONSHIP_BY_ID, NEIGHBOUR_GROUPS, NEIGHBOURS] {
        assert!(statement.contains("LIMIT"), "{statement} has a LIMIT");
        assert!(statement.contains("$id"), "{statement} takes the id");
        assert!(
            !statement.chars().any(|c| c.is_ascii_digit() && c != '1'),
            "{statement} writes no value but LIMIT 1"
        );
    }
    assert!(NEIGHBOUR_GROUPS.contains("LIMIT $groups"));
    assert!(NEIGHBOURS.contains("SKIP $skip LIMIT $limit"));
    assert!(NEIGHBOURS.contains("$type") && NEIGHBOURS.contains("$outgoing"));
}

#[test]
fn options_keep_safe_mode_and_always_have_a_timeout() {
    let options = inspect_options(RunOptions {
        timeout: None,
        row_limit: Some(10),
        safe_mode: true,
        namespace: Namespace::System,
    });
    assert_eq!(options.timeout, Some(DEFAULT_TIMEOUT));
    assert_eq!(options.row_limit, None);
    assert!(options.safe_mode);
    assert_eq!(options.namespace, Namespace::Data);
    let set = inspect_options(RunOptions {
        timeout: Some(std::time::Duration::from_secs(5)),
        ..RunOptions::default()
    });
    assert_eq!(set.timeout, Some(std::time::Duration::from_secs(5)));
}

#[test]
fn match_statement_keeps_the_id_a_parameter() {
    let (statement, params) = match_statement(&Selected::Node("7".into())).unwrap();
    assert_eq!(statement, "MATCH (n) WHERE id(n) = $id RETURN n");
    assert_eq!(params.get("id"), Some(&Value::Integer(7)));
    let (statement, params) = match_statement(&Selected::Relationship("12".into())).unwrap();
    assert_eq!(statement, "MATCH ()-[r]->() WHERE id(r) = $id RETURN r");
    assert_eq!(params.get("id"), Some(&Value::Integer(12)));
    assert_eq!(match_statement(&Selected::Label("Person".into())), None);
    assert_eq!(match_statement(&Selected::Node("x".into())), None);
}

#[test]
fn copy_cypher_writes_the_integer_id_in() {
    assert_eq!(
        cypher_to_copy(&Selected::Node("7".into())).as_deref(),
        Some("MATCH (n) WHERE id(n) = 7 RETURN n LIMIT 1")
    );
    assert_eq!(
        cypher_to_copy(&Selected::Relationship("12".into())).as_deref(),
        Some("MATCH ()-[r]->() WHERE id(r) = 12 RETURN r LIMIT 1")
    );
    // The id is parsed and formatted again, never copied as it came.
    assert_eq!(
        cypher_to_copy(&Selected::Node(" 7 ".into())).as_deref(),
        Some("MATCH (n) WHERE id(n) = 7 RETURN n LIMIT 1")
    );
    assert_eq!(
        cypher_to_copy(&Selected::Node("-3".into())).as_deref(),
        Some("MATCH (n) WHERE id(n) = -3 RETURN n LIMIT 1")
    );
    assert_eq!(
        cypher_to_copy(&Selected::Relationship(i64::MAX.to_string())).as_deref(),
        Some("MATCH ()-[r]->() WHERE id(r) = 9223372036854775807 RETURN r LIMIT 1")
    );
    // An id that is not an integer gives nothing to copy.
    for id in [
        "x",
        "7; DETACH DELETE n",
        "7 OR true",
        "",
        "1e3",
        "99999999999999999999",
    ] {
        assert_eq!(cypher_to_copy(&Selected::Node(id.into())), None, "{id:?}");
        assert_eq!(
            cypher_to_copy(&Selected::Relationship(id.into())),
            None,
            "{id:?}"
        );
    }
    assert_eq!(cypher_to_copy(&Selected::Label("Person".into())), None);
    assert_eq!(
        cypher_to_copy(&Selected::RelationshipType("KNOWS".into())),
        None
    );
}

#[test]
fn copy_as_json_is_the_typed_form() {
    let node = Value::Node(Node {
        id: 3,
        labels: vec!["Person".into()],
        properties: Map::from([("name".to_owned(), Value::String("Ada".into()))]),
    });
    let json: serde_json::Value = serde_json::from_str(&element_json(&node)).unwrap();
    assert_eq!(json["type"], "NODE");
    assert_eq!(json["value"]["id"], 3);
    assert_eq!(json["value"]["labels"][0], "Person");
    assert_eq!(json["value"]["properties"]["name"]["type"], "STRING");
    assert_eq!(json["value"]["properties"]["name"]["value"], "Ada");
}

fn catalog() -> Catalog {
    let property = |name: &str, types: &[&str], mandatory| PropertyEntry {
        name: name.into(),
        types: types.iter().map(|t| (*t).to_owned()).collect(),
        mandatory,
    };
    Catalog {
        source: CatalogSource::Open,
        nodes: Count::Known(4),
        relationships: Count::Known(2),
        labels: vec![
            LabelEntry {
                name: "Company".into(),
                count: Count::Known(1),
                properties: vec![property("name", &["STRING NOT NULL"], Some(true))],
            },
            LabelEntry {
                name: "Person".into(),
                count: Count::Known(3),
                properties: vec![
                    property("id", &["INTEGER NOT NULL"], Some(true)),
                    property("nick", &["STRING NOT NULL"], Some(false)),
                ],
            },
        ],
        relationship_types: vec![RelationshipTypeEntry {
            name: "KNOWS".into(),
            count: Count::Known(2),
            properties: vec![property("since", &["INTEGER NOT NULL"], None)],
        }],
        indexes: vec![
            IndexEntry {
                name: "company_name".into(),
                kind: IndexKind::Range,
                entity: EntityKind::Node,
                labels_or_types: vec!["Company".into()],
                properties: vec!["name".into()],
            },
            IndexEntry {
                name: "knows_since".into(),
                kind: IndexKind::Range,
                entity: EntityKind::Relationship,
                labels_or_types: vec!["KNOWS".into()],
                properties: vec!["since".into()],
            },
        ],
        constraints: vec![ConstraintEntry {
            name: "person_id".into(),
            kind: ConstraintKind::Unique,
            entity: EntityKind::Node,
            label_or_type: "Person".into(),
            properties: vec!["id".into()],
        }],
    }
}

#[test]
fn a_label_shows_its_count_properties_indexes_and_constraints() {
    let catalog = catalog();
    let person = type_details(&catalog, &Selected::Label("Person".into())).unwrap();
    assert_eq!(person.count, Count::Known(3));
    assert_eq!(person.properties.len(), 2);
    assert!(person.indexes.is_empty());
    assert_eq!(person.constraints[0].name, "person_id");

    let company = type_details(&catalog, &Selected::Label("Company".into())).unwrap();
    assert_eq!(company.indexes[0].name, "company_name");
    assert!(company.constraints.is_empty());

    let knows = type_details(&catalog, &Selected::RelationshipType("KNOWS".into())).unwrap();
    assert_eq!(knows.count, Count::Known(2));
    assert_eq!(knows.indexes[0].name, "knows_since");
    // A relationship type's index is not a label's, even with the same name.
    assert!(type_details(&catalog, &Selected::Label("KNOWS".into())).is_none());

    assert!(type_details(&catalog, &Selected::Label("Nobody".into())).is_none());
    assert!(type_details(&catalog, &Selected::Node("1".into())).is_none());

    let json: serde_json::Value = serde_json::from_str(&type_json(&person)).unwrap();
    assert_eq!(json["kind"], "Label");
    assert_eq!(json["name"], "Person");
    assert_eq!(json["count"], 3);
    assert_eq!(json["constraints"][0]["kind"], "unique");
}
