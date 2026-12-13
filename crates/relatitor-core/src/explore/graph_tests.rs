use std::collections::BTreeSet;

use super::*;
use crate::engine::RelateEngine;
use crate::result::QueryKind;
use crate::session::{Location, Session};

#[test]
fn the_cap_words_say_what_was_cut() {
    assert_eq!(
        cap_words(1_000, Some(3_965)).as_deref(),
        Some("1,000 of 3,965")
    );
    assert_eq!(cap_words(12, Some(12)), None);
    assert_eq!(cap_words(0, Some(0)), None);
    // A total not known says nothing.
    assert_eq!(cap_words(1_000, None), None);
}

#[test]
fn the_page_words_give_the_rows_shown_and_the_total() {
    assert_eq!(page_words(0, 1_000, Some(3_965)), "1–1,000 of 3,965");
    assert_eq!(page_words(3_000, 965, Some(3_965)), "3,001–3,965 of 3,965");
    assert_eq!(page_words(0, 12, None), "1–12");
    assert_eq!(page_words(0, 0, Some(0)), "No rows");
    assert_eq!(page_words(0, 0, None), "No rows");
    assert_eq!(
        page_words(4_000, 0, Some(3_965)),
        "No rows after 4,000 of 3,965"
    );
}

#[test]
fn paging_moves_a_page_at_a_time() {
    assert!(has_next_page(0, TABLE_PAGE, Some(3_965)));
    assert!(!has_next_page(3_000, 965, Some(3_965)));
    assert!(has_next_page(0, TABLE_PAGE, None));
    assert!(!has_next_page(0, 12, None));
    assert_eq!(previous_skip(2 * TABLE_PAGE), TABLE_PAGE);
    assert_eq!(previous_skip(10), 0);
}

#[test]
fn the_queries_come_from_the_filter_compiler() {
    let filter = Filter::label("Member");
    let graph = graph_query(&filter).unwrap();
    assert_eq!(
        graph.rows,
        compile(
            &filter,
            &Output::Nodes {
                limit: GRAPH_SAMPLE
            }
        )
        .unwrap()
    );
    assert_eq!(graph.count, compile(&filter, &Output::Count).ok());
    let table = table_query(&filter, 2_000).unwrap();
    assert_eq!(
        table.rows,
        compile(
            &filter,
            &Output::Page {
                skip: 2_000,
                limit: TABLE_PAGE
            }
        )
        .unwrap()
    );
    assert_ne!(table, table_query(&filter, 0).unwrap());
    assert_eq!(graph_query(&Filter::label("")), Err(FilterError::NoLabel));
}

#[test]
fn relationships_among_take_the_ids_as_a_parameter() {
    assert!(RELS_AMONG.contains("id(a) IN $ids AND id(b) IN $ids"));
    assert!(RELS_AMONG.ends_with("LIMIT $limit"));
    let session = Session::open_snapshot(&RelateEngine, &Location::Memory).unwrap();
    let nodes = session
        .run(
            "RETURN 1 AS x",
            Params::new(),
            RunOptions::background(session.safe_mode()),
        )
        .wait()
        .unwrap();
    // No node cell, no id.
    let params = rels_among_params(&nodes, 7);
    assert_eq!(params.get("ids"), Some(&Value::List(Vec::new())));
    assert_eq!(params.get("limit"), Some(&Value::Integer(7)));
    assert_eq!(params.len(), 2);
}

/// A store in a temporary folder: 30 `Thing` nodes in a chain of `NEXT`, and
/// one `Other` node every `Thing` points to by `TO`.
fn chain_store(dir: &std::path::Path) -> Session {
    let path = dir.join("chain.rl");
    let writer = Session::create_writer(&RelateEngine, &path, false).unwrap();
    writer
        .run_in_transaction(
            vec![
                (
                    "UNWIND range(0, 29) AS i CREATE (:Thing {i: i, name: 'thing ' + toString(i)})"
                        .to_owned(),
                    Params::new(),
                ),
                ("CREATE (:Other {name: 'other'})".to_owned(), Params::new()),
                (
                    "MATCH (a:Thing), (b:Thing) WHERE b.i = a.i + 1 CREATE (a)-[:NEXT]->(b)"
                        .to_owned(),
                    Params::new(),
                ),
                (
                    "MATCH (a:Thing), (o:Other) CREATE (a)-[:TO]->(o)".to_owned(),
                    Params::new(),
                ),
            ],
            RunOptions::unguarded(),
        )
        .wait()
        .unwrap();
    drop(writer);
    let session = Session::open_snapshot(&RelateEngine, &Location::path(&path)).unwrap();
    assert!(session.safe_mode(), "the snapshot opens with safe mode on");
    session
}

fn node_ids(rows: &ResultSet) -> Vec<i64> {
    rows.rows
        .iter()
        .flatten()
        .filter_map(|v| match v {
            Value::Node(n) => Some(n.id),
            _ => None,
        })
        .collect()
}

#[test]
fn a_sample_holds_its_nodes_and_only_the_relationships_among_them() {
    let dir = tempfile::tempdir().unwrap();
    let session = chain_store(dir.path());
    let options = RunOptions::background(session.safe_mode());
    // The whole label: 30 nodes and the 29 NEXT among them; no TO, whose
    // other end is not in the sample.
    let sample = sample_graph(
        &session,
        graph_query(&Filter::label("Thing")).unwrap(),
        options,
    )
    .wait()
    .unwrap();
    assert_eq!(sample.shown(), 30);
    assert_eq!(sample.total, Some(30));
    assert_eq!(sample.relationships.rows.len(), 29);
    assert_eq!(sample.nodes.query_kind, QueryKind::Read);
    assert_eq!(cap_words(sample.shown(), sample.total), None);

    // A smaller sample is bounded, and keeps only relationships whose two
    // ends it holds.
    let filter = Filter::label("Thing");
    let query = LensQuery {
        rows: compile(&filter, &Output::Nodes { limit: 10 }).unwrap(),
        count: compile(&filter, &Output::Count).ok(),
        include: None,
    };
    let sample = sample_graph(&session, query, options).wait().unwrap();
    assert_eq!(sample.shown(), 10);
    assert_eq!(sample.total, Some(30));
    assert_eq!(
        cap_words(sample.shown(), sample.total).as_deref(),
        Some("10 of 30")
    );
    let ids: BTreeSet<i64> = node_ids(&sample.nodes).into_iter().collect();
    let graph = sample.relationships.graph();
    assert!(!graph.relationships.is_empty());
    for rel in &graph.relationships {
        assert_eq!(rel.rel_type, "NEXT");
        assert!(
            ids.contains(&rel.start) && ids.contains(&rel.end),
            "{rel:?}"
        );
    }
}

#[test]
fn pages_do_not_overlap_and_the_total_is_right() {
    let dir = tempfile::tempdir().unwrap();
    let session = chain_store(dir.path());
    let options = RunOptions::background(session.safe_mode());
    let filter = Filter::label("Thing");
    // Pages of 12 through the compiler's Page output, as the lens pages.
    let page = |skip: usize| {
        let query = LensQuery {
            rows: compile(&filter, &Output::Page { skip, limit: 12 }).unwrap(),
            count: compile(&filter, &Output::Count).ok(),
            include: None,
        };
        table_page(&session, query, options).wait().unwrap()
    };
    let mut seen = Vec::new();
    for skip in [0, 12, 24] {
        let rows = page(skip);
        assert_eq!(rows.total, Some(30));
        assert_eq!(rows.rows.query_kind, QueryKind::Read);
        seen.extend(node_ids(&rows.rows));
    }
    let unique: BTreeSet<i64> = seen.iter().copied().collect();
    assert_eq!(seen.len(), 30, "12 + 12 + 6 rows");
    assert_eq!(unique.len(), 30, "no row is on two pages");
    let mut sorted = seen.clone();
    sorted.sort_unstable();
    assert_eq!(seen, sorted, "in id order");
    assert!(page(30).rows.rows.is_empty());

    // The lens's own query: one page holds every node of a small label.
    let rows = table_page(&session, table_query(&filter, 0).unwrap(), options)
        .wait()
        .unwrap();
    assert_eq!(rows.rows.rows.len(), 30);
    assert_eq!(
        page_words(0, rows.rows.rows.len(), rows.total),
        "1–30 of 30"
    );
}

#[test]
fn a_filter_narrows_the_count_too() {
    let dir = tempfile::tempdir().unwrap();
    let session = chain_store(dir.path());
    let mut filter = Filter::label("Thing");
    filter.text = Some(crate::explore::filter::TextMatch {
        text: "thing 2".into(),
        property: Some("name".into()),
        index: None,
    });
    let rows = table_page(
        &session,
        table_query(&filter, 0).unwrap(),
        RunOptions::background(session.safe_mode()),
    )
    .wait()
    .unwrap();
    // "thing 2" and "thing 20" to "thing 29".
    assert_eq!(rows.rows.rows.len(), 11);
    assert_eq!(rows.total, Some(11));
}

#[test]
fn a_page_shows_as_a_node_and_a_typed_column_per_property() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mixed.rl");
    let writer = Session::create_writer(&RelateEngine, &path, false).unwrap();
    writer
        .run_in_transaction(
            vec![(
                "CREATE (:P {name: 'a', age: 1, born: date('2020-01-02')}), \
                 (:P {name: 'b', age: 'two'}), (:P {name: 'c'})"
                    .to_owned(),
                Params::new(),
            )],
            RunOptions::unguarded(),
        )
        .wait()
        .unwrap();
    drop(writer);
    let session = Session::open_snapshot(&RelateEngine, &Location::path(&path)).unwrap();
    let page = table_page(
        &session,
        table_query(&Filter::label("P"), 0).unwrap(),
        RunOptions::background(session.safe_mode()),
    )
    .wait()
    .unwrap();
    let table = node_table(&page.rows);
    let columns: Vec<(&str, &str)> = table
        .columns
        .iter()
        .map(|c| (c.name.as_str(), c.column_type.as_str()))
        .collect();
    assert_eq!(
        columns,
        [
            ("n", "NODE"),
            ("age", "ANY"),
            ("born", "DATE"),
            ("name", "STRING")
        ]
    );
    assert_eq!(table.rows.len(), 3);
    assert_eq!(table.kept_rows, 3);
    assert!(!table.truncated);
    assert!(matches!(table.rows[0][0], Value::Node(_)));
    assert_eq!(table.rows[0][3], Value::String("a".into()));
    assert_eq!(
        table.rows[2][1],
        Value::Null,
        "a property a node lacks is null"
    );
}

/// Reads the sample of `query` as `sample_graph` does, and every statement
/// the job sent.
fn sample_and_log(
    session: &Session,
    query: LensQuery,
) -> (GraphSample, Vec<crate::explore::Statement>) {
    let options = RunOptions::background(session.safe_mode());
    session
        .submit(move |engine, cancel| {
            let mut runner = crate::explore::Runner::new(engine, &options, cancel);
            let sample = read_sample(&mut runner, &query)?;
            Ok((sample, runner.into_log()))
        })
        .wait()
        .unwrap()
}

/// The id of the `Thing` whose `i` is `i`, read with a parameter.
fn thing_id(session: &Session, i: i64) -> i64 {
    let mut params = Params::new();
    params.insert("i".into(), Value::Integer(i));
    let rows = session
        .run(
            "MATCH (n:Thing) WHERE n.i = $i RETURN n LIMIT 1",
            params,
            RunOptions::background(session.safe_mode()),
        )
        .wait()
        .unwrap();
    node_ids(&rows)[0]
}

#[test]
fn the_node_by_id_statement_takes_the_id_as_a_parameter() {
    assert!(NODE_BY_ID.contains("id(n) = $id"));
    assert!(NODE_BY_ID.ends_with("LIMIT 1"));
    let compiled = node_by_id(9_007_199_254_740_993);
    assert_eq!(compiled.statement, NODE_BY_ID);
    assert!(!compiled.statement.contains("9007199254740993"));
    assert_eq!(
        compiled.params.get("id"),
        Some(&Value::Integer(9_007_199_254_740_993))
    );
    assert_eq!(compiled.params.len(), 1);
    assert_eq!(compiled.second_step, None);

    // With no node to include, the query is the Graph lens's own.
    let filter = Filter::label("Thing");
    assert_eq!(
        graph_query_with(&filter, None).unwrap(),
        graph_query(&filter).unwrap()
    );
    assert_eq!(graph_query(&filter).unwrap().include, None);
    assert_eq!(table_query(&filter, 0).unwrap().include, None);
    let with = graph_query_with(&filter, Some(7)).unwrap();
    assert_eq!(with.include, Some(node_by_id(7)));
    assert_eq!(with.rows, graph_query(&filter).unwrap().rows);
    assert_ne!(with, graph_query(&filter).unwrap());
    assert_eq!(
        graph_query_with(&Filter::label(""), Some(7)),
        Err(FilterError::NoLabel)
    );
}

#[test]
fn a_node_outside_the_sample_is_read_by_its_id_and_added() {
    let dir = tempfile::tempdir().unwrap();
    let session = chain_store(dir.path());
    let filter = Filter::label("Thing");
    let small = |include: Option<i64>| LensQuery {
        rows: compile(&filter, &Output::Nodes { limit: 10 }).unwrap(),
        count: compile(&filter, &Output::Count).ok(),
        include: include.map(node_by_id),
    };

    // With no include, nothing changes: three statements, no NODE_BY_ID.
    let (plain, log) = sample_and_log(&session, small(None));
    assert_eq!(plain.shown(), 10);
    assert!(!plain.added);
    assert_eq!(log.len(), 3);
    assert!(log.iter().all(|s| s.text != NODE_BY_ID));
    let sampled: BTreeSet<i64> = node_ids(&plain.nodes).into_iter().collect();

    // A node outside the sample: read by its id, a parameter, and added.
    let outside = (0..30)
        .map(|i| thing_id(&session, i))
        .find(|id| !sampled.contains(id))
        .expect("a Thing outside a sample of 10");
    let (sample, log) = sample_and_log(&session, small(Some(outside)));
    assert!(sample.added);
    assert_eq!(sample.shown(), 11);
    assert_eq!(sample.sampled(), 10);
    assert_eq!(sample.total, Some(30));
    assert!(node_ids(&sample.nodes).contains(&outside));
    let by_id: Vec<_> = log.iter().filter(|s| s.text == NODE_BY_ID).collect();
    assert_eq!(by_id.len(), 1);
    assert_eq!(by_id[0].params.get("id"), Some(&Value::Integer(outside)));
    assert_eq!(by_id[0].params.len(), 1);
    // The relationships are read among every node, the added one too.
    let rels = &log.iter().find(|s| s.text == RELS_AMONG).unwrap().params;
    match rels.get("ids") {
        Some(Value::List(ids)) => assert!(ids.contains(&Value::Integer(outside))),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        include_words(sample.sampled(), sample.total, sample.added).as_deref(),
        Some("10 of 30 nodes and the node you chose")
    );

    // A node the sample holds: no NODE_BY_ID, nothing added.
    let inside = *sampled.iter().next().unwrap();
    let (sample, log) = sample_and_log(&session, small(Some(inside)));
    assert!(!sample.added);
    assert_eq!(sample.shown(), 10);
    assert!(log.iter().all(|s| s.text != NODE_BY_ID));

    // A node that is not there: asked for, nothing added.
    let (sample, log) = sample_and_log(&session, small(Some(i64::MAX)));
    assert!(!sample.added);
    assert_eq!(sample.shown(), 10);
    assert_eq!(log.iter().filter(|s| s.text == NODE_BY_ID).count(), 1);

    // The job sample_graph runs reads the same.
    let sample = sample_graph(
        &session,
        small(Some(outside)),
        RunOptions::background(session.safe_mode()),
    )
    .wait()
    .unwrap();
    assert!(sample.added);
    assert_eq!(sample.nodes.query_kind, QueryKind::Read);
}

#[test]
fn the_include_words_say_a_node_was_added() {
    assert_eq!(
        include_words(1_000, Some(3_965), false).as_deref(),
        Some("1,000 of 3,965 nodes")
    );
    assert_eq!(include_words(12, Some(12), false), None);
    assert_eq!(include_words(12, None, false), None);
    assert_eq!(
        include_words(1_000, Some(3_965), true).as_deref(),
        Some("1,000 of 3,965 nodes and the node you chose")
    );
    assert_eq!(
        include_words(12, Some(12), true).as_deref(),
        Some("all 12 nodes and the node you chose")
    );
    // Never framed as protection (ADR-0048).
    let words = include_words(12, Some(12), true).unwrap();
    for word in ["protect", "safe", "limit"] {
        assert!(!words.contains(word), "{word}");
    }
}
