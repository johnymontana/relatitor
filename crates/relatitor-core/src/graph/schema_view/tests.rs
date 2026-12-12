use super::*;
use crate::catalog::{CatalogSource, LabelEntry, RelationshipTypeEntry};
use crate::graph::LABEL_SLOTS;
use crate::settings::ColourSlot;

fn label(name: &str, count: Count) -> LabelEntry {
    LabelEntry {
        name: name.to_owned(),
        count,
        properties: Vec::new(),
    }
}

fn rel_type(name: &str, count: u64) -> RelationshipTypeEntry {
    RelationshipTypeEntry {
        name: name.to_owned(),
        count: Count::Known(count),
        properties: Vec::new(),
    }
}

/// The catalog of the `basic` fixture, in shape: 30 people, 10 companies,
/// 10 cities.
fn basic() -> Catalog {
    Catalog {
        source: CatalogSource::Open,
        nodes: Count::Known(50),
        relationships: Count::Known(120),
        labels: vec![
            label("City", Count::Known(10)),
            label("Company", Count::Known(10)),
            label("Person", Count::Known(30)),
        ],
        relationship_types: vec![
            rel_type("KNOWS", 60),
            rel_type("LIVES_IN", 30),
            rel_type("WORKS_AT", 30),
        ],
        indexes: Vec::new(),
        constraints: Vec::new(),
    }
}

fn basic_patterns() -> Vec<SchemaPattern> {
    vec![
        SchemaPattern::new("Person", "KNOWS", "Person"),
        SchemaPattern::new("Person", "LIVES_IN", "City"),
        SchemaPattern::new("Person", "WORKS_AT", "Company"),
    ]
}

fn relationship<'a>(model: &'a GraphModel, rel_type: &str) -> &'a GraphRelationship {
    model
        .relationships()
        .iter()
        .find(|r| r.rel_type == rel_type)
        .unwrap_or_else(|| panic!("no {rel_type}"))
}

#[test]
fn the_basic_schema_has_three_labels_and_three_types() {
    let model = schema_model(&basic(), &basic_patterns(), None);
    let ids: Vec<&str> = model.nodes().iter().map(|n| n.id.as_str()).collect();
    assert_eq!(ids, ["label:City", "label:Company", "label:Person"]);
    for node in model.nodes() {
        assert_eq!(node.labels, std::slice::from_ref(&node.caption));
        assert_eq!(node.id, schema_node_id(&node.caption));
        assert_eq!(node.pinned, None);
    }
    assert_eq!(model.relationships().len(), 3);

    let knows = relationship(&model, "KNOWS");
    assert_eq!(knows.from, "label:Person");
    assert_eq!(knows.from, knows.to, "a self-relationship is a loop");
    assert_eq!(knows.caption, "KNOWS");
    let works_at = relationship(&model, "WORKS_AT");
    assert_eq!(
        (works_at.from.as_str(), works_at.to.as_str()),
        ("label:Person", "label:Company")
    );
    let lives_in = relationship(&model, "LIVES_IN");
    assert_eq!(
        (lives_in.from.as_str(), lives_in.to.as_str()),
        ("label:Person", "label:City")
    );
    assert!(model.selection().is_empty());
}

#[test]
fn sizes_grow_with_the_count_and_stay_bounded() {
    let model = schema_model(&basic(), &basic_patterns(), None);
    let size = |id: &str| model.node(id).unwrap().size;
    assert_eq!(size("label:Person"), MAX_SCHEMA_NODE_SIZE);
    assert!(size("label:Company") < size("label:Person"));
    assert_eq!(size("label:Company"), size("label:City"));
    assert!(size("label:City") > DEFAULT_NODE_SIZE);

    let mut last = schema_node_size(Some(0), 1_000_000);
    assert_eq!(last, DEFAULT_NODE_SIZE);
    for count in [1, 10, 100, 1_000, 10_000, 1_000_000] {
        let next = schema_node_size(Some(count), 1_000_000);
        assert!(next > last, "{count}: {next} > {last}");
        assert!((DEFAULT_NODE_SIZE..=MAX_SCHEMA_NODE_SIZE).contains(&next));
        last = next;
    }
    // Compressed: a thousandth of the nodes is still more than half the way.
    assert!(
        schema_node_size(Some(1_000), 1_000_000) > (DEFAULT_NODE_SIZE + MAX_SCHEMA_NODE_SIZE) / 2.
    );
    assert_eq!(schema_node_size(None, 100), DEFAULT_NODE_SIZE);
    assert_eq!(schema_node_size(Some(5), 0), DEFAULT_NODE_SIZE);
    assert_eq!(schema_node_size(Some(500), 100), MAX_SCHEMA_NODE_SIZE);
}

#[test]
fn an_unknown_count_draws_at_the_default_size() {
    let mut catalog = basic();
    catalog.labels[0].count = Count::Unknown;
    let model = schema_model(&catalog, &basic_patterns(), None);
    assert_eq!(model.node("label:City").unwrap().size, DEFAULT_NODE_SIZE);
}

#[test]
fn colours_come_from_the_saved_slots() {
    let colours: LabelColours = [
        ("Person".to_owned(), ColourSlot::new(3).unwrap()),
        ("City".to_owned(), ColourSlot::new(0).unwrap()),
    ]
    .into_iter()
    .collect();
    let model = schema_model(&basic(), &basic_patterns(), Some(&colours));
    let slot = |id: &str| model.node(id).unwrap().slot;
    assert_eq!(slot("label:Person"), 3);
    assert_eq!(slot("label:City"), 0);
    assert_eq!(slot("label:Company"), LABEL_SLOTS, "no saved slot: neutral");
    // The slot the Query graph and the chips take for the same label.
    for node in model.nodes() {
        assert_eq!(
            node.slot,
            crate::graph::style::label_slot(Some(&colours), &node.labels)
        );
    }

    let plain = schema_model(&basic(), &basic_patterns(), None);
    assert!(plain.nodes().iter().all(|n| n.slot == LABEL_SLOTS));
}

#[test]
fn a_label_with_no_pattern_is_still_a_node() {
    let mut catalog = basic();
    catalog.labels.push(label("Unused", Count::Known(0)));
    let model = schema_model(&catalog, &basic_patterns(), None);
    let unused = model.node("label:Unused").expect("a node");
    assert_eq!(unused.size, DEFAULT_NODE_SIZE);
    assert!(
        model
            .relationships()
            .iter()
            .all(|r| r.from != unused.id && r.to != unused.id)
    );
}

#[test]
fn a_label_named_only_in_a_pattern_is_a_node() {
    let mut patterns = basic_patterns();
    patterns.push(SchemaPattern::new("Person", "OWNS", "Pet"));
    let model = schema_model(&basic(), &patterns, None);
    let pet = model.node("label:Pet").expect("a node");
    assert_eq!(pet.size, DEFAULT_NODE_SIZE, "its count is not known");
    assert_eq!(relationship(&model, "OWNS").to, "label:Pet");
}

#[test]
fn an_empty_store_has_an_empty_graph() {
    let mut catalog = basic();
    catalog.labels.clear();
    catalog.relationship_types.clear();
    let model = schema_model(&catalog, &[], None);
    assert!(model.nodes().is_empty() && model.relationships().is_empty());
}

#[test]
fn relationship_ids_never_collide() {
    let a = SchemaPattern::new("b:c", "A", "d");
    let b = SchemaPattern::new("b", "A", "c:d");
    assert_ne!(schema_relationship_id(&a), schema_relationship_id(&b));
    assert_eq!(
        schema_relationship_id(&SchemaPattern::new("Person", "KNOWS", "Person")),
        "type:KNOWS:Person:Person"
    );
    let model = schema_model(&basic(), &[a, b], None);
    assert_eq!(model.relationships().len(), 2);
}
