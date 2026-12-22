use super::*;
use crate::graph::LABEL_SLOTS;
use crate::result::{Column, ColumnType, Map, Node, Path, QueryKind, Relationship, Timings};

fn props(pairs: &[(&str, Value)]) -> Map {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.clone()))
        .collect()
}

fn text(s: &str) -> Value {
    Value::String(s.to_owned())
}

fn node(id: i64, labels: &[&str], pairs: &[(&str, Value)]) -> Node {
    Node {
        id,
        labels: labels.iter().map(|l| (*l).to_owned()).collect(),
        properties: props(pairs),
    }
}

fn rel(id: i64, start: i64, end: i64, rel_type: &str) -> Relationship {
    Relationship {
        id,
        start,
        end,
        rel_type: rel_type.to_owned(),
        properties: Map::new(),
    }
}

fn rows(columns: &[&str], rows: Vec<Vec<Value>>) -> ResultSet {
    ResultSet {
        columns: columns
            .iter()
            .map(|name| Column {
                name: (*name).to_owned(),
                column_type: ColumnType::Any,
            })
            .collect(),
        kept_rows: rows.len() as u64,
        total_rows: rows.len() as u64,
        rows,
        truncated: false,
        query_kind: QueryKind::Read,
        timings: Timings::default(),
        plan: None,
        notifications: Vec::new(),
    }
}

fn ids(selection: &[String]) -> Vec<&str> {
    selection.iter().map(String::as_str).collect()
}

/// Two people who work at one company, as paths, and a person on their own.
fn people_and_company() -> ResultSet {
    let ada = node(1, &["Person"], &[("name", text("Ada Lovelace"))]);
    let alan = node(2, &["Person"], &[("name", text("Alan Turing"))]);
    let acme = node(
        3,
        &["Company"],
        &[("title", text("Acme Analytical Engines Ltd"))],
    );
    let grace = node(4, &["Person", "Admiral"], &[("name", text("Grace Hopper"))]);
    let path = |p: &Node, r: i64| {
        Value::Path(Path {
            nodes: vec![p.clone(), acme.clone()],
            relationships: vec![rel(r, p.id, 3, "WORKS_AT")],
        })
    };
    rows(
        &["p"],
        vec![
            vec![path(&ada, 10)],
            vec![path(&alan, 11)],
            vec![Value::Node(grace)],
        ],
    )
}

#[test]
fn a_result_of_paths_becomes_the_model_with_both_ends_of_each_relationship() {
    let graph = result_graph(&people_and_company(), None);
    let model = &graph.model;
    let node_ids: Vec<&str> = model.nodes().iter().map(|n| n.id.as_str()).collect();
    assert_eq!(node_ids, ["1", "3", "2", "4"]);
    let rel_ids: Vec<&str> = model
        .relationships()
        .iter()
        .map(|r| r.id.as_str())
        .collect();
    assert_eq!(rel_ids, ["10", "11"]);
    let works = model.relationship("10").unwrap();
    assert_eq!((works.from.as_str(), works.to.as_str()), ("1", "3"));
    assert_eq!(works.caption, "WORKS_AT");
    // Person has three nodes, Company one: Person takes the first slot.
    assert_eq!(model.node("1").unwrap().slot, 0);
    assert_eq!(model.node("4").unwrap().slot, 0);
    assert_eq!(model.node("3").unwrap().slot, 1);
}

#[test]
fn a_relationship_whose_end_is_missing_is_left_out() {
    let graph = result_graph(
        &rows(
            &["a", "r"],
            vec![vec![
                Value::Node(node(1, &["A"], &[])),
                Value::Relationship(rel(7, 1, 99, "TO")),
            ]],
        ),
        None,
    );
    assert_eq!(graph.model.nodes().len(), 1);
    assert!(graph.model.relationships().is_empty());
}

#[test]
fn a_result_with_no_elements_is_an_empty_graph() {
    let graph = result_graph(&rows(&["n"], vec![vec![Value::Integer(3)]]), None);
    assert!(graph.model.nodes().is_empty());
    assert!(graph.captions.is_empty());
    assert!(legend(&graph.model).is_empty());
}

#[test]
fn each_label_takes_its_own_caption_key() {
    let graph = result::Graph {
        nodes: vec![
            node(1, &["Person"], &[("name", text("Ada"))]),
            node(2, &["Person"], &[("name", text("Alan"))]),
            // Movies have a title, and only one has a name.
            node(
                3,
                &["Movie"],
                &[("title", text("Metropolis")), ("name", text("m1"))],
            ),
            node(4, &["Movie"], &[("title", text("Brazil"))]),
            node(5, &["Movie"], &[("title", text("Alien"))]),
            // No usual key: a name-like key is found.
            node(
                6,
                &["City"],
                &[("cityName", text("Lisbon")), ("pop", Value::Integer(5))],
            ),
            // Nothing name-like at all.
            node(7, &["Point"], &[("x", Value::Integer(1))]),
            // An empty string does not count.
            node(8, &["Tag"], &[("name", text(""))]),
        ],
        relationships: vec![],
    };
    let keys = caption_keys(&graph);
    assert_eq!(keys.get("Person").map(String::as_str), Some("name"));
    assert_eq!(keys.get("Movie").map(String::as_str), Some("title"));
    assert_eq!(keys.get("City").map(String::as_str), Some("cityName"));
    assert_eq!(keys.get("Point"), None);
    assert_eq!(keys.get("Tag"), None);

    let shown = graph_of(&graph, None, Colouring::Labels);
    let caption = |id: &str| shown.model.node(id).unwrap().caption.clone();
    assert_eq!(caption("3"), "Metropolis", "the label's key, not `name`");
    assert_eq!(caption("6"), "Lisbon");
    assert_eq!(caption("7"), "Point", "no key: the label");
    assert_eq!(caption("8"), "Tag");
}

#[test]
fn a_key_most_nodes_have_wins_over_an_earlier_one_few_have() {
    let graph = result::Graph {
        nodes: vec![
            node(1, &["Doc"], &[("title", text("A")), ("name", text("a"))]),
            node(2, &["Doc"], &[("title", text("B"))]),
            node(3, &["Doc"], &[("title", text("C"))]),
        ],
        relationships: vec![],
    };
    assert_eq!(
        caption_keys(&graph).get("Doc").map(String::as_str),
        Some("title")
    );
    // With no key on most nodes, the one on the most nodes is taken.
    let graph = result::Graph {
        nodes: vec![
            node(1, &["Doc"], &[("title", text("A"))]),
            node(2, &["Doc"], &[("name", text("b"))]),
            node(3, &["Doc"], &[]),
            node(4, &["Doc"], &[("title", text("D"))]),
            node(5, &["Doc"], &[]),
        ],
        relationships: vec![],
    };
    assert_eq!(
        caption_keys(&graph).get("Doc").map(String::as_str),
        Some("title")
    );
}

#[test]
fn captions_are_cut_on_the_node_and_kept_whole_for_search() {
    let graph = result_graph(&people_and_company(), None);
    let acme = graph.model.node("3").unwrap();
    assert_eq!(acme.caption, "Acme Analytical Engines…");
    assert_eq!(acme.caption.chars().count(), CAPTION_MAX_CHARS);
    assert_eq!(graph.captions["3"], "Acme Analytical Engines Ltd");
    assert_eq!(graph.model.node("1").unwrap().caption, "Ada Lovelace");
}

#[test]
fn truncation_cuts_between_characters() {
    assert_eq!(truncate_caption("short", 24), "short");
    assert_eq!(truncate_caption("exactly5", 8), "exactly5");
    assert_eq!(truncate_caption("abcdefghij", 5), "abcd…");
    // Multi-byte characters are never split.
    assert_eq!(truncate_caption("ÅÄÖÜßéèêëç", 4), "ÅÄÖ…");
    assert_eq!(truncate_caption("東京都千代田区丸の内", 6), "東京都千代…");
    assert_eq!(truncate_caption("🦀🦀🦀🦀", 3), "🦀🦀…");
    // A space before the cut is dropped.
    assert_eq!(truncate_caption("ab cdef", 4), "ab…");
    assert_eq!(truncate_caption("anything", 0), "");
    assert_eq!(truncate_caption("anything", 1), "…");
}

#[test]
fn the_legend_lists_labels_by_node_count_then_name_with_slots() {
    let mut graph = people_and_company();
    graph.rows.push(vec![
        Value::Node(node(5, &["City"], &[])),
        Value::Node(node(6, &[], &[])),
    ]);
    let model = result_graph(&graph, None).model;
    assert_eq!(
        legend(&model),
        [
            LegendChip {
                label: "Person".into(),
                slot: 0,
                count: 3
            },
            LegendChip {
                label: "City".into(),
                slot: 1,
                count: 1
            },
            LegendChip {
                label: "Company".into(),
                slot: 2,
                count: 1
            },
        ]
    );
    assert_eq!(
        model.node("6").unwrap().slot,
        LABEL_SLOTS,
        "no label: the neutral"
    );
}

#[test]
fn a_label_selects_every_node_that_carries_it() {
    let model = result_graph(&people_and_company(), None).model;
    assert_eq!(
        ids(&label_selection(&model, "Person").nodes),
        ["1", "2", "4"]
    );
    // A second label counts too.
    assert_eq!(ids(&label_selection(&model, "Admiral").nodes), ["4"]);
    assert!(label_selection(&model, "Nobody").is_empty());
}

#[test]
fn search_matches_the_full_caption_ignoring_case() {
    let graph = result_graph(&people_and_company(), None);
    let find = |text: &str| search(&graph.model, &graph.captions, text);
    assert_eq!(ids(&find("al").nodes), ["3", "2"]);
    assert_eq!(ids(&find("e").nodes), ["1", "3", "4"]);
    assert_eq!(ids(&find("TURING").nodes), ["2"]);
    // The part cut from the node's caption is still found.
    assert_eq!(ids(&find("ltd").nodes), ["3"]);
    assert!(find("").is_empty());
    assert!(find("   ").is_empty());
    assert!(find("zebra").is_empty());
    assert!(find("al").relationships.is_empty());
}

#[test]
fn same_elements_ignores_order_and_captions() {
    let a = result_graph(&people_and_company(), None).model;
    let mut reordered = people_and_company();
    reordered.rows.reverse();
    let b = result_graph(&reordered, None).model;
    assert_ne!(a, b, "the order differs");
    assert!(same_elements(&a, &b));

    let mut fewer = people_and_company();
    fewer.rows.pop();
    assert!(!same_elements(&a, &result_graph(&fewer, None).model));
    // The same nodes with a relationship fewer differ too.
    let mut no_rel = people_and_company();
    no_rel.rows[0] = vec![
        Value::Node(node(1, &["Person"], &[])),
        Value::Node(node(3, &["Company"], &[])),
    ];
    assert!(!same_elements(&a, &result_graph(&no_rel, None).model));
    assert!(same_elements(&GraphModel::new(), &GraphModel::new()));
}

#[test]
fn each_kind_of_inspector_element_selects_its_graph_elements() {
    let model = result_graph(&people_and_company(), None).model;
    assert!(selection_for(None, &model).is_empty());
    assert_eq!(
        selection_for(Some(&Selected::Node("2".into())), &model),
        Selection::of_nodes(["2"])
    );
    assert!(selection_for(Some(&Selected::Node("99".into())), &model).is_empty());
    let r = selection_for(Some(&Selected::Relationship("11".into())), &model);
    assert_eq!(ids(&r.relationships), ["11"]);
    assert!(r.nodes.is_empty());
    assert!(selection_for(Some(&Selected::Relationship("99".into())), &model).is_empty());
    assert_eq!(
        ids(&selection_for(Some(&Selected::Label("Person".into())), &model).nodes),
        ["1", "2", "4"]
    );
    let t = selection_for(Some(&Selected::RelationshipType("WORKS_AT".into())), &model);
    assert_eq!(ids(&t.relationships), ["10", "11"]);
    assert!(t.nodes.is_empty());
}

#[test]
fn the_graph_follows_the_inspector_but_keeps_a_box_of_nodes() {
    let mut model = result_graph(&people_and_company(), None).model;
    // In step: nothing selected anywhere.
    assert_eq!(mirror(None, &model), None);
    // The table picks a node: the graph selects it.
    let picked = Selected::Node("2".into());
    assert_eq!(
        mirror(Some(&picked), &model),
        Some(Selection::of_nodes(["2"]))
    );
    model.select(Selection::of_nodes(["2"]));
    assert_eq!(mirror(Some(&picked), &model), None);
    // A box drawn on the page: the inspector shows its first node, and the
    // graph keeps the whole box.
    model.record_selection(Selection::of_nodes(["1", "3"]));
    assert_eq!(mirror(Some(&Selected::Node("1".into())), &model), None);
    // A label chip: its nodes, then in step.
    let label = Selected::Label("Person".into());
    let want = mirror(Some(&label), &model).expect("the label's nodes");
    assert_eq!(ids(&want.nodes), ["1", "2", "4"]);
    model.select(want);
    assert_eq!(mirror(Some(&label), &model), None);
    // The inspector clears: so does the graph.
    assert_eq!(mirror(None, &model), Some(Selection::default()));
    model.select(Selection::default());
    // A node the graph does not hold leaves the graph as it is, for good.
    assert_eq!(mirror(Some(&Selected::Node("99".into())), &model), None);
}
