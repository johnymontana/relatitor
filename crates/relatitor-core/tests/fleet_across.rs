//! Fleet-wide queries use the same engine and snapshot guardrails as Query.

mod support;
use relatitor_core::fleet::{
    Registry, Row, Sources, Status,
    across::{Across, Entry, Progress, Totals, parameters},
    context::source_label,
};
use relatitor_core::result::Value;
use relatitor_core::session::Params;
use relatitor_core::settings::Guardrails;
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

fn fixtures() -> Option<Vec<Row>> {
    let mut recents = Vec::new();
    for name in ["basic", "basic.rl", "typed", "typed.rl"] {
        recents.push(support::fixture(name)?);
    }
    let snapshot = Registry::default().scan(&Sources {
        recents,
        ..Sources::default()
    });
    assert_eq!(snapshot.rows.len(), 4);
    Some(snapshot.rows)
}

fn wait(run: &mut Across) {
    let stop = Instant::now() + Duration::from_secs(20);
    while run.pending() > 0 {
        assert!(Instant::now() < stop, "reader took too long");
        if !run.poll() {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[test]
fn replacement_fails_under_the_reviewed_name_but_same_directory_can_advance() {
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, statement: &str| {
        let path = dir.path().join(name);
        let db = relate::Database::open(path.to_str().unwrap()).unwrap();
        db.connect().unwrap().query(statement).unwrap();
        db.checkpoint().unwrap();
    };
    write("a", "CREATE (:Task)");
    write("b", "CREATE (:Task)");
    let mut targets = Registry::default()
        .scan(&Sources {
            watched_folders: vec![dir.path().into()],
            ..Sources::default()
        })
        .rows;
    targets[1].context.correction = Some("Coding agent".into());
    write("a", "CREATE (:Task)");
    std::fs::rename(dir.path().join("b"), dir.path().join("old")).unwrap();
    write("b", "CREATE (:TestResult)");
    let mut run = Across::start(
        &targets,
        None,
        "MATCH (n:Task) RETURN count(n) AS tasks LIMIT 1",
        Params::new(),
        Guardrails::default(),
    )
    .unwrap();
    wait(&mut run);
    let stack = run.stack();
    assert_eq!(stack.totals().shown, 1);
    assert_eq!(stack.totals().failed, 1);
    assert_eq!(
        stack.cell(stack.entry(0, false).unwrap(), 1),
        Some(&Value::Integer(2))
    );
    assert_eq!(stack.targets()[1].name(), "B · Coding agent");
    assert!(matches!(stack.targets()[1].progress, Progress::Failed(_)));
    assert_eq!(stack.entry(1, false), Some(Entry::Group(1)));
    assert_eq!(stack.cell(Entry::Group(1), 1), None);
}

#[test]
fn counts_across_four_stores_and_one_locked_status() {
    let Some(mut rows) = fixtures() else {
        return;
    };
    let query = "MATCH (n) RETURN count(n) AS n, $value AS marker LIMIT 1;";
    let params = parameters(r#"{"value":"hello; world"}"#).unwrap();
    for locked in [false, true] {
        if locked {
            rows[1].status = Status::WriterActive;
        }
        let mut run =
            Across::start(&rows, None, query, params.clone(), Guardrails::default()).unwrap();
        wait(&mut run);
        let stack = run.stack();
        assert_eq!(stack.len(false), 4);
        assert_eq!(stack.len(true), 8 - usize::from(locked));
        let successes = if locked { 3 } else { 4 };
        assert_eq!(
            stack.totals(),
            Totals {
                shown: successes,
                total: successes as u64,
                succeeded: successes,
                locked: usize::from(locked),
                ..Totals::default()
            }
        );
        assert!(
            stack.columns().len() >= 3,
            "{:?}",
            stack
                .targets()
                .iter()
                .map(|t| t.progress.label())
                .collect::<Vec<_>>()
        );
        assert_eq!(stack.columns()[..3], ["database", "n", "marker"]);
        for (i, row) in rows.iter().enumerate() {
            let entry = stack.entry(i, false).unwrap();
            let source = source_label(i, &row.context_name());
            assert_eq!(stack.targets()[i].name(), source);
            if locked && i == 1 {
                assert_eq!(entry, Entry::Group(i));
                assert_eq!(stack.cell(entry, 1), None);
                assert_eq!(stack.targets()[i].progress, Progress::Locked);
            } else {
                assert_eq!(stack.cell(entry, 0), Some(&Value::String(source)));
                assert_eq!(
                    stack.cell(entry, 1),
                    Some(&Value::Integer(row.catalog().unwrap().nodes as i64))
                );
                assert_eq!(
                    stack.cell(entry, 2),
                    Some(&Value::String("hello; world".into()))
                );
            }
        }
    }
}

#[test]
fn writes_and_settings_are_refused_and_display_limits_are_per_store() {
    let Some(rows) = fixtures() else {
        return;
    };
    // Exercise the write guard only on a disposable copy.
    let tmp = tempfile::tempdir().unwrap();
    std::fs::copy(
        support::fixture("basic.rl").unwrap(),
        tmp.path().join("test.rl"),
    )
    .unwrap();
    let copies = Registry::default().scan(&Sources {
        watched_folders: vec![tmp.path().into()],
        ..Sources::default()
    });
    let mut write = Across::start(
        &copies.rows,
        None,
        "CREATE (:No)",
        Params::new(),
        Guardrails::default(),
    )
    .unwrap();
    wait(&mut write);
    assert!(matches!(
        write.stack().targets()[0].progress,
        Progress::Failed(_)
    ));
    let limits = Guardrails {
        row_limit: 2,
        ..Guardrails::default()
    };
    let mut run = Across::start(
        &rows,
        Some(&rows[0].path),
        "UNWIND range(1, 10) AS x RETURN x",
        Params::new(),
        limits,
    )
    .unwrap();
    wait(&mut run);
    assert_eq!(run.stack().len(false), 1 + 2 * 3);
    assert_eq!(
        run.stack().totals(),
        Totals {
            shown: 6,
            total: 30,
            succeeded: 3,
            failed: 1,
            ..Totals::default()
        }
    );
    assert!(matches!(
        run.stack().targets()[0].progress,
        Progress::Failed(_)
    ));
    assert!(run.stack().targets()[1..].iter().all(|t| t.progress
        == Progress::Done {
            shown: 2,
            total: 10
        }));
    for invalid in ["// empty", "RETURN 1; RETURN 2", "RETURN $missing"] {
        assert!(Across::start(&rows, None, invalid, Params::new(), limits).is_err());
    }
    assert!(parameters("[1,2]").is_err());
}

const LONG: &str = "UNWIND range(1, 1000000000) AS x WITH x WHERE x < 0 RETURN count(x) AS n";

#[test]
fn bounded_readers_cancel_active_and_queued_stores() {
    let Some(rows) = fixtures() else {
        return;
    };
    let mut run = Across::start(&rows, None, LONG, Params::new(), Guardrails::default()).unwrap();
    let until = Instant::now() + Duration::from_secs(8);
    loop {
        run.poll();
        let running = run
            .stack()
            .targets()
            .iter()
            .filter(|t| t.progress == Progress::Reading)
            .count();
        assert!(running <= 3);
        if running == 3 {
            break;
        }
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }
    run.stop();
    assert_eq!(run.pending(), 0);
    assert_eq!(run.stack().len(false), 4);
    assert_eq!(
        run.stack().totals(),
        Totals {
            stopped: 4,
            ..Totals::default()
        }
    );
    assert!(
        run.stack()
            .targets()
            .iter()
            .all(|t| t.progress == Progress::Stopped)
    );
    assert!(!run.poll());
}

#[test]
fn a_timeout_is_one_labelled_row() {
    let Some(rows) = fixtures() else {
        return;
    };
    let limits = Guardrails {
        timeout_secs: 1,
        ..Guardrails::default()
    };
    let mut run = Across::start(&rows[..1], None, LONG, Params::new(), limits).unwrap();
    wait(&mut run);
    assert_eq!(run.stack().len(false), 1);
    assert_eq!(
        run.stack().totals(),
        Totals {
            timed_out: 1,
            ..Totals::default()
        }
    );
    assert_eq!(run.stack().targets()[0].progress, Progress::TimedOut);
}

#[test]
fn partial_exports_keep_ordered_columns_typed_rows_and_all_sources() {
    let Some(mut rows) = fixtures() else {
        return;
    };
    rows.truncate(2);
    for row in &mut rows {
        row.context.correction = Some("Shared, context".into());
    }
    rows[1].status = Status::WriterActive;
    let mut run = Across::start(
        &rows,
        None,
        "UNWIND [1, 2, 3] AS n RETURN n AS database, $text AS path, null AS status",
        parameters(r#"{"text":"say \"yes\",\tplease\n"}"#).unwrap(),
        Guardrails {
            row_limit: 2,
            ..Guardrails::default()
        },
    )
    .unwrap();
    wait(&mut run);

    let stack = run.stack();
    let selected = BTreeSet::from([Entry::Row { target: 0, row: 1 }]);
    assert_eq!(
        stack.copy_tsv(&selected, false),
        concat!(
            "database\tstatus\tdatabase (2)\tpath\tstatus (2)\n",
            "A · Shared, context\tPartial · First 2 of 3 rows\t\t\t\n",
            "B · Shared, context\tPartial · Locked\t\t\t\n",
            "A · Shared, context\tData\t2\tsay \"yes\",\\tplease\\n\t\n",
        )
    );
    let csv = stack.export_csv(false);
    assert!(
        csv.contains(concat!(
            "\"A · Shared, context\",Data,1,\"say \"\"yes\"\",\\tplease\n\",\n",
            "\"A · Shared, context\",Data,2,\"say \"\"yes\"\",\\tplease\n\",\n",
        )),
        "{csv:?}"
    );
    let csv = stack.export_csv(true);
    assert!(csv.starts_with("database,status,path (2),database (2),path,status (2)\n"));
    assert!(csv.contains(rows[1].path.to_str().unwrap()));
    assert!(
        !stack
            .copy_tsv(&selected, false)
            .contains(rows[1].path.to_str().unwrap())
    );

    for paths in [false, true] {
        let report: serde_json::Value = serde_json::from_str(&stack.export_json(paths)).unwrap();
        assert_eq!(report["partial"], true);
        assert_eq!(report["coverage"][1]["database"], "B · Shared, context");
        assert_eq!(report["coverage"][1]["status"], "Locked");
        assert_eq!(report["coverage"][1].get("path").is_some(), paths);
        assert_eq!(report["rows"].as_array().unwrap().len(), 2);
        assert_eq!(report["rows"][1]["database"], "A · Shared, context");
        assert_eq!(report["rows"][1]["values"]["database (2)"]["value"], 2);
        assert_eq!(
            report["rows"][1]["values"]["path"]["value"],
            "say \"yes\",\tplease\n"
        );
        assert_eq!(report["rows"][1]["values"]["status (2)"]["type"], "NULL");
    }
}
