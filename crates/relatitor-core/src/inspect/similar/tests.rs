use super::*;
use crate::catalog::{CatalogSource, Count, IndexEntry};
use crate::result::{Map, Vector};

fn index(name: &str, kind: IndexKind, entity: EntityKind, label: &str, prop: &str) -> IndexEntry {
    IndexEntry {
        name: name.into(),
        kind,
        entity,
        labels_or_types: vec![label.into()],
        properties: vec![prop.into()],
    }
}

fn catalog(indexes: Vec<IndexEntry>) -> Catalog {
    Catalog {
        source: CatalogSource::Open,
        nodes: Count::Known(1),
        relationships: Count::Known(0),
        labels: Vec::new(),
        relationship_types: Vec::new(),
        indexes,
        constraints: Vec::new(),
    }
}

fn labels(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| (*n).to_owned()).collect()
}

#[test]
fn only_node_vector_indexes_on_the_nodes_labels_are_offered_by_name() {
    let catalog = catalog(vec![
        index("z_vec", IndexKind::Vector, EntityKind::Node, "Item", "b"),
        index("a_vec", IndexKind::Vector, EntityKind::Node, "Doc", "a"),
        index(
            "text",
            IndexKind::Fulltext,
            EntityKind::Node,
            "Item",
            "text",
        ),
        index("range", IndexKind::Range, EntityKind::Node, "Item", "id"),
        index(
            "rel_vec",
            IndexKind::Vector,
            EntityKind::Relationship,
            "Item",
            "e",
        ),
        index("other", IndexKind::Vector, EntityKind::Node, "Person", "e"),
    ]);
    let found = vector_indexes_for(&catalog, &labels(&["Item", "Doc"]));
    let names: Vec<&str> = found.iter().map(|c| c.index.as_str()).collect();
    assert_eq!(names, ["a_vec", "z_vec"]);
    assert_eq!(found[1].label, "Item");
    assert_eq!(found[1].property, "b");
    assert_eq!(found[1].title(), "z_vec · Item.b");
    assert!(vector_indexes_for(&catalog, &labels(&["Person2"])).is_empty());
    assert!(vector_indexes_for(&catalog, &[]).is_empty());
}

#[test]
fn the_request_carries_every_value_as_a_parameter_and_a_bounded_count() {
    let choice = VectorIndexChoice {
        index: "item_embedding".into(),
        label: "Item".into(),
        property: "embedding".into(),
    };
    let request = similar_request(7, &choice, 10);
    assert_eq!(request.statement, FIND_SIMILAR);
    assert_eq!(request.count, 10);
    assert_eq!(request.params["id"], Value::Integer(7));
    assert_eq!(
        request.params["index"],
        Value::String("item_embedding".into())
    );
    assert_eq!(
        request.params["property"],
        Value::String("embedding".into())
    );
    assert_eq!(request.params["k"], Value::Integer(11));
    assert_eq!(request.params["limit"], Value::Integer(10));
    for value in ["item_embedding", "embedding", "Item"] {
        assert!(!FIND_SIMILAR.contains(value), "{value} is not written in");
    }
    assert!(FIND_SIMILAR.contains("LIMIT $limit"));
    assert_eq!(
        params_text(&request.params),
        "$id = 7 · $index = item_embedding · $k = 11 · $limit = 10 · $property = embedding"
    );
    assert_eq!(similar_request(7, &choice, 0).count, 1);
    assert_eq!(similar_request(7, &choice, 10_000).count, MAX_NEIGHBOURS);
    assert_eq!(
        similar_request(7, &choice, 10_000).params["k"],
        Value::Integer(MAX_NEIGHBOURS as i64 + 1)
    );
}

#[test]
fn the_stepper_moves_between_the_steps_and_stops_at_the_ends() {
    assert_eq!(step_count(DEFAULT_NEIGHBOURS, true), 20);
    assert_eq!(step_count(DEFAULT_NEIGHBOURS, false), 5);
    assert_eq!(step_count(5, false), 5);
    assert_eq!(step_count(MAX_NEIGHBOURS, true), MAX_NEIGHBOURS);
    assert_eq!(step_count(12, true), 20);
    assert_eq!(step_count(12, false), 10);
    assert_eq!(step_count(0, false), 1);
}

#[test]
fn scores_show_three_decimals() {
    assert_eq!(score_text(0.746_182_978), "0.746");
    assert_eq!(score_text(1.0), "1.000");
    assert_eq!(score_text(0.5), "0.500");
}

#[test]
fn the_warning_follows_the_vector_badges() {
    let dense = Value::Vector(Vector::float32(&[
        0.2, -0.4, 0.6, 0.1, -0.3, 0.5, 0.7, -0.1,
    ]));
    let sparse = Value::Vector(Vector::float32(&[0., 0., 0., 1., 0., 0., 0., 0.]));
    let zero = Value::Vector(Vector::float32(&[0.; 8]));
    let list = Value::List(vec![Value::Float(0.); 8]);
    assert_eq!(vector_warning(Some(&dense)), None);
    assert_eq!(vector_warning(Some(&sparse)), Some(VectorWarning::Sparse));
    assert_eq!(vector_warning(Some(&zero)), Some(VectorWarning::AllZero));
    assert_eq!(vector_warning(Some(&list)), Some(VectorWarning::AllZero));
    assert_eq!(vector_warning(None), Some(VectorWarning::Missing));
    assert_eq!(
        vector_warning(Some(&Value::String("x".into()))),
        Some(VectorWarning::Missing)
    );
    for warning in [
        VectorWarning::Missing,
        VectorWarning::AllZero,
        VectorWarning::Sparse,
    ] {
        assert!(!warning.text().is_empty());
    }
}

fn node(id: i64, label: &str, props: &[(&str, Value)]) -> SimilarHit {
    let properties: Map = props
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.clone()))
        .collect();
    SimilarHit {
        node: Node {
            id,
            labels: vec![label.into()],
            properties,
        },
        score: 0.5,
    }
}

#[test]
fn captions_follow_the_graph_rule() {
    let hits = vec![
        node(1, "Item", &[("name", Value::String("Item 01".into()))]),
        node(
            2,
            "Paper",
            &[("paperTitle", Value::String("On graphs".into()))],
        ),
        node(3, "Bare", &[("x", Value::Integer(1))]),
    ];
    assert_eq!(hit_captions(&hits), ["Item 01", "On graphs", "#3"]);
}

#[test]
fn the_scale_note_names_the_three_marks() {
    for mark in ["1.0", "0.5", "0"] {
        assert!(SCORE_SCALE_NOTE.contains(mark));
    }
}
