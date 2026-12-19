use super::*;
use crate::graph::bridge::Target;
use crate::result::{Map, Node, Relationship, Value};

fn node(id: i64, labels: &[&str]) -> Node {
    Node {
        id,
        labels: labels.iter().map(|l| (*l).to_owned()).collect(),
        properties: Map::from([("name".to_owned(), Value::String(format!("n{id}")))]),
    }
}

fn rel(id: i64, start: i64, end: i64) -> Relationship {
    Relationship {
        id,
        start,
        end,
        rel_type: "LINKS".into(),
        properties: Map::new(),
    }
}

/// A result of three people in a line: 1 -> 2 -> 3.
fn base() -> result::Graph {
    result::Graph {
        nodes: vec![
            node(1, &["Person"]),
            node(2, &["Person"]),
            node(3, &["Person"]),
        ],
        relationships: vec![rel(10, 1, 2), rel(11, 2, 3)],
    }
}

fn ids<T>(items: &[T], id: impl Fn(&T) -> &str) -> Vec<String> {
    items.iter().map(|x| id(x).to_owned()).collect()
}

fn full(exploration: &Exploration) -> GraphModel {
    explored_graph(&base(), exploration, None, false).model
}

#[test]
fn an_expansion_adds_only_what_is_not_in_view() {
    let mut exploration = Exploration::new();
    // Node 2's neighbours: 1 and 3, already in view, and a new city.
    exploration.add(
        &[
            node(2, &["Person"]),
            node(1, &["Person"]),
            node(4, &["City"]),
        ],
        &[rel(10, 1, 2), rel(12, 2, 4)],
    );
    let model = full(&exploration);
    assert_eq!(ids(model.nodes(), |n| &n.id), ["1", "2", "3", "4"]);
    assert_eq!(ids(model.relationships(), |r| &r.id), ["10", "11", "12"]);

    // The same expansion again adds nothing.
    let before = exploration.clone();
    exploration.add(
        &[node(4, &["City"]), node(2, &["Person"])],
        &[rel(12, 2, 4)],
    );
    assert_eq!(exploration.added(), before.added());
    let current = full(&before);
    let target = full(&exploration);
    assert!(changes(&current, &target).is_empty());

    // An expansion of nodes and relationships all in view adds nothing.
    let plain = full(&Exploration::new());
    let mut only_known = Exploration::new();
    only_known.add(
        &[node(1, &["Person"]), node(2, &["Person"])],
        &[rel(10, 1, 2)],
    );
    assert!(changes(&plain, &full(&only_known)).is_empty());
}

#[test]
fn removing_from_view_keeps_the_data_and_an_expansion_brings_it_back() {
    let mut exploration = Exploration::new();
    exploration.remove(&Selection::of_nodes(["3"]));
    let model = full(&exploration);
    assert_eq!(ids(model.nodes(), |n| &n.id), ["1", "2"]);
    // The relationship to the removed node goes with it.
    assert_eq!(ids(model.relationships(), |r| &r.id), ["10"]);
    assert!(exploration.is_removed("3"));

    // A relationship alone.
    exploration.remove(&Selection {
        nodes: vec![],
        relationships: vec!["10".into()],
    });
    assert!(full(&exploration).relationships().is_empty());

    // Expanding to node 3 again shows it again.
    exploration.add(&[node(3, &["Person"])], &[rel(11, 2, 3)]);
    let model = full(&exploration);
    assert!(model.node("3").is_some());
    assert!(model.relationship("11").is_some());
    assert!(model.relationship("10").is_none(), "still removed");
}

#[test]
fn a_hidden_label_keeps_its_chip_and_a_round_trip_keeps_pins() {
    let mut b = base();
    b.nodes.push(node(4, &["City"]));
    b.relationships.push(rel(12, 3, 4));
    let mut exploration = Exploration::new();
    exploration.record_pins(&[NodePosition {
        id: "4".into(),
        x: 7.,
        y: -2.,
    }]);
    let shown = visible(
        &explored_graph(&b, &exploration, None, false).model,
        &exploration,
    );
    assert_eq!(
        shown.node("4").unwrap().pinned,
        Some(Point { x: 7., y: -2. })
    );

    assert!(exploration.hide_label("City"));
    assert!(!exploration.hide_label("City"));
    let graph = explored_graph(&b, &exploration, None, false);
    let hidden = visible(&graph.model, &exploration);
    assert!(hidden.node("4").is_none());
    assert!(hidden.relationship("12").is_none());
    assert_eq!(hidden.nodes().len(), 3);
    // The legend still has the chip.
    match &graph.legend {
        crate::graph::style::Legend::Labels(chips) => {
            assert!(chips.iter().any(|c| c.label == "City" && c.count == 1));
        }
        other => panic!("a legend of labels, not {other:?}"),
    }
    let change = changes(&shown, &hidden);
    assert_eq!(change.remove_nodes, ["4"]);
    assert!(change.add_nodes.is_empty());

    assert!(exploration.show_label("City"));
    let back = visible(
        &explored_graph(&b, &exploration, None, false).model,
        &exploration,
    );
    assert_eq!(back, shown, "showing it again restores it, pin and all");
    let change = changes(&hidden, &back);
    assert_eq!(ids(&change.add_nodes, |n| &n.id), ["4"]);
    assert_eq!(ids(&change.add_relationships, |r| &r.id), ["12"]);
    assert!(change.remove_nodes.is_empty());
}

#[test]
fn a_node_with_two_labels_hides_only_when_both_are_hidden() {
    let b = result::Graph {
        nodes: vec![node(1, &["Person", "Author"]), node(2, &["Person"])],
        relationships: vec![rel(10, 1, 2)],
    };
    let mut exploration = Exploration::new();
    exploration.hide_label("Person");
    let shown = visible(
        &explored_graph(&b, &exploration, None, false).model,
        &exploration,
    );
    assert_eq!(ids(shown.nodes(), |n| &n.id), ["1"]);
    exploration.hide_label("Author");
    let shown = visible(
        &explored_graph(&b, &exploration, None, false).model,
        &exploration,
    );
    assert!(shown.nodes().is_empty());
    // A node with no label is never hidden.
    assert!(!is_hidden_node(&[], &exploration));
}

#[test]
fn changes_touch_only_what_differs() {
    let current = full(&Exploration::new());
    let mut exploration = Exploration::new();
    exploration.remove(&Selection::of_nodes(["1"]));
    exploration.add(&[node(5, &["Person"])], &[rel(13, 3, 5)]);
    let target = full(&exploration);
    let change = changes(&current, &target);
    assert_eq!(change.remove_nodes, ["1"]);
    assert_eq!(change.remove_relationships, ["10"]);
    assert_eq!(ids(&change.add_nodes, |n| &n.id), ["5"]);
    assert_eq!(ids(&change.add_relationships, |r| &r.id), ["13"]);

    // Applied in order, removals then additions, it gives the target.
    let mut model = current.clone();
    model.remove(&change.remove_nodes, &change.remove_relationships);
    model
        .add(change.add_nodes.clone(), change.add_relationships.clone())
        .unwrap();
    let mut a = ids(model.nodes(), |n| &n.id);
    let mut b = ids(target.nodes(), |n| &n.id);
    a.sort();
    b.sort();
    assert_eq!(a, b);
    assert!(changes(&model, &target).is_empty());
}

#[test]
fn pins_and_clearing() {
    let mut exploration = Exploration::new();
    assert!(exploration.is_empty());
    exploration.record_pins(&[NodePosition {
        id: "2".into(),
        x: 1.,
        y: 2.,
    }]);
    assert!(!exploration.is_empty());
    assert_eq!(
        full(&exploration).node("2").unwrap().pinned,
        Some(Point { x: 1., y: 2. })
    );
    exploration.unpin_all();
    assert!(
        full(&exploration)
            .nodes()
            .iter()
            .all(|n| n.pinned.is_none())
    );
    exploration.hide_label("Person");
    exploration.add(&[node(9, &["X"])], &[]);
    exploration.clear();
    assert!(exploration.is_empty());
    assert_eq!(exploration, Exploration::default());
}

#[test]
fn a_new_result_keeps_only_the_hidden_labels() {
    let mut exploration = Exploration::new();
    exploration.add(&[node(9, &["X"])], &[rel(19, 3, 9)]);
    exploration.remove(&Selection::of_nodes(["1".to_owned()]));
    exploration.record_pins(&[NodePosition {
        id: "2".into(),
        x: 1.,
        y: 2.,
    }]);
    exploration.hide_label("Company");
    exploration.hide_label("City");

    let next = exploration.for_new_result();
    assert!(next.added().nodes.is_empty());
    assert!(next.added().relationships.is_empty());
    assert!(!next.is_removed("1"));
    assert_eq!(next.pin("2"), None);
    assert_eq!(
        next.hidden_labels().iter().collect::<Vec<_>>(),
        ["City", "Company"]
    );
    let mut only_hidden = Exploration::new();
    only_hidden.hide_label("City");
    only_hidden.hide_label("Company");
    assert_eq!(next, only_hidden);
    // The old exploration is left as it was.
    assert!(exploration.is_removed("1"));
}

fn chips_of(legend: &Legend) -> Vec<(String, u32, usize)> {
    let chips = match legend {
        Legend::Labels(chips) => chips,
        Legend::Groups { labels, .. }
        | Legend::Amounts { labels, .. }
        | Legend::Status { labels, .. } => labels,
    };
    chips
        .iter()
        .map(|c| (c.label.clone(), c.slot, c.count))
        .collect()
}

#[test]
fn pending_counts_ignore_visibility_and_do_not_count_the_same_element_twice() {
    use crate::edit::{Change, ElementId::Stored, Stage, preview::projected_graph};

    let mut base = base();
    base.relationships.push(rel(1, 1, 1)); // A self-loop sharing a node's numeric id.
    let mut view = Exploration::new();
    view.add(&base.nodes, &base.relationships);
    let mut stage = Stage::new();
    let created = stage.create_node(vec!["Person".into(), "Author".into()], Map::new());
    let edge = stage.create_relationship(Stored(3), created, "KNOWS".into(), Map::new());
    stage.push(Change::DeleteRelationship { id: Stored(10) });
    for id in [Stored(1), Stored(2)] {
        stage.push(Change::DeleteNode { id, detach: true });
    }
    let project = |view: &Exploration, stage: &Stage| {
        projected_graph(&base, view, None, false, stage, &Default::default())
    };
    let (full, pending) = project(&view, &stage);
    assert_eq!(view_counts(&full.model), (4, 4));
    assert_eq!(chips_of(&full.legend), [("Person".into(), 0, 4)]);
    assert_eq!(pending, "+1 Person · −2 Person · +1 KNOWS · −3 LINKS");
    assert!(
        full.model
            .relationship("11")
            .unwrap()
            .caption
            .starts_with("Delete")
    );
    view.remove(&Selection {
        nodes: vec!["1".into()],
        relationships: vec![crate::edit::canvas::graph_id(edge)],
    });
    let (removed, deltas) = project(&view, &stage);
    assert_eq!(removed, full);
    assert_eq!(deltas, pending);
    assert_eq!(view_counts(&visible(&removed.model, &view)), (3, 1));
    view.hide_label("Person");
    view.hide_label("Author");
    let (hidden, deltas) = project(&view, &stage);
    assert_eq!(deltas, pending);
    assert_eq!(view_counts(&visible(&hidden.model, &view)), (0, 0));
    assert_eq!(chips_of(&hidden.legend)[0].2, 4);
    stage.push(Change::DeleteNode {
        id: created,
        detach: true,
    });
    assert_eq!(project(&view, &stage).1, "−2 Person · −3 LINKS");
    assert!(stage.undo());
    assert_eq!(project(&view, &stage).1, pending);
    assert_eq!((base.nodes.len(), base.relationships.len()), (3, 3));
    // A different result lacks the stored endpoint and the deleted targets.
    let (next, deltas) = projected_graph(
        &result::Graph::default(),
        &view.for_new_result(),
        None,
        false,
        &stage,
        &Default::default(),
    );
    assert_eq!(deltas, "+1 Person");
    assert_eq!(view_counts(&next.model), (1, 0));
}

#[test]
fn ordinary_and_pending_counts_share_render_removals() {
    use crate::edit::{Stage, preview::projected_graph};

    let base = base();
    let mut view = Exploration::new();
    view.remove(&Selection::of_nodes(["1"]));
    view.hide_label("Person");

    let ordinary = explored_graph(&base, &view, None, false);
    let mut stage = Stage::new();
    stage.create_node(vec!["Person".into()], Map::new());
    let (pending, deltas) = projected_graph(&base, &view, None, false, &stage, &Default::default());

    assert_eq!(view_counts(&ordinary.model), (2, 1));
    assert_eq!(chips_of(&ordinary.legend), [("Person".into(), 0, 2)]);
    assert_eq!(view_counts(&pending.model), (4, 2));
    assert_eq!(chips_of(&pending.legend), [("Person".into(), 0, 4)]);
    assert_eq!(deltas, "+1 Person");
    assert_eq!(view_counts(&visible(&ordinary.model, &view)), (0, 0));
    assert_eq!(view_counts(&visible(&pending.model, &view)), (0, 0));
}

#[test]
fn pending_counts_keep_property_groups_and_absent_hidden_labels() {
    use crate::edit::{Stage, preview::projected_graph};
    let mut prefs = DatabasePreferences::default();
    prefs
        .graph_style
        .set_colour_by("Person", Some("name".into()));
    let mut view = Exploration::new();
    view.hide_label("City");
    let mut stage = Stage::new();
    stage.create_node(vec!["Person".into()], Map::new());
    stage.create_node(vec!["Company".into()], Map::new());
    let (projected, pending) = projected_graph(
        &base(),
        &view,
        Some(&prefs),
        false,
        &stage,
        &Default::default(),
    );
    assert_eq!(pending, "+1 Company · +1 Person");
    let Legend::Groups {
        groups,
        other,
        labels,
        ..
    } = projected.legend
    else {
        panic!("expected property groups")
    };
    assert_eq!(groups.iter().map(|g| g.count).sum::<usize>(), 3);
    assert_eq!(other, 1);
    assert_eq!((labels[0].label.as_str(), labels[0].count), ("Company", 1));
    assert_eq!((labels[1].label.as_str(), labels[1].count), ("City", 0));
}

#[test]
fn a_hidden_label_with_no_nodes_keeps_a_chip_in_its_slot() {
    let prefs = DatabasePreferences {
        label_colours: [
            (
                "Person".to_owned(),
                crate::settings::ColourSlot::new(0).unwrap(),
            ),
            (
                "Company".to_owned(),
                crate::settings::ColourSlot::new(5).unwrap(),
            ),
        ]
        .into_iter()
        .collect(),
        ..DatabasePreferences::default()
    };
    let mut exploration = Exploration::new();
    exploration.hide_label("Company");
    exploration.hide_label("Ghost");
    exploration.hide_label("Person");
    let graph = explored_graph(&base(), &exploration, Some(&prefs), false);
    assert_eq!(
        chips_of(&graph.legend),
        [
            ("Person".to_owned(), 0, 3),
            ("Company".to_owned(), 5, 0),
            ("Ghost".to_owned(), LABEL_SLOTS, 0),
        ],
        "the result's chips first, then the absent hidden labels by name, \
         in the saved slot or the neutral"
    );

    // Nothing hidden: nothing added.
    let plain = explored_graph(&base(), &Exploration::new(), Some(&prefs), false);
    assert_eq!(chips_of(&plain.legend), [("Person".to_owned(), 0, 3)]);

    // Twice is the same as once.
    let mut legend = graph.legend.clone();
    keep_hidden_chips(&mut legend, exploration.hidden_labels(), Some(&prefs));
    assert_eq!(legend, graph.legend);
}

#[test]
fn a_legend_coloured_by_a_property_keeps_hidden_chips_with_the_other_labels() {
    let mut legend = Legend::Groups {
        label: "City".into(),
        property: "country".into(),
        groups: Vec::new(),
        other: 0,
        labels: vec![LegendChip {
            label: "Person".into(),
            slot: 0,
            count: 2,
        }],
    };
    let hidden: BTreeSet<String> = ["City", "Company", "Person"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    keep_hidden_chips(&mut legend, &hidden, None);
    assert_eq!(
        chips_of(&legend),
        [
            ("Person".to_owned(), 0, 2),
            ("Company".to_owned(), LABEL_SLOTS, 0),
        ],
        "the coloured label keeps its chip at the head, not among the others"
    );

    let mut legend = Legend::Amounts {
        label: "Person".into(),
        property: "age".into(),
        steps: Vec::new(),
        other: 0,
        labels: Vec::new(),
    };
    keep_hidden_chips(&mut legend, &hidden, None);
    assert_eq!(
        chips_of(&legend),
        [
            ("City".to_owned(), LABEL_SLOTS, 0),
            ("Company".to_owned(), LABEL_SLOTS, 0),
        ]
    );
}

#[test]
fn an_expansion_warns_only_past_the_limit() {
    assert_eq!(expand_warning(900, 100), None);
    let warning = expand_warning(950, 100).expect("1,050 is above 1,000");
    assert_eq!(
        warning,
        ExpandWarning {
            in_view: 950,
            at_most: 100,
            limit: VIEW_NODE_LIMIT,
        }
    );
    assert_eq!(
        warning.text(),
        "This can add up to 100 nodes; the view would hold 1,050, above 1,000."
    );
    assert_eq!(
        expand_warning_above(3, 1, 3).unwrap().text(),
        "This can add up to 1 node; the view would hold 4, above 3."
    );
    assert_eq!(expand_warning_above(2, 1, 3), None);
    assert_eq!(expand_warning(usize::MAX, 1).map(|w| w.limit), Some(1_000));
}

#[test]
fn counts_and_tips_read_as_words() {
    assert_eq!(
        view_counts_text(120, 340),
        "120 nodes · 340 relationships in view"
    );
    assert_eq!(view_counts_text(1, 1), "1 node · 1 relationship in view");
    assert_eq!(
        view_counts_text(12_000, 0),
        "12,000 nodes · 0 relationships in view"
    );
    let graph = explored_graph(&base(), &Exploration::new(), None, false);
    assert_eq!(view_counts(&graph.model), (3, 2));
    assert_eq!(
        hover_tip(
            &graph.model,
            &graph.captions,
            &Target::Node { id: "1".into() }
        ),
        Some(("n1".to_owned(), "Person".to_owned()))
    );
    assert_eq!(
        hover_tip(
            &graph.model,
            &graph.captions,
            &Target::Relationship { id: "11".into() }
        ),
        Some(("LINKS".to_owned(), "n2 → n3".to_owned()))
    );
    assert_eq!(
        hover_tip(
            &graph.model,
            &graph.captions,
            &Target::Node { id: "99".into() }
        ),
        None
    );
    assert_eq!(Direction::of(true), Direction::Outgoing);
    assert_eq!(Direction::of(false), Direction::Incoming);
}

#[test]
fn a_label_of_a_composed_graph_hides_and_shows_again() {
    let mut task = node(4, &["Task"]);
    task.properties
        .insert("rt_status".into(), Value::String("agreed".into()));
    let mut b = base();
    b.nodes.push(task);
    let mut exploration = Exploration::new();
    assert!(exploration.hide_label("Task"));
    // A label the graph holds none of keeps a chip so it can be shown again.
    assert!(exploration.hide_label("City"));

    let graph = explored_graph(&b, &exploration, None, true);
    assert!(matches!(graph.legend, Legend::Status { .. }));
    let labels: Vec<String> = chips_of(&graph.legend).into_iter().map(|c| c.0).collect();
    assert_eq!(labels, ["Person", "Task", "City"]);
    let shown = visible(&graph.model, &exploration);
    assert!(shown.node("4").is_none(), "Task is hidden");

    exploration.show_label("Task");
    let graph = explored_graph(&b, &exploration, None, true);
    assert!(visible(&graph.model, &exploration).node("4").is_some());
}

#[test]
fn a_composed_graph_shows_one_store_and_a_new_result_keeps_it() {
    let sources = |letters: &[&str]| {
        Value::List(letters.iter().map(|l| Value::String((*l).into())).collect())
    };
    let mut b = base();
    b.nodes[0]
        .properties
        .insert("rt_sources".into(), sources(&["A"]));
    b.nodes[1]
        .properties
        .insert("rt_sources".into(), sources(&["A", "B"]));
    // Node 3 carries no provenance: it stays in view.
    b.relationships[0]
        .properties
        .insert("rt_sources".into(), sources(&["A"]));
    let mut exploration = Exploration::new();
    exploration.set_store(Some("B".into()));

    let model = explored_graph(&b, &exploration, None, true).model;
    let shown = visible(&model, &exploration);
    assert_eq!(ids(shown.nodes(), |n| &n.id), ["2", "3"]);
    assert_eq!(ids(shown.relationships(), |r| &r.id), ["11"]);
    assert_eq!(exploration.for_new_result().store(), Some("B"));

    exploration.set_store(None);
    let model = explored_graph(&b, &exploration, None, true).model;
    assert_eq!(visible(&model, &exploration).nodes().len(), 3);
}
