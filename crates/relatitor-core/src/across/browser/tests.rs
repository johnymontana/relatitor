use super::*;
use crate::result::{Column, ColumnType, QueryKind};
use serde_json::{Value as Json, from_str, to_string};

fn source(i: u32) -> Source {
    Source::new((i + 1).try_into().unwrap())
}

fn targets(count: u32) -> Vec<Reviewed> {
    (0..count)
        .map(|i| Reviewed {
            source: source(i),
            label: format!("{i} · books.rl"),
        })
        .collect()
}

fn result(columns: &[&str], rows: Vec<Vec<Value>>, total: u64) -> String {
    to_string(&ResultSet {
        columns: columns
            .iter()
            .map(|name| Column {
                name: (*name).into(),
                column_type: ColumnType::Any,
            })
            .collect(),
        kept_rows: rows.len() as u64,
        truncated: rows.len() as u64 != total,
        total_rows: total,
        rows,
        query_kind: QueryKind::Read,
        timings: Default::default(),
        plan: None,
        notifications: vec![],
    })
    .unwrap()
}

#[test]
fn one_read_per_source_in_review_order_with_exact_values_and_coverage() {
    let mut run =
        BrowserRun::start(targets(5), "RETURN $v", r#"{"v":9223372036854775807}"#).unwrap();
    assert_eq!(run.statement(), "RETURN $v");
    assert_eq!(
        from_str::<Json>(run.wire()).unwrap()["v"]["value"],
        i64::MAX
    );
    assert_eq!(
        [run.claim(), run.claim(), run.claim(), run.claim()],
        [Some(0), Some(1), Some(2), None]
    );
    let second = result(&["b", "a"], vec![vec![Value::Null, Value::Integer(2)]], 1);
    run.settle(1, Some(source(1)), 11, Ok(&second));
    assert_eq!(run.claim(), Some(3));
    run.settle(3, None, 0, Ok(&second));
    assert_eq!(run.claim(), Some(4));
    run.settle(
        4,
        Some(source(4)),
        23,
        Err(SessionError::Engine {
            message: "bad query".into(),
        }),
    );
    run.settle(2, Some(source(2)), 18, Ok(&result(&["c"], vec![], 0)));
    let first = result(
        &["database", "a"],
        vec![vec![Value::Integer(i64::MAX), Value::Null]],
        3,
    );
    assert!(!run.complete());
    assert!(!run.report().unwrap().contains("\"rows\""));
    run.settle(0, Some(source(0)), 50, Ok(&first));
    run.settle(0, Some(source(0)), 51, Err(SessionError::Closed));
    assert!(run.complete());
    let report: Json = from_str(&run.report().unwrap()).unwrap();
    assert_eq!(
        report["columns"],
        serde_json::json!(["database (2)", "a", "b", "c"])
    );
    let rows = &report["targets"];
    assert_eq!(rows[0]["rows"][0][0]["value"], i64::MAX);
    assert_eq!(
        rows[0]["rows"][0][2],
        serde_json::to_value(Value::Null).unwrap()
    );
    assert_eq!(rows[0]["elapsedMs"], 50);
    assert_eq!(rows[0]["truncated"], true);
    assert_eq!(rows[1]["rows"][0][1]["value"], 2);
    assert_eq!(rows[2]["status"], "done");
    assert_eq!(rows[2]["total"], 0);
    assert_eq!(rows[3]["status"], "disconnected");
    assert_eq!(rows[4]["status"], "failed");
    assert_eq!(report["partial"], true);
    assert_eq!(run.stack.totals().succeeded, 3);
}

#[test]
fn validate_before_claim_and_ignore_late_or_replaced_sources() {
    let mut same = targets(2);
    same[1].source = same[0].source;
    assert!(BrowserRun::start(same, "RETURN 1", "").is_err());
    for (query, params) in [
        ("RETURN $v", "{}"),
        ("RETURN 1", "[]"),
        ("RETURN 1; RETURN 2", ""),
    ] {
        assert!(BrowserRun::start(targets(1), query, params).is_err());
    }
    let mut run = BrowserRun::start(targets(4), "RETURN 1", "").unwrap();
    assert_eq!(run.claim(), Some(0));
    assert_eq!(run.claim(), Some(1));
    run.settle(0, source(0).reopened(), 17, Ok("stale"));
    run.stop();
    run.settle(1, Some(source(1)), 30, Ok("late"));
    assert!(run.complete());
    assert_eq!(run.claim(), None);
    assert_eq!(run.stack.totals().stopped, 3);
    assert_eq!(
        run.stack.targets()[0].progress,
        Progress::Failed(SessionError::Closed)
    );
}

#[test]
fn aggregate_wire_budget_and_sparse_union_limit_keep_previous_observations() {
    let mut run = BrowserRun::start(targets(3), "RETURN 1", "").unwrap();
    let first = result(&["a"], vec![vec![Value::Null]; 1000], 1000);
    let names: Vec<_> = (0..250).map(|i| i.to_string()).collect();
    let wide = result(
        &names.iter().map(String::as_str).collect::<Vec<_>>(),
        vec![],
        0,
    );
    run.remaining = first.len() + wide.len();
    for (i, data) in [&first, &wide, &first].into_iter().enumerate() {
        assert_eq!(run.claim(), Some(i));
        run.settle(i, Some(source(i as u32)), 1, Ok(data));
    }
    let snapshot: Json = from_str(&run.report().unwrap()).unwrap();
    assert_eq!(snapshot["targets"][0]["shown"], 1000);
    assert_eq!(snapshot["targets"][1]["status"], "limit");
    assert_eq!(snapshot["targets"][2]["status"], "limit");
    assert_eq!(snapshot["columns"], serde_json::json!(["a"]));
}
