use super::*;
use crate::catalog::{CatalogSource, IndexEntry, PropertyEntry};

fn property(name: &str, ty: &str) -> PropertyEntry {
    PropertyEntry {
        name: name.into(),
        types: vec![ty.into()],
        mandatory: None,
    }
}

fn label(name: &str, count: u64, properties: Vec<PropertyEntry>) -> LabelEntry {
    LabelEntry {
        name: name.into(),
        count: Count::Known(count),
        properties,
    }
}

fn catalog(labels: Vec<LabelEntry>, indexes: Vec<IndexEntry>) -> Catalog {
    Catalog {
        source: CatalogSource::Open,
        nodes: Count::Known(0),
        relationships: Count::Known(0),
        labels,
        relationship_types: Vec::new(),
        indexes,
        constraints: Vec::new(),
    }
}

fn fulltext(name: &str, labels: &[&str], properties: &[&str]) -> IndexEntry {
    IndexEntry {
        name: name.into(),
        kind: IndexKind::Fulltext,
        entity: EntityKind::Node,
        labels_or_types: labels.iter().map(|l| (*l).to_owned()).collect(),
        properties: properties.iter().map(|p| (*p).to_owned()).collect(),
    }
}

fn node(id: i64, labels: &[&str], props: &[(&str, &str)]) -> Node {
    Node {
        id,
        labels: labels.iter().map(|l| (*l).to_owned()).collect(),
        properties: props
            .iter()
            .map(|(k, v)| ((*k).to_owned(), Value::String((*v).to_owned())))
            .collect(),
    }
}

fn hit_of(label: &str, score: Option<f64>) -> NodeHit {
    NodeHit {
        node: node(0, &[label], &[]),
        label: label.into(),
        caption: String::new(),
        score,
        snippet: String::new(),
        property: String::new(),
        index: None,
    }
}

#[test]
fn a_short_text_is_shown_whole() {
    assert_eq!(snippet("Lisbon", "lis", 20), "Lisbon");
    assert_eq!(snippet("two\n  lines", "x", 20), "two lines");
}

#[test]
fn a_snippet_at_the_start_has_no_leading_ellipsis() {
    let text = "oceans are wide and the rest of this sentence goes on for a while";
    let s = snippet(text, "oceans", 20);
    assert!(s.starts_with("oceans"), "{s}");
    assert!(s.ends_with('…'), "{s}");
    assert_eq!(s.chars().count(), 21);
}

#[test]
fn a_snippet_in_the_middle_has_both_ellipses() {
    let text = "a long beginning that says little, then the word oceans, then a long end that says little too";
    let s = snippet(text, "OCEANS", 24);
    assert!(s.starts_with('…') && s.ends_with('…'), "{s}");
    assert!(s.contains("oceans"), "{s}");
}

#[test]
fn a_snippet_at_the_end_has_no_trailing_ellipsis() {
    let text = "a long beginning that says little and then at the very end: oceans";
    let s = snippet(text, "oceans", 20);
    assert!(s.starts_with('…'), "{s}");
    assert!(s.ends_with("oceans"), "{s}");
}

#[test]
fn a_snippet_cuts_between_characters() {
    let text = "ééééééééééééééééééééé Ünïcödé wörd ééééééééééééééééééééééééé";
    let s = snippet(text, "wörd", 12);
    assert!(s.contains("wörd"), "{s}");
    let s = snippet(
        "日本語のテキストの中に検索語があります。とても長い文章です。",
        "検索",
        6,
    );
    assert!(s.contains("検索"), "{s}");
}

#[test]
fn a_snippet_without_a_match_is_the_start() {
    let s = snippet("nothing here matches the query at all, really", "zebra", 10);
    assert_eq!(s, "nothing he…");
}

#[test]
fn a_prefix_word_matches_its_start() {
    let s = snippet("first a lot of text, then oceans, then more", "ocea*", 12);
    assert!(s.contains("ocea"), "{s}");
}

#[test]
fn every_special_character_is_escaped() {
    assert_eq!(escape_fulltext("a+b"), "a\\+b");
    assert_eq!(escape_fulltext("(x)"), "\\(x\\)");
    assert_eq!(escape_fulltext("\\"), "\\\\");
    assert_eq!(escape_fulltext("x:y*?"), "x\\:y\\*\\?");
    for c in FULLTEXT_SPECIAL {
        let escaped = escape_fulltext(&c.to_string());
        assert_eq!(escaped, format!("\\{c}"));
    }
    // Operators become words.
    assert_eq!(escape_fulltext("AND"), "and");
    assert_eq!(escape_fulltext("Not"), "not");
}

#[test]
fn the_query_adds_a_prefix_on_the_last_word() {
    assert_eq!(fulltext_query("ocea"), "ocea ocea*");
    assert_eq!(fulltext_query("  red OCEA "), "red ocea ocea*");
    assert_eq!(fulltext_query("a("), "a\\( a\\(*");
    assert_eq!(fulltext_query("   "), "");
    // A lone `*` would match every node; escaped it matches none.
    assert_eq!(fulltext_query("*"), "\\* \\**");
}

#[test]
fn the_plan_searches_every_fulltext_index_on_nodes() {
    let mut rel = fulltext("rel_text", &["KNOWS"], &["note"]);
    rel.entity = EntityKind::Relationship;
    let c = catalog(
        vec![label("Item", 20, vec![property("name", "STRING")])],
        vec![
            fulltext("item_text", &["Item"], &["text"]),
            rel,
            fulltext("doc_text", &["Doc", "Page"], &["title", "body"]),
        ],
    );
    assert_eq!(
        plan(&c, None),
        SearchPlan::Fulltext(vec![
            IndexSearch {
                index: "item_text".into(),
                labels: vec!["Item".into()],
                properties: vec!["text".into()],
            },
            IndexSearch {
                index: "doc_text".into(),
                labels: vec!["Doc".into(), "Page".into()],
                properties: vec!["title".into(), "body".into()],
            },
        ])
    );
}

#[test]
fn without_an_index_the_plan_scans_name_like_properties_of_the_largest_labels() {
    let c = catalog(
        vec![
            label("City", 10, vec![property("name", "STRING NOT NULL")]),
            label("Company", 10, vec![property("title", "STRING")]),
            label(
                "Person",
                30,
                vec![property("name", "STRING"), property("age", "INTEGER")],
            ),
            label("Reading", 500, vec![property("value", "FLOAT")]),
            // `name` holds numbers here: not name-like.
            label("Code", 90, vec![property("name", "INTEGER")]),
        ],
        Vec::new(),
    );
    assert_eq!(
        plan(&c, None),
        SearchPlan::Contains(vec![
            LabelScan {
                label: "Person".into(),
                property: "name".into(),
            },
            LabelScan {
                label: "City".into(),
                property: "name".into(),
            },
            LabelScan {
                label: "Company".into(),
                property: "title".into(),
            },
        ])
    );
}

#[test]
fn the_chosen_caption_wins_over_the_name_like_list() {
    let c = catalog(
        vec![label(
            "Person",
            30,
            vec![property("name", "STRING"), property("nickname", "STRING")],
        )],
        Vec::new(),
    );
    let mut prefs = DatabasePreferences::default();
    prefs.graph_style.label_mut("Person").caption = Some("nickname".into());
    assert_eq!(
        plan(&c, Some(&prefs)),
        SearchPlan::Contains(vec![LabelScan {
            label: "Person".into(),
            property: "nickname".into(),
        }])
    );
    // A caption the label does not have is passed over.
    prefs.graph_style.label_mut("Person").caption = Some("gone".into());
    assert_eq!(
        plan(&c, Some(&prefs)),
        SearchPlan::Contains(vec![LabelScan {
            label: "Person".into(),
            property: "name".into(),
        }])
    );
}

#[test]
fn the_fallback_scans_at_most_its_cap_of_labels() {
    let labels = (0..FALLBACK_LABELS + 5)
        .map(|n| {
            label(
                &format!("L{n:02}"),
                n as u64,
                vec![property("name", "STRING")],
            )
        })
        .collect();
    let SearchPlan::Contains(scans) = plan(&catalog(labels, Vec::new()), None) else {
        panic!("a fallback");
    };
    assert_eq!(scans.len(), FALLBACK_LABELS);
    assert_eq!(scans[0].label, format!("L{:02}", FALLBACK_LABELS + 4));
}

#[test]
fn nothing_to_search_plans_nothing() {
    let c = catalog(
        vec![label("Reading", 5, vec![property("value", "FLOAT")])],
        Vec::new(),
    );
    assert_eq!(plan(&c, None), SearchPlan::Nothing);
    assert!(statements(&SearchPlan::Nothing, "anything").is_empty());
}

#[test]
fn statements_carry_the_text_only_as_a_parameter() {
    let typed = "Zebra'}) DETACH DELETE n //";
    let fulltext_plan = SearchPlan::Fulltext(vec![IndexSearch {
        index: "item_text".into(),
        labels: vec!["Item".into()],
        properties: vec!["text".into()],
    }]);
    let scan_plan = SearchPlan::Contains(vec![
        LabelScan {
            label: "Person".into(),
            property: "name".into(),
        },
        LabelScan {
            label: "City".into(),
            property: "name".into(),
        },
    ]);
    for plan in [&fulltext_plan, &scan_plan] {
        let statements = statements(plan, typed);
        assert!(!statements.is_empty());
        for s in &statements {
            assert!(!s.statement.contains("Zebra"), "{}", s.statement);
            assert!(!s.statement.contains("DELETE"), "{}", s.statement);
            assert!(s.statement.contains("LIMIT $limit"), "{}", s.statement);
            assert!(
                s.params
                    .values()
                    .any(|v| matches!(v, Value::String(t) if t.to_lowercase().contains("zebra"))),
                "the text is a parameter"
            );
        }
    }
    let fulltext = statements(&fulltext_plan, typed);
    assert_eq!(fulltext[0].statement, FULLTEXT_SEARCH);
    assert_eq!(fulltext[0].limit, HITS_PER_INDEX);
    let scans = statements(&scan_plan, typed);
    assert_eq!(scans.len(), 2);
    assert!(
        scans[0].statement.starts_with("MATCH (n:"),
        "{}",
        scans[0].statement
    );
    assert!(scans[0].statement.contains("Person"));
    assert!(scans[0].statement.contains("CONTAINS"));
    assert_eq!(scans[0].limit, FALLBACK_HITS);
    // The same statement Show Cypher would show for the text filter.
    let compiled = compile(
        &Filter {
            text: Some(contains_match(typed, "name")),
            ..Filter::label("Person")
        },
        &Output::Nodes {
            limit: FALLBACK_HITS,
        },
    )
    .unwrap();
    assert_eq!(scans[0].statement, compiled.statement);
    assert_eq!(scans[0].params, compiled.params);
}

#[test]
fn blank_text_makes_no_statement() {
    let plan = SearchPlan::Contains(vec![LabelScan {
        label: "Person".into(),
        property: "name".into(),
    }]);
    assert!(statements(&plan, "   ").is_empty());
}

#[test]
fn labels_are_grouped_best_score_first() {
    let hits = vec![
        hit_of("Doc", Some(0.4)),
        hit_of("Item", Some(0.9)),
        hit_of("Doc", Some(0.5)),
        hit_of("Page", Some(0.9)),
    ];
    assert_eq!(
        group_by_label(&hits),
        vec![
            ("Item".to_owned(), vec![1]),
            ("Page".to_owned(), vec![3]),
            ("Doc".to_owned(), vec![0, 2]),
        ]
    );
}

#[test]
fn without_scores_labels_keep_the_order_found() {
    let hits = vec![
        hit_of("Person", None),
        hit_of("City", None),
        hit_of("Person", None),
    ];
    assert_eq!(
        group_by_label(&hits),
        vec![
            ("Person".to_owned(), vec![0, 2]),
            ("City".to_owned(), vec![1]),
        ]
    );
}

#[test]
fn a_hit_takes_the_covered_property_that_matches_and_a_caption() {
    let source = SearchSource::Index(IndexSearch {
        index: "doc_text".into(),
        labels: vec!["Doc".into()],
        properties: vec!["title".into(), "body".into()],
    });
    let n = node(
        7,
        &["Archive", "Doc"],
        &[("title", "Annual report"), ("body", "The oceans rose")],
    );
    let h = hit(n, Some(0.75), &source, "oceans", &HashMap::new());
    assert_eq!(h.label, "Doc");
    assert_eq!(h.property, "body");
    assert_eq!(h.snippet, "The oceans rose");
    assert_eq!(h.caption, "Annual report");
    assert_eq!(h.index.as_deref(), Some("doc_text"));
    assert_eq!(h.element_id(), "7");

    // A chosen caption wins; with none and no caption key, the id.
    let captions = HashMap::from([("Doc".to_owned(), "body".to_owned())]);
    let n = node(8, &["Doc"], &[("body", "Text")]);
    assert_eq!(
        hit(n.clone(), None, &source, "x", &captions).caption,
        "Text"
    );
    let bare = node(9, &["Doc"], &[]);
    assert_eq!(hit(bare, None, &source, "x", &HashMap::new()).caption, "#9");
}

#[test]
fn scores_show_three_decimals() {
    assert_eq!(score_text(0.52832), "0.528");
    assert_eq!(score_text(1.0), "1.000");
}

#[test]
fn a_pinned_match_is_the_search_itself() {
    let pinned = index_match("Ocea", "item_text");
    assert_eq!(pinned.text, "ocea ocea*");
    assert_eq!(pinned.index.as_deref(), Some("item_text"));
    assert_eq!(pinned.property, None);
    let pinned = contains_match(" Lis ", "name");
    assert_eq!(pinned.text, "Lis");
    assert_eq!(pinned.property.as_deref(), Some("name"));
}
