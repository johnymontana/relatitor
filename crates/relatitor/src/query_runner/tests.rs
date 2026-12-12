//! The query runner, headless (issue #131). The session thread is real, so
//! [`settle`] advances GPUI's test clock and also sleeps in real time. These
//! run on every platform in CI.
//!
//! `a_fixture_statement_runs_then_finishes` and the close test open the
//! `basic` fixture from `fixtures/out`, which `scripts/build-fixtures.sh`
//! builds and CI requires. Elsewhere they skip with a message unless
//! `RELATITOR_REQUIRE_FIXTURES=1`.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::{AppContext, Entity, TestAppContext, px, size};
use relatitor_core::engine::RelateEngine;
use relatitor_core::result::{ResultSet, Value};
use relatitor_core::session::{Location, Params, RunOptions, Session, SessionError};
use relatitor_core::settings::ThemeChoice;
use relatitor_core::shell::{DatabaseRef, OpenState, ShellLayout};

use super::*;
use crate::shell::{Shell, SurfacePolicy};
use crate::theme;
use crate::ui;

/// A statement that runs until it is stopped: a billion rows filtered away.
/// The same as in `relatitor-core/tests/sessions.rs`.
const ENDLESS: &str = "UNWIND range(1, 1000000000) AS x WITH x WHERE x < 0 RETURN count(x) AS n";

/// How long a test waits in real time before it gives up.
const PATIENCE: Duration = Duration::from_secs(60);

/// Options with a long timeout, so a statement ends only when stopped. Safe
/// mode stays on: a memory store refuses a change of safe mode.
fn long_timeout() -> RunOptions {
    RunOptions {
        timeout: Some(Duration::from_secs(60)),
        ..RunOptions::default()
    }
}

fn memory_session() -> Session {
    Session::open_snapshot(&RelateEngine, &Location::Memory).expect("a memory store opens")
}

fn new_runner<T: Send + 'static>(cx: &mut TestAppContext) -> Entity<QueryRunner<T>> {
    cx.new(|_| QueryRunner::new())
}

fn state_of<T: Send + 'static>(
    runner: &Entity<QueryRunner<T>>,
    cx: &mut TestAppContext,
) -> RunState {
    runner.read_with(cx, |r, _| r.state().clone())
}

/// Advances the test clock and real time until `until` holds for the runner's
/// state, and returns that state. Panics with the state after [`PATIENCE`].
fn settle<T: Send + 'static>(
    runner: &Entity<QueryRunner<T>>,
    cx: &mut TestAppContext,
    until: impl Fn(&RunState) -> bool,
) -> RunState {
    let started = Instant::now();
    loop {
        cx.executor().advance_clock(POLL_INTERVAL);
        cx.run_until_parked();
        let state = state_of(runner, cx);
        if until(&state) {
            return state;
        }
        if started.elapsed() > PATIENCE {
            panic!("the runner did not settle; it is {state:?}");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn done(state: &RunState) -> bool {
    !state.is_busy()
}

/// A built fixture in `fixtures/out`, or None, with a message, when it is not
/// built. With `RELATITOR_REQUIRE_FIXTURES=1` a missing fixture fails. A copy
/// of the helper in `shell/tabs/tests.rs`.
fn fixture(name: &str) -> Option<PathBuf> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("the app crate is two folders below the repository root")
        .join("fixtures")
        .join("out")
        .join(name);
    if path.exists() {
        return Some(path);
    }
    let reason = format!("fixture `{name}` has not been built; run scripts/build-fixtures.sh");
    if std::env::var("RELATITOR_REQUIRE_FIXTURES").is_ok_and(|v| v == "1") {
        panic!("{reason} (RELATITOR_REQUIRE_FIXTURES=1)");
    }
    eprintln!("SKIPPED: {reason}");
    None
}

#[gpui::test]
fn a_statement_runs_then_finishes(cx: &mut TestAppContext) {
    let session = memory_session();
    let runner = new_runner::<ResultSet>(cx);
    runner
        .update(cx, |r, cx| {
            run_statement(
                r,
                &session,
                "UNWIND range(1, 3) AS x RETURN x",
                Params::new(),
                RunOptions::default(),
                cx,
            )
        })
        .expect("an idle runner starts");
    assert!(matches!(state_of(&runner, cx), RunState::Running { .. }));
    assert!(runner.read_with(cx, |r, _| r.elapsed().is_some()));

    let state = settle(&runner, cx, done);
    assert!(matches!(state, RunState::Finished { .. }), "{state:?}");
    let result = runner
        .update(cx, |r, _| r.take_result())
        .expect("a finished statement leaves its result");
    assert_eq!(
        result.rows,
        [
            [Value::Integer(1)],
            [Value::Integer(2)],
            [Value::Integer(3)]
        ]
    );
    assert!(
        runner.update(cx, |r, _| r.take_result()).is_none(),
        "taken once"
    );
}

#[gpui::test]
fn a_fixture_statement_runs_then_finishes(cx: &mut TestAppContext) {
    let Some(basic) = fixture("basic") else {
        return;
    };
    let session =
        Session::open_snapshot(&RelateEngine, &Location::path(&basic)).expect("basic opens");
    let runner = new_runner::<ResultSet>(cx);
    runner
        .update(cx, |r, cx| {
            run_statement(
                r,
                &session,
                "MATCH (p:Person) RETURN p.name AS name LIMIT 5",
                Params::new(),
                RunOptions::default(),
                cx,
            )
        })
        .expect("an idle runner starts");
    assert!(matches!(state_of(&runner, cx), RunState::Running { .. }));

    let state = settle(&runner, cx, done);
    assert!(matches!(state, RunState::Finished { .. }), "{state:?}");
    let result = runner.update(cx, |r, _| r.take_result()).unwrap();
    assert_eq!(result.rows.len(), 5);
}

#[gpui::test]
fn an_explain_finishes_with_its_plan(cx: &mut TestAppContext) {
    let session = memory_session();
    let runner = new_runner(cx);
    runner
        .update(cx, |r, cx| {
            explain_statement(r, &session, "RETURN 1 AS one", Params::new(), cx)
        })
        .unwrap();
    let state = settle(&runner, cx, done);
    assert!(matches!(state, RunState::Finished { .. }), "{state:?}");
    assert!(runner.update(cx, |r, _| r.take_result()).is_some());
}

#[gpui::test]
fn stop_shows_stopping_then_cancelled(cx: &mut TestAppContext) {
    let session = memory_session();
    let runner = new_runner::<ResultSet>(cx);
    let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = events.clone();
    cx.update(|cx| {
        cx.subscribe(&runner, move |_, event: &RunEvent, _| {
            seen.borrow_mut().push(event.clone())
        })
        .detach()
    });
    runner
        .update(cx, |r, cx| {
            run_statement(r, &session, ENDLESS, Params::new(), long_timeout(), cx)
        })
        .unwrap();
    std::thread::sleep(Duration::from_millis(100));
    cx.run_until_parked();
    assert!(matches!(state_of(&runner, cx), RunState::Running { .. }));

    runner.update(cx, |r, cx| r.stop(cx));
    assert!(
        matches!(state_of(&runner, cx), RunState::Stopping { .. }),
        "{:?}",
        state_of(&runner, cx)
    );
    assert!(runner.read_with(cx, |r, _| r.is_busy()));

    let state = settle(&runner, cx, done);
    assert_eq!(state, RunState::Cancelled);
    assert!(runner.read_with(cx, |r, _| r.elapsed().is_none()));
    assert_eq!(
        *events.borrow(),
        [RunEvent::Changed, RunEvent::Changed, RunEvent::Done]
    );

    // The session is still usable, and the runner can start again.
    runner
        .update(cx, |r, cx| {
            run_statement(
                r,
                &session,
                "RETURN 1 AS one",
                Params::new(),
                RunOptions::default(),
                cx,
            )
        })
        .unwrap();
    let state = settle(&runner, cx, done);
    assert!(matches!(state, RunState::Finished { .. }), "{state:?}");
}

#[gpui::test]
fn a_timeout_ends_as_timed_out(cx: &mut TestAppContext) {
    let session = memory_session();
    let runner = new_runner::<ResultSet>(cx);
    let limit = Duration::from_millis(200);
    runner
        .update(cx, |r, cx| {
            run_statement(
                r,
                &session,
                ENDLESS,
                Params::new(),
                RunOptions {
                    timeout: Some(limit),
                    ..RunOptions::default()
                },
                cx,
            )
        })
        .unwrap();
    let state = settle(&runner, cx, done);
    assert_eq!(state, RunState::TimedOut { limit });
}

#[gpui::test]
fn a_second_start_while_running_is_refused(cx: &mut TestAppContext) {
    let session = memory_session();
    let runner = new_runner::<ResultSet>(cx);
    runner
        .update(cx, |r, cx| {
            run_statement(r, &session, ENDLESS, Params::new(), long_timeout(), cx)
        })
        .unwrap();

    let called = Cell::new(false);
    let refused = runner.update(cx, |r, cx| {
        r.start(cx, || {
            called.set(true);
            session.run("RETURN 1 AS one", Params::new(), RunOptions::default())
        })
    });
    assert_eq!(refused, Err(RunRefused::Busy));
    assert!(!called.get(), "begin is not called when the runner is busy");

    // The first statement goes on, and still stops.
    std::thread::sleep(Duration::from_millis(50));
    cx.run_until_parked();
    assert!(matches!(state_of(&runner, cx), RunState::Running { .. }));
    runner.update(cx, |r, cx| r.stop(cx));
    assert_eq!(settle(&runner, cx, done), RunState::Cancelled);
}

#[gpui::test]
fn dropping_the_runner_cancels_its_statement(cx: &mut TestAppContext) {
    let session = memory_session();
    let runner = new_runner::<ResultSet>(cx);
    runner
        .update(cx, |r, cx| {
            run_statement(r, &session, ENDLESS, Params::new(), long_timeout(), cx)
        })
        .unwrap();
    std::thread::sleep(Duration::from_millis(100));
    cx.run_until_parked();

    let weak = runner.downgrade();
    drop(runner);
    cx.update(|_| {});
    cx.run_until_parked();
    assert!(weak.upgrade().is_none(), "the runner was released");

    // The session runs statements in order, so this one runs only once the
    // endless one has stopped. Without the cancel it would wait 60 s.
    let started = Instant::now();
    let mut next = session.run("RETURN 1 AS one", Params::new(), RunOptions::default());
    let result = next
        .wait_timeout(Duration::from_secs(10))
        .expect("the next statement runs within seconds")
        .expect("and completes");
    assert_eq!(result.rows, [[Value::Integer(1)]]);
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[gpui::test]
fn closing_the_database_while_running_ends_without_a_panic(cx: &mut TestAppContext) {
    let Some(basic) = fixture("basic") else {
        return;
    };
    cx.update(|cx| {
        theme::init_for_tests(ThemeChoice::Dark, cx);
        ui::init(cx);
    });
    let (shell, cx) = cx.add_window_view(|window, cx| {
        Shell::new(
            ShellLayout::default(),
            None,
            SurfacePolicy::Never,
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1280.), px(800.)));
    cx.run_until_parked();

    let id = shell.update(cx, |s, cx| {
        s.open_database(DatabaseRef::from_path(&basic), cx)
    });
    let opened = Instant::now();
    loop {
        cx.run_until_parked();
        let state = shell.read_with(cx, |s, _| {
            s.workspace().get(id).map(|db| db.state().clone())
        });
        match state {
            Some(OpenState::Opening) if opened.elapsed() < PATIENCE => {
                std::thread::sleep(Duration::from_millis(20))
            }
            Some(OpenState::Open) => break,
            other => panic!("basic did not open: {other:?}"),
        }
    }

    let runner = cx.new(|_| QueryRunner::<ResultSet>::new());
    shell.update(cx, |s, cx| {
        let session = s
            .workspace()
            .get(id)
            .and_then(|db| db.session())
            .expect("an open database has a session");
        runner
            .update(cx, |r, cx| {
                run_statement(r, session, ENDLESS, Params::new(), long_timeout(), cx)
            })
            .expect("an idle runner starts");
    });
    std::thread::sleep(Duration::from_millis(100));
    cx.run_until_parked();
    assert!(runner.read_with(cx, |r, _| r.is_busy()));

    shell.update(cx, |s, cx| s.close_database(id, cx));
    let state = settle(&runner, cx, done);
    assert!(
        matches!(
            state,
            RunState::Cancelled | RunState::Failed(SessionError::Closed)
        ),
        "{state:?}"
    );

    let closing = Instant::now();
    while !shell.read_with(cx, |s, _| s.workspace().is_empty()) {
        assert!(closing.elapsed() < PATIENCE, "the database did not close");
        std::thread::sleep(Duration::from_millis(20));
        cx.run_until_parked();
    }
}

#[test]
fn guarded_turns_a_missing_timeout_into_the_default() {
    let none = RunOptions {
        timeout: None,
        ..RunOptions::default()
    };
    assert_eq!(guarded(none).timeout, Some(Duration::from_secs(30)));
    assert_eq!(guarded(none).safe_mode, none.safe_mode);
    assert_eq!(guarded(none).row_limit, none.row_limit);

    let set = RunOptions {
        timeout: Some(Duration::from_secs(5)),
        ..RunOptions::default()
    };
    assert_eq!(guarded(set), set);
    assert_eq!(
        guarded(RunOptions::unguarded()).timeout,
        Some(DEFAULT_TIMEOUT)
    );
}

#[test]
fn the_default_timeout_is_the_default_guardrail() {
    assert_eq!(RunOptions::default().timeout, Some(DEFAULT_TIMEOUT));
}

#[test]
fn errors_map_to_their_end_states() {
    let limit = Duration::from_millis(5);
    assert_eq!(
        ended_by(SessionError::TimedOut { limit }),
        RunState::TimedOut { limit }
    );
    assert_eq!(ended_by(SessionError::Cancelled), RunState::Cancelled);
    assert_eq!(
        ended_by(SessionError::Closed),
        RunState::Failed(SessionError::Closed)
    );
}
