use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::*;
use crate::query::QueryOutput;
use crate::result::{
    Category, Column, ColumnType, Notification, Operator, Plan, QueryKind, ResultSet, Severity,
    Timings, Value as Cell,
};
use crate::session::Explained;

fn texts(doc: &JsonDoc) -> Vec<String> {
    (0..doc.line_count())
        .map(|ix| {
            let line = doc.line(ix);
            format!("{}{}", "  ".repeat(line.depth), line.text())
        })
        .collect()
}

fn sample() -> Value {
    // Keys in name order, so that the order is the same whether or not
    // serde_json keeps insertion order (its `preserve_order` feature).
    json!({
        "empty": [],
        "inner": {"x": 1, "y": [true, null], "z": {}},
        "name": "Ada",
        "tags": ["a", "b", "c"]
    })
}

#[test]
fn every_line_of_a_nested_value_is_counted_and_formatted() {
    let doc = JsonDoc::new(sample());
    assert_eq!(
        texts(&doc),
        [
            "{",
            "  \"empty\": [],",
            "  \"inner\": {",
            "    \"x\": 1,",
            "    \"y\": [",
            "      true,",
            "      null",
            "    ],",
            "    \"z\": {}",
            "  },",
            "  \"name\": \"Ada\",",
            "  \"tags\": [",
            "    \"a\",",
            "    \"b\",",
            "    \"c\"",
            "  ]",
            "}",
        ]
    );
    assert_eq!(doc.line_count(), 17);
    assert_eq!(doc.source_count(), 17);
    assert_eq!(doc.line(0).fold, Some(Fold::Open));
    assert_eq!(doc.line(1).fold, None, "an empty array does not fold");
    assert_eq!(doc.line(10).kind, LineKind::String);
    assert_eq!(doc.line(3).kind, LineKind::Number);
    assert_eq!(doc.line(5).kind, LineKind::Literal);

    assert_eq!(JsonDoc::new(json!(7)).line_count(), 1);
    assert_eq!(texts(&JsonDoc::new(json!([]))), ["[]"]);
}

#[test]
fn folding_hides_the_children_and_shows_a_summary() {
    let mut doc = JsonDoc::new(sample());
    // `"inner": {` is visible line 2.
    assert!(doc.toggle_fold(2));
    assert_eq!(doc.line_count(), 17 - 7);
    let line = doc.line(2);
    assert_eq!(line.text(), "\"inner\": {… 3 keys},");
    assert_eq!(line.fold, Some(Fold::Folded));
    assert_eq!(line.kind, LineKind::Summary);
    assert_eq!(doc.line(3).text(), "\"name\": \"Ada\",");
    assert_eq!(doc.line(3).source, 10);

    // Fold the tags too: two ranges.
    assert!(doc.toggle_fold(4));
    assert_eq!(doc.line(4).text(), "\"tags\": [… 3 items]");
    assert_eq!(doc.line_count(), 6);
    assert_eq!(doc.line(5).text(), "}");
    assert_eq!(doc.line(5).source, 16);

    // Lines that open nothing do not fold.
    assert!(!doc.toggle_fold(3));
    assert!(!doc.toggle_fold(1));
    assert!(!doc.toggle_fold(99));

    // Unfolding brings the lines back.
    assert!(doc.toggle_fold(2));
    assert!(doc.toggle_fold(11));
    assert_eq!(doc.line_count(), 17);

    // A fold inside a folded one stays folded when the outer one opens.
    assert!(doc.toggle_fold(4)); // "y": [
    assert!(doc.toggle_fold(2)); // "inner": {
    assert_eq!(doc.line_count(), 10);
    assert!(doc.toggle_fold(2));
    assert_eq!(doc.line_count(), 17 - 3);
    assert_eq!(doc.line(4).text(), "\"y\": [… 2 items],");

    let one = JsonDoc::new(json!({"a": [1], "b": {"c": 1}}));
    let mut one = one;
    one.fold_all();
    assert_eq!(
        texts(&one),
        ["{", "  \"a\": [… 1 item],", "  \"b\": {… 1 key}", "}"]
    );
}

#[test]
fn source_and_visible_lines_map_both_ways() {
    let mut doc = JsonDoc::new(sample());
    doc.toggle_fold(2); // inner: sources 3..=9 hidden
    doc.toggle_fold(4); // tags: sources 12..=15 hidden
    for visible in 0..doc.line_count() {
        let source = doc.source_of(visible);
        assert_eq!(doc.visible_of(source), Some(visible), "{visible}");
    }
    assert_eq!(doc.visible_of(5), None);
    assert_eq!(doc.visible_of(13), None);
    assert_eq!(doc.visible_of(16), Some(5));
}

#[test]
fn fold_all_and_unfold_all() {
    let mut doc = JsonDoc::new(sample());
    doc.fold_all();
    assert_eq!(
        texts(&doc),
        [
            "{",
            "  \"empty\": [],",
            "  \"inner\": {… 3 keys},",
            "  \"name\": \"Ada\",",
            "  \"tags\": [… 3 items]",
            "}",
        ]
    );
    doc.unfold_all();
    assert_eq!(doc.line_count(), 17);
}

#[test]
fn find_matches_keys_and_values_ignoring_case() {
    let doc = JsonDoc::new(sample());
    assert_eq!(doc.find("ADA"), [10]);
    assert_eq!(doc.find("inner"), [2]);
    assert_eq!(doc.find("NULL"), [6]);
    assert_eq!(doc.find("1"), [3]);
    assert_eq!(doc.find("b"), [13]);
    assert!(doc.find("").is_empty());
    assert!(doc.find("{").is_empty(), "brackets are not searched");
    // Not only ASCII.
    let doc = JsonDoc::new(json!({"städte": ["ÜBER"]}));
    assert_eq!(doc.find("STÄD"), [1]);
    assert_eq!(doc.find("über"), [2]);
}

#[test]
fn reveal_unfolds_what_hides_a_line() {
    let mut doc = JsonDoc::new(sample());
    doc.fold_all();
    doc.toggle_fold(0); // the whole value folded too
    assert_eq!(doc.line_count(), 1);
    let source = doc.find("true")[0];
    assert_eq!(source, 5);
    let visible = doc.reveal(source);
    assert_eq!(doc.line(visible).source, source);
    assert_eq!(doc.line(visible).text(), "true,");
    // The tags were not in the way and stay folded.
    assert!(doc.visible_of(13).is_none());
    // A line already showing is where it was.
    assert_eq!(doc.reveal(0), 0);
}

#[test]
fn the_pretty_text_reads_back_as_the_same_value() {
    for value in [
        sample(),
        json!(null),
        json!("a \"quoted\"\nline"),
        json!([1.5, -2, 1e300, {"k\u{1}": [[], {}]}]),
    ] {
        let doc = JsonDoc::new(value.clone());
        let text = doc.to_pretty_string();
        assert_eq!(text, serde_json::to_string_pretty(&value).unwrap());
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), value);
        assert!(!text.contains('\r'));
    }
}

#[test]
fn a_long_value_is_cut_when_drawn_but_not_when_copied() {
    let long = "x".repeat(MAX_LINE_CHARS * 3);
    let doc = JsonDoc::new(json!([long]));
    let line = doc.line(1);
    assert!(line.value.ends_with('…'));
    assert!(line.value.chars().count() <= MAX_LINE_CHARS + 1);
    assert!(doc.to_pretty_string().contains(&long));
}

fn rows(n: usize) -> ResultSet {
    ResultSet {
        columns: vec![
            Column {
                name: "i".into(),
                column_type: ColumnType::from_name("INTEGER"),
            },
            Column {
                name: "t".into(),
                column_type: ColumnType::from_name("STRING"),
            },
            Column {
                name: "f".into(),
                column_type: ColumnType::from_name("FLOAT"),
            },
            Column {
                name: "b".into(),
                column_type: ColumnType::from_name("BOOLEAN"),
            },
        ],
        rows: (0..n)
            .map(|i| {
                vec![
                    Cell::Integer(i as i64),
                    Cell::String(format!(
                        "row {i} of a long enough text to make the result about five megabytes"
                    )),
                    Cell::Float(i as f64 / 3.0),
                    Cell::Boolean(i % 2 == 0),
                ]
            })
            .collect(),
        truncated: false,
        kept_rows: n as u64,
        total_rows: n as u64,
        query_kind: QueryKind::Read,
        timings: Timings::default(),
        plan: None,
        notifications: Vec::new(),
    }
}

#[test]
fn the_envelope_of_rows_is_the_result_set_json() {
    let set = rows(3);
    let value = envelope(&QueryOutput::Rows(set.clone()));
    assert_eq!(value, set.to_json());
    for key in [
        "columns",
        "rows",
        "truncated",
        "keptRows",
        "totalRows",
        "timings",
        "notifications",
    ] {
        assert!(value.get(key).is_some(), "{key}");
    }
}

#[test]
fn the_envelope_of_an_explain_has_the_plan_and_notifications() {
    let explained = Explained {
        plan: Plan {
            statement: "MATCH (n:Nope) RETURN n".into(),
            root: Operator {
                id: 0,
                name: "ProduceResults".into(),
                details: "n".into(),
                identifiers: vec!["n".into()],
                estimated_rows: Some(1),
                actual_rows: None,
                db_hits: None,
                time_ns: None,
                children: Vec::new(),
            },
        },
        notifications: vec![Notification {
            code: "Neo.ClientNotification.Statement.UnknownLabelWarning".into(),
            gql_status: "01N50".into(),
            severity: Severity::Warning,
            category: Category::Unrecognized,
            title: "Unknown label".into(),
            description: "The label Nope does not exist".into(),
            remedy: Some("Check the label".into()),
            operator_id: Some(0),
        }],
        query_kind: QueryKind::Read,
    };
    let value = envelope(&QueryOutput::Plan(explained.clone()));
    assert_eq!(value["plan"]["root"]["name"], "ProduceResults");
    assert_eq!(value["plan"]["statement"], "MATCH (n:Nope) RETURN n");
    assert_eq!(value["notifications"][0]["title"], "Unknown label");
    assert_eq!(value["notifications"][0]["remedy"], "Check the label");
    assert_eq!(value["queryKind"], "read");
    let plan: Plan = serde_json::from_value(value["plan"].clone()).unwrap();
    assert_eq!(plan, explained.plan);
}

#[test]
fn a_five_megabyte_result_builds_quickly_and_draws_line_by_line() {
    let set = rows(50_000);
    let value = envelope(&QueryOutput::Rows(set));
    let size = serde_json::to_string(&value).unwrap().len();
    assert!(size > 5_000_000, "the result is {size} bytes");

    let started = Instant::now();
    let mut doc = JsonDoc::new(value);
    let built = started.elapsed();
    // Generous: a debug build on a slow runner. A release build takes a few
    // tens of milliseconds.
    assert!(built < Duration::from_secs(5), "built in {built:?}");
    assert!(doc.line_count() > 500_000);

    // Drawing a screenful anywhere formats only those lines.
    let started = Instant::now();
    let count = doc.line_count();
    for start in [0, count / 3, count / 2, count - 50] {
        for ix in start..start + 50 {
            let _ = doc.line(ix);
        }
    }
    let drawn = started.elapsed();
    assert!(drawn < Duration::from_millis(200), "drawn in {drawn:?}");

    // Folding and mapping stay cheap with many folds.
    let started = Instant::now();
    doc.fold_all();
    let rows_line = (0..doc.line_count())
        .find(|&ix| doc.line(ix).text().starts_with("\"rows\""))
        .unwrap();
    assert!(doc.toggle_fold(rows_line));
    assert_eq!(doc.line(rows_line + 1).text(), "[… 4 items],");
    let last = doc.line_count() - 1;
    let _ = doc.line(last);
    let folded = started.elapsed();
    assert!(folded < Duration::from_secs(2), "folded in {folded:?}");
}
