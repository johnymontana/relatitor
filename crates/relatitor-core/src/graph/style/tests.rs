use super::*;
use crate::catalog::{CatalogSource, Count, LabelEntry};
use crate::graph::provenance::{STATUS, Status};
use crate::graph::result_view::{graph_of, result_graph};
use crate::result::{Column, ColumnType, Map, Node, QueryKind, Relationship, ResultSet, Timings};
use crate::settings::DatabasePreferences;

fn slot(i: u8) -> ColourSlot {
    ColourSlot::new(i).unwrap()
}

fn catalog(labels: &[(&str, Option<u64>)]) -> Catalog {
    let mut labels: Vec<LabelEntry> = labels
        .iter()
        .map(|(name, count)| LabelEntry {
            name: (*name).to_owned(),
            count: count.map_or(Count::Unknown, Count::Known),
            properties: Vec::new(),
        })
        .collect();
    labels.sort_by(|a, b| a.name.cmp(&b.name));
    Catalog {
        source: CatalogSource::Open,
        nodes: Count::Unknown,
        relationships: Count::Unknown,
        labels,
        relationship_types: Vec::new(),
        indexes: Vec::new(),
        constraints: Vec::new(),
    }
}

fn slots_of(colours: &LabelColours) -> Vec<(&str, u8)> {
    colours.iter().map(|(l, s)| (l, s.index())).collect()
}

fn node(id: i64, label: &str, pairs: &[(&str, Value)]) -> Node {
    Node {
        id,
        labels: vec![label.to_owned()],
        properties: pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect(),
    }
}

fn rel(id: i64, start: i64, end: i64, rel_type: &str, pairs: &[(&str, Value)]) -> Relationship {
    Relationship {
        id,
        start,
        end,
        rel_type: rel_type.to_owned(),
        properties: pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect::<Map>(),
    }
}

fn rows_of(values: Vec<Value>) -> ResultSet {
    ResultSet {
        columns: vec![Column {
            name: "n".into(),
            column_type: ColumnType::Any,
        }],
        kept_rows: values.len() as u64,
        total_rows: values.len() as u64,
        rows: values.into_iter().map(|v| vec![v]).collect(),
        truncated: false,
        query_kind: QueryKind::Read,
        timings: Timings::default(),
        plan: None,
        notifications: Vec::new(),
    }
}

fn text(s: &str) -> Value {
    Value::String(s.to_owned())
}

#[test]
fn the_first_open_takes_slots_by_node_count_then_name() {
    let catalog = catalog(&[
        ("City", Some(10)),
        ("Company", Some(10)),
        ("Person", Some(30)),
        ("Ghost", None),
    ]);
    let colours = assign_label_colours(&LabelColours::default(), &catalog);
    assert_eq!(
        slots_of(&colours),
        [("City", 1), ("Company", 2), ("Ghost", 3), ("Person", 0)],
        "Person has the most; City and Company tie and go by name; unknown is last"
    );
    // The same catalog twice gives the same colours, and assigning again moves nothing.
    assert_eq!(
        assign_label_colours(&LabelColours::default(), &catalog),
        colours
    );
    assert_eq!(assign_label_colours(&colours, &catalog), colours);
}

#[test]
fn saved_slots_are_kept_when_counts_change() {
    let saved: LabelColours = [("Person".to_owned(), slot(0)), ("City".to_owned(), slot(1))]
        .into_iter()
        .collect();
    // City now has far more nodes than Person: nobody moves.
    let catalog = catalog(&[("City", Some(500)), ("Person", Some(3))]);
    assert_eq!(assign_label_colours(&saved, &catalog), saved);
}

#[test]
fn a_new_label_takes_a_free_slot_and_nobody_moves() {
    let saved: LabelColours = [("Person".to_owned(), slot(0)), ("City".to_owned(), slot(2))]
        .into_iter()
        .collect();
    let catalog = catalog(&[
        ("City", Some(10)),
        ("Person", Some(30)),
        ("Topic", Some(1000)),
        ("Tag", Some(5)),
    ]);
    let colours = assign_label_colours(&saved, &catalog);
    assert_eq!(
        slots_of(&colours),
        [("City", 2), ("Person", 0), ("Tag", 3), ("Topic", 1)],
        "the free slots in order, by count"
    );
    // A saved label no longer in the catalog keeps its slot too.
    let gone = assign_label_colours(&saved, &self::catalog(&[("New", Some(1))]));
    assert_eq!(slots_of(&gone), [("City", 2), ("New", 1), ("Person", 0)]);
}

#[test]
fn the_ninth_label_is_neutral() {
    let names: Vec<(String, Option<u64>)> = (0..9)
        .map(|i| (format!("L{i}"), Some(100 - i as u64)))
        .collect();
    let borrowed: Vec<(&str, Option<u64>)> = names.iter().map(|(n, c)| (n.as_str(), *c)).collect();
    let colours = assign_label_colours(&LabelColours::default(), &catalog(&borrowed));
    for i in 0..8u8 {
        assert_eq!(colours.slot(&format!("L{i}")), Some(slot(i)));
    }
    assert_eq!(colours.slot("L8"), None);
    assert_eq!(label_slot(Some(&colours), &["L8".into()]), LABEL_SLOTS);
}

#[test]
fn a_label_made_neutral_does_not_take_a_slot_back() {
    let catalog = catalog(&[("A", Some(3)), ("B", Some(2))]);
    let mut colours = assign_label_colours(&LabelColours::default(), &catalog);
    colours.clear("A");
    let neutral = BTreeSet::from(["A".to_owned()]);
    let again = assign_label_colours_except(&colours, &catalog, &neutral);
    assert_eq!(slots_of(&again), [("B", 1)]);
}

#[test]
fn label_slot_reads_the_first_label() {
    let colours: LabelColours = [("City".to_owned(), slot(4))].into_iter().collect();
    let labels = |l: &[&str]| l.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    assert_eq!(
        label_slot(None, &labels(&["City"])),
        LABEL_SLOTS,
        "not loaded"
    );
    assert_eq!(label_slot(Some(&colours), &labels(&["City", "Place"])), 4);
    assert_eq!(
        label_slot(Some(&colours), &labels(&["Place", "City"])),
        LABEL_SLOTS,
        "the first label decides"
    );
    assert_eq!(label_slot(Some(&colours), &[]), LABEL_SLOTS);
    assert_eq!(slot_map(&colours).get("City"), Some(&4));
}

#[test]
fn hiding_a_label_does_not_change_any_other_colour() {
    let prefs = DatabasePreferences {
        label_colours: [
            ("Person".to_owned(), slot(0)),
            ("City".to_owned(), slot(1)),
            ("Company".to_owned(), slot(2)),
        ]
        .into_iter()
        .collect(),
        ..DatabasePreferences::default()
    };
    let all = rows_of(vec![
        Value::Node(node(1, "Person", &[])),
        Value::Node(node(2, "Person", &[])),
        Value::Node(node(3, "City", &[])),
        Value::Node(node(4, "Company", &[])),
        Value::Node(node(5, "Company", &[])),
        Value::Node(node(6, "Company", &[])),
    ]);
    // The same result without the Company nodes, as a filter would show it.
    let fewer = rows_of(all.rows[..3].iter().map(|r| r[0].clone()).collect());
    let a = result_graph(&all, Some(&prefs)).model;
    let b = result_graph(&fewer, Some(&prefs)).model;
    for id in ["1", "2", "3"] {
        assert_eq!(a.node(id).unwrap().slot, b.node(id).unwrap().slot, "{id}");
    }
    assert_eq!(a.node("1").unwrap().slot, 0);
    assert_eq!(a.node("3").unwrap().slot, 1);
    assert_eq!(a.node("4").unwrap().slot, 2);
    // Ranking by count in the result would have moved them.
    let unsaved = result_graph(&all, None).model;
    assert_eq!(unsaved.node("4").unwrap().slot, 0);
}

#[test]
fn eight_values_make_five_groups_and_other() {
    let values: Vec<Value> = ["a", "b", "c", "d", "e", "f", "g", "h", "a", "b", "a"]
        .iter()
        .map(|v| text(v))
        .collect();
    let (groups, other) = colour_groups(&values);
    assert_eq!(
        groups,
        [
            ("a".to_owned(), 0),
            ("b".to_owned(), 1),
            ("c".to_owned(), 2),
            ("d".to_owned(), 3),
            ("e".to_owned(), 4)
        ]
    );
    assert!(other);
    let (few, other) = colour_groups(&[text("x"), Value::Null, text("")]);
    assert_eq!(few, [("x".to_owned(), 0)]);
    assert!(!other);
}

#[test]
fn colour_by_text_shows_five_groups_other_and_a_legend() {
    let mut prefs = DatabasePreferences::default();
    prefs.label_colours.assign("City", slot(3));
    prefs.label_colours.assign("Person", slot(0));
    prefs
        .graph_style
        .set_colour_by("City", Some("country".into()));
    let countries = ["PT", "KE", "JP", "AU", "BR", "IS", "CA", "IN"];
    let mut values: Vec<Value> = countries
        .iter()
        .enumerate()
        .map(|(i, c)| Value::Node(node(i as i64 + 1, "City", &[("country", text(c))])))
        .collect();
    values.push(Value::Node(node(100, "Person", &[])));
    let shown = result_graph(&rows_of(values), Some(&prefs));
    let Legend::Groups {
        label,
        property,
        groups,
        other,
        labels,
    } = &shown.legend
    else {
        panic!("{:?}", shown.legend);
    };
    assert_eq!((label.as_str(), property.as_str()), ("City", "country"));
    assert_eq!(groups.len(), MAX_COLOUR_GROUPS);
    assert_eq!(*other, 3);
    assert_eq!(
        labels,
        &[LegendChip {
            label: "Person".into(),
            slot: 0,
            count: 1
        }]
    );
    assert_eq!(
        shown.legend.len(),
        7,
        "five groups, Other and the Person chip"
    );
    // Ties go by value text: AU, BR, CA, IN, IS take the slots, leaving out
    // Person's slot 0. City's own slot 3 is free.
    assert_eq!(groups[0].value, "AU");
    assert_eq!(
        groups.iter().map(|g| g.slot).collect::<Vec<_>>(),
        [1, 2, 3, 4, 5]
    );
    assert_eq!(shown.model.node("4").unwrap().slot, 1, "AU");
    assert_eq!(
        shown.model.node("1").unwrap().slot,
        LABEL_SLOTS,
        "PT is Other"
    );
    // While City is coloured by a property, other labels keep their slots.
    assert_eq!(shown.model.node("100").unwrap().slot, 0);
}

#[test]
fn colour_by_a_number_uses_the_amounts_steps() {
    assert_eq!(amount_step(0., 0., 100.), 1);
    assert_eq!(amount_step(24.9, 0., 100.), 1);
    assert_eq!(amount_step(25., 0., 100.), 2);
    assert_eq!(amount_step(74., 0., 100.), 3);
    assert_eq!(amount_step(100., 0., 100.), 4);
    assert_eq!(amount_step(7., 7., 7.), 4, "equal bounds");
    assert_eq!(amount_range(1, 0., 100.), (0., 25.));
    assert_eq!(amount_range(4, 0., 100.), (75., 100.));

    let mut prefs = DatabasePreferences::default();
    prefs
        .graph_style
        .set_colour_by("Person", Some("age".into()));
    let values = [20, 30, 40, 50, 60]
        .iter()
        .enumerate()
        .map(|(i, age)| {
            Value::Node(node(
                i as i64 + 1,
                "Person",
                &[("age", Value::Integer(*age))],
            ))
        })
        .chain([Value::Node(node(9, "Person", &[]))])
        .collect();
    let shown = result_graph(&rows_of(values), Some(&prefs));
    let amounts: Vec<Option<u8>> = shown.model.nodes().iter().map(|n| n.amount).collect();
    assert_eq!(amounts, [Some(1), Some(2), Some(3), Some(4), Some(4), None]);
    let Legend::Amounts { steps, .. } = &shown.legend else {
        panic!("{:?}", shown.legend);
    };
    assert_eq!(
        steps.iter().map(|s| s.count).collect::<Vec<_>>(),
        [1, 1, 1, 2]
    );
    assert_eq!((steps[0].from, steps[3].to), (20., 60.));
    assert_eq!(steps[0].range(), "20–30");
    assert_eq!(short_number(1. / 3.), "0.33");
    assert_eq!(short_number(2.5), "2.5");
    assert_eq!(short_number(-4.), "-4");
}

#[test]
fn sizes_and_widths_stay_in_their_bounds() {
    const { assert!(MIN_NODE_SIZE >= DEFAULT_NODE_SIZE * 0.8) };
    assert_eq!(node_size(0., 0., 10.), MIN_NODE_SIZE);
    assert_eq!(node_size(10., 0., 10.), MAX_NODE_SIZE);
    assert_eq!(node_size(-5., 0., 10.), MIN_NODE_SIZE, "held inside");
    // Area, not diameter: half the range is more than half the diameter.
    assert!(node_size(5., 0., 10.) > (MIN_NODE_SIZE + MAX_NODE_SIZE) / 2.);
    assert_eq!(scaled(5., 0., 10., 1., 3.), 2.);
    assert_eq!(scaled(5., 5., 5., 1., 3.), 2., "equal bounds: the middle");
    let fixed = LabelStyle {
        size: Some(500.),
        ..LabelStyle::default()
    };
    assert_eq!(fixed_node_size(Some(&fixed)), MAX_NODE_SIZE);
    assert_eq!(fixed_node_size(None), DEFAULT_NODE_SIZE);
    let thin = RelationshipStyle {
        width: Some(0.),
        ..RelationshipStyle::default()
    };
    assert_eq!(fixed_rel_width(Some(&thin)), MIN_REL_WIDTH);
    assert_eq!(fixed_rel_width(None), DEFAULT_REL_WIDTH);
}

#[test]
fn a_style_sizes_nodes_widens_relationships_and_sets_captions() {
    let mut prefs = DatabasePreferences::default();
    prefs.graph_style.label_mut("Person").size_by = Some("age".into());
    prefs.graph_style.label_mut("Person").caption = Some("age".into());
    prefs.graph_style.label_mut("City").size = Some(40.);
    let knows = prefs.graph_style.relationship_mut("KNOWS");
    knows.width_by = Some("weight".into());
    knows.caption = Some("weight".into());
    prefs.graph_style.relationship_mut("LIVES_IN").width = Some(3.);
    let graph = result::Graph {
        nodes: vec![
            node(
                1,
                "Person",
                &[("age", Value::Integer(20)), ("name", text("A"))],
            ),
            node(
                2,
                "Person",
                &[("age", Value::Integer(60)), ("name", text("B"))],
            ),
            node(3, "City", &[("name", text("Lisbon"))]),
        ],
        relationships: vec![
            rel(10, 1, 2, "KNOWS", &[("weight", Value::Float(0.5))]),
            rel(11, 2, 1, "KNOWS", &[("weight", Value::Float(1.5))]),
            rel(12, 1, 3, "LIVES_IN", &[]),
        ],
    };
    let shown = graph_of(&graph, Some(&prefs), Colouring::Labels);
    let m = &shown.model;
    assert_eq!(m.node("1").unwrap().size, MIN_NODE_SIZE);
    assert_eq!(m.node("2").unwrap().size, MAX_NODE_SIZE);
    assert_eq!(m.node("3").unwrap().size, 40.);
    assert_eq!(
        m.node("1").unwrap().caption,
        "20",
        "the chosen caption wins over name"
    );
    assert_eq!(m.node("3").unwrap().caption, "Lisbon");
    assert_eq!(m.relationship("10").unwrap().width, MIN_REL_WIDTH);
    assert_eq!(m.relationship("11").unwrap().width, MAX_REL_WIDTH);
    assert_eq!(m.relationship("11").unwrap().caption, "1.5");
    assert_eq!(m.relationship("12").unwrap().width, 3.);
    assert_eq!(m.relationship("12").unwrap().caption, "LIVES_IN");
    assert!(matches!(shown.legend, Legend::Labels(_)));
}

#[test]
fn only_number_properties_size_or_widen() {
    let prop = |types: &[&str]| PropertyEntry {
        name: "p".into(),
        types: types.iter().map(|t| (*t).to_owned()).collect(),
        mandatory: None,
    };
    assert!(is_number_property(&prop(&["INTEGER NOT NULL"])));
    assert!(is_number_property(&prop(&["FLOAT", "INTEGER"])));
    assert!(!is_number_property(&prop(&["INTEGER", "STRING"])));
    assert!(!is_number_property(&prop(&["STRING NOT NULL"])));
    assert!(!is_number_property(&prop(&[])));
}

#[test]
fn nodes_without_the_property_count_as_other() {
    // Groups: City nodes without `country`, and one with it null.
    let mut prefs = DatabasePreferences::default();
    prefs.label_colours.assign("City", slot(3));
    prefs
        .graph_style
        .set_colour_by("City", Some("country".into()));
    let values = vec![
        Value::Node(node(1, "City", &[("country", text("PT"))])),
        Value::Node(node(2, "City", &[("country", text("KE"))])),
        Value::Node(node(3, "City", &[])),
        Value::Node(node(4, "City", &[("name", text("Nowhere"))])),
        Value::Node(node(5, "City", &[("country", Value::Null)])),
    ];
    let shown = result_graph(&rows_of(values), Some(&prefs));
    let Legend::Groups { groups, other, .. } = &shown.legend else {
        panic!("{:?}", shown.legend);
    };
    assert_eq!(groups.len(), 2);
    assert_eq!(*other, 3, "no property, or null, is Other");
    assert_eq!(shown.legend.len(), 3, "two groups and Other");
    for id in ["3", "4", "5"] {
        assert_eq!(shown.model.node(id).unwrap().slot, LABEL_SLOTS, "{id}");
    }

    // Amounts: Person nodes with `age`, two without a number.
    let mut prefs = DatabasePreferences::default();
    prefs
        .graph_style
        .set_colour_by("Person", Some("age".into()));
    let values = vec![
        Value::Node(node(1, "Person", &[("age", Value::Integer(20))])),
        Value::Node(node(2, "Person", &[("age", Value::Integer(40))])),
        Value::Node(node(3, "Person", &[("age", Value::Integer(60))])),
        Value::Node(node(4, "Person", &[])),
        Value::Node(node(5, "Person", &[("age", Value::Null)])),
        Value::Node(node(6, "City", &[])),
    ];
    let shown = result_graph(&rows_of(values), Some(&prefs));
    let Legend::Amounts {
        steps,
        other,
        labels,
        ..
    } = &shown.legend
    else {
        panic!("{:?}", shown.legend);
    };
    assert_eq!(steps.len(), usize::from(AMOUNT_STEPS));
    assert_eq!(*other, 2, "only the label's own nodes without a number");
    // City has no saved slot: its chip is in the neutral.
    assert_eq!(
        labels,
        &[LegendChip {
            label: "City".into(),
            slot: LABEL_SLOTS,
            count: 1
        }]
    );
    assert_eq!(shown.legend.len(), 6, "four steps, Other and the City chip");
    for id in ["4", "5"] {
        let n = shown.model.node(id).unwrap();
        assert_eq!((n.slot, n.amount), (LABEL_SLOTS, None), "{id}");
    }

    // Every node has a number: no Other.
    let values = vec![
        Value::Node(node(1, "Person", &[("age", Value::Integer(20))])),
        Value::Node(node(2, "Person", &[("age", Value::Integer(40))])),
    ];
    let shown = result_graph(&rows_of(values), Some(&prefs));
    assert!(matches!(shown.legend, Legend::Amounts { other: 0, .. }));
    assert_eq!(shown.legend.len(), 4);
}

/// The three labels of the slot tests, in slots 0, 1 and 2.
fn three_labels() -> DatabasePreferences {
    let mut prefs = DatabasePreferences::default();
    prefs.label_colours.assign("Person", slot(0));
    prefs.label_colours.assign("Company", slot(1));
    prefs.label_colours.assign("City", slot(2));
    prefs
}

/// Two Person nodes with names, two Company nodes and one City node.
fn people_companies_and_a_city() -> ResultSet {
    rows_of(vec![
        Value::Node(node(
            1,
            "Person",
            &[("name", text("Ann")), ("age", Value::Integer(20))],
        )),
        Value::Node(node(
            2,
            "Person",
            &[("name", text("Bo")), ("age", Value::Integer(40))],
        )),
        Value::Node(node(3, "Company", &[])),
        Value::Node(node(4, "Company", &[])),
        Value::Node(node(5, "City", &[])),
    ])
}

#[test]
fn other_labels_keep_their_slots_while_one_is_coloured_by_a_property() {
    let mut prefs = three_labels();
    prefs
        .graph_style
        .set_colour_by("Person", Some("name".into()));
    let shown = result_graph(&people_companies_and_a_city(), Some(&prefs));
    let m = &shown.model;
    assert_eq!(m.node("3").unwrap().slot, 1, "Company keeps its slot");
    assert_eq!(m.node("4").unwrap().slot, 1, "Company keeps its slot");
    assert_eq!(m.node("5").unwrap().slot, 2, "City keeps its slot");
    // Person's groups take the slots no other label in view uses: Person's
    // own 0, then 3. Ann and Bo tie and go by text.
    assert_eq!(m.node("1").unwrap().slot, 0, "Ann");
    assert_eq!(m.node("2").unwrap().slot, 3, "Bo");
    let Legend::Groups {
        label,
        groups,
        other,
        labels,
        ..
    } = &shown.legend
    else {
        panic!("{:?}", shown.legend);
    };
    assert_eq!(label, "Person");
    assert_eq!(
        groups,
        &[
            GroupChip {
                value: "Ann".into(),
                slot: 0,
                count: 1
            },
            GroupChip {
                value: "Bo".into(),
                slot: 3,
                count: 1
            },
        ]
    );
    assert_eq!(*other, 0);
    // The legend's second part: the other labels with their counts, most
    // first; the coloured label is left out.
    assert_eq!(
        labels,
        &[
            LegendChip {
                label: "Company".into(),
                slot: 1,
                count: 2
            },
            LegendChip {
                label: "City".into(),
                slot: 2,
                count: 1
            },
        ]
    );
    assert_eq!(shown.legend.len(), 4, "two groups and two label chips");
}

#[test]
fn group_slots_prefer_slots_no_label_in_view_uses() {
    let in_view = BTreeMap::from([(1, 2), (2, 1)]);
    assert_eq!(group_slots(5, &in_view), [0, 3, 4, 5, 6]);
    assert_eq!(group_slots(2, &in_view), [0, 3]);
    assert_eq!(group_slots(0, &in_view), Vec::<u32>::new());
    // Nothing else in view: the slots in order.
    assert_eq!(group_slots(5, &BTreeMap::new()), [0, 1, 2, 3, 4]);
    // A slot counted with no nodes is free.
    assert_eq!(group_slots(1, &BTreeMap::from([(0, 0)])), [0]);
    // Never more than five groups.
    assert_eq!(group_slots(9, &BTreeMap::new()).len(), MAX_COLOUR_GROUPS);
}

#[test]
fn group_slots_fall_back_to_the_least_used_slots() {
    // Every slot but 3 is in view.
    let in_view = BTreeMap::from([(0, 9), (1, 4), (2, 1), (4, 1), (5, 7), (6, 4), (7, 2)]);
    assert_eq!(
        group_slots(5, &in_view),
        [3, 2, 4, 7, 1],
        "the free slot, then the fewest nodes, ties by slot"
    );
    // Every slot in view.
    let full: BTreeMap<u32, usize> = (0..LABEL_SLOTS).map(|s| (s, 10 - s as usize)).collect();
    assert_eq!(group_slots(3, &full), [7, 6, 5]);
}

#[test]
fn a_neutral_label_stays_neutral_while_another_is_coloured_by_a_property() {
    let mut prefs = three_labels();
    // City made neutral by hand.
    prefs.label_colours.clear("City");
    prefs.graph_style.label_mut("City").neutral = true;
    prefs
        .graph_style
        .set_colour_by("Person", Some("name".into()));
    let shown = result_graph(&people_companies_and_a_city(), Some(&prefs));
    assert_eq!(shown.model.node("5").unwrap().slot, LABEL_SLOTS);
    assert_eq!(shown.model.node("3").unwrap().slot, 1);
    // The neutral does not count as a slot in use: slot 2 is free again.
    assert_eq!(shown.model.node("1").unwrap().slot, 0, "Ann");
    assert_eq!(shown.model.node("2").unwrap().slot, 2, "Bo");
    let Legend::Groups { labels, .. } = &shown.legend else {
        panic!("{:?}", shown.legend);
    };
    assert!(
        labels
            .iter()
            .any(|c| c.label == "City" && c.slot == LABEL_SLOTS)
    );
}

#[test]
fn other_labels_keep_their_slots_on_the_amounts_scale() {
    let mut prefs = three_labels();
    prefs
        .graph_style
        .set_colour_by("Person", Some("age".into()));
    let shown = result_graph(&people_companies_and_a_city(), Some(&prefs));
    let m = &shown.model;
    assert_eq!(
        (m.node("3").unwrap().slot, m.node("3").unwrap().amount),
        (1, None)
    );
    assert_eq!(
        (m.node("5").unwrap().slot, m.node("5").unwrap().amount),
        (2, None)
    );
    assert_eq!(m.node("1").unwrap().amount, Some(1));
    assert_eq!(m.node("2").unwrap().amount, Some(AMOUNT_STEPS));
    let Legend::Amounts { labels, .. } = &shown.legend else {
        panic!("{:?}", shown.legend);
    };
    assert_eq!(
        labels
            .iter()
            .map(|c| (c.label.as_str(), c.slot, c.count))
            .collect::<Vec<_>>(),
        [("Company", 1, 2), ("City", 2, 1)],
        "the other labels, not Person"
    );
    assert_eq!(shown.legend.len(), 6, "four steps and two label chips");
}

fn composed_rows() -> ResultSet {
    rows_of(vec![
        Value::Node(node(1, "Task", &[("rt_status", text("agreed"))])),
        Value::Node(node(2, "Task", &[("rt_status", text("added"))])),
        Value::Node(node(3, "Person", &[("rt_status", text("contradicted"))])),
        Value::Node(node(4, "Person", &[("rt_status", text("added"))])),
    ])
}

#[test]
fn status_maps_to_three_distinct_slots_and_legend_counts_by_status() {
    let slots: BTreeSet<u32> = Status::ALL.iter().map(|s| s.slot()).collect();
    assert_eq!(slots.len(), 3);
    assert!(slots.iter().all(|slot| *slot < LABEL_SLOTS));

    let shown = graph_of(&composed_rows().graph(), None, Colouring::Status);
    let Legend::Status {
        statuses,
        unknown,
        labels,
    } = &shown.legend
    else {
        panic!("coloured by status");
    };
    let counts: Vec<(Status, usize)> = statuses.iter().map(|c| (c.status, c.count)).collect();
    assert_eq!(
        counts,
        [
            (Status::Agreed, 1),
            (Status::Added, 2),
            (Status::Contradicted, 1)
        ]
    );
    assert_eq!(*unknown, 0);
    let names: Vec<&str> = labels.iter().map(|c| c.label.as_str()).collect();
    assert_eq!(names, ["Person", "Task"], "a chip per label in view");
    let slot_of = |id: &str| shown.model.node(id).unwrap().slot;
    assert_eq!(slot_of("1"), Status::Agreed.slot());
    assert_eq!(slot_of("3"), Status::Contradicted.slot());
}

#[test]
fn an_unknown_or_missing_status_is_counted_as_unknown() {
    let rows = rows_of(vec![
        Value::Node(node(1, "Task", &[("rt_status", text("agreed"))])),
        Value::Node(node(2, "Task", &[("rt_status", text("disputed"))])),
        Value::Node(node(3, "Task", &[("rt_status", Value::Integer(1))])),
    ]);
    let shown = graph_of(&rows.graph(), None, Colouring::Status);
    let Legend::Status {
        statuses, unknown, ..
    } = &shown.legend
    else {
        panic!("coloured by status");
    };
    assert_eq!(*unknown, 2, "an unknown status is visible, not dropped");
    assert_eq!(statuses.iter().map(|c| c.count).sum::<usize>(), 1);
    assert_eq!(shown.legend.len(), 3 + 1 + 1, "statuses, unknown, Task");
    assert_eq!(shown.model.node("2").unwrap().slot, LABEL_SLOTS);
}

#[test]
fn a_result_with_only_names_from_a_composed_database_colours_by_status() {
    // `MATCH (n) RETURN n {.name}`-like nodes: no provenance property at
    // all. The decision comes from the catalog, not from the result.
    let mut composed = catalog(&[("Task", Some(1))]);
    composed.labels[0].properties.push(PropertyEntry {
        name: STATUS.to_owned(),
        types: Vec::new(),
        mandatory: None,
    });
    let names = |c: &Catalog| {
        crate::graph::provenance::is_composed(
            c.labels
                .iter()
                .flat_map(|l| l.properties.iter().map(|p| p.name.as_str()))
                .collect::<Vec<_>>(),
        )
    };
    let only_names = rows_of(vec![Value::Node(node(1, "Task", &[("name", text("a"))]))]);
    let colouring = Colouring::Auto.resolve(names(&composed));
    assert_eq!(colouring, Colouring::Status);
    let shown = graph_of(&only_names.graph(), None, colouring);
    assert!(matches!(shown.legend, Legend::Status { unknown: 1, .. }));

    let ordinary = catalog(&[("Task", Some(1))]);
    assert_eq!(Colouring::Auto.resolve(names(&ordinary)), Colouring::Labels);
    assert_eq!(Colouring::Labels.resolve(true), Colouring::Labels);
    assert_eq!(Colouring::Status.resolve(false), Colouring::Status);
}

#[test]
fn label_colours_can_replace_status_and_ordinary_graphs_start_with_them() {
    let shown = graph_of(&composed_rows().graph(), None, Colouring::Labels);
    assert!(matches!(shown.legend, Legend::Labels(_)));

    let ordinary = rows_of(vec![Value::Node(node(1, "Task", &[]))]);
    assert!(matches!(
        result_graph(&ordinary, None).legend,
        Legend::Labels(_)
    ));
}
