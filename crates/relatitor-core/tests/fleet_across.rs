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
