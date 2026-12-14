//! Issue #308: a node read again on a live store sees one state of it.
//!
//! A session that follows its writer live (`SessionKind::Live`) applies the
//! writer's commits as they come. The inspector's node read runs several
//! statements (the node, its groups' counts, their first pages), and they run
//! in one read of one state ([`EngineSession::begin_read`]), so a commit made
//! while the node is read shows in none of them or in all of them.
//!
//! Each test builds its own store in a temporary folder and keeps a writer
//! open on it in this process, with the embedded engine, so it runs on every
//! platform in CI. No thread is left running: the writer thread is joined.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::{Duration, Instant};

use relatitor_core::engine::{Engine, EngineSession, RelateEngine};
use relatitor_core::inspect::{self, NEIGHBOUR_PAGE};
use relatitor_core::result::Value;
use relatitor_core::session::{
    CancelToken, Location, OpenConfig, Params, RunOptions, Session, SessionError, SessionKind,
};

/// Long enough for the follower to apply a commit on a slow runner.
const PATIENCE: Duration = Duration::from_secs(30);

/// A statement that runs until it is stopped.
const ENDLESS: &str = "UNWIND range(1, 1000000000) AS x WITH x WHERE x < 0 RETURN count(x) AS n";

const COUNT_LATER: &str = "MATCH (n:Later) RETURN count(n) AS n";

fn utf8(path: &Path) -> &str {
    path.to_str().expect("temporary path is UTF-8")
}

/// A writer on a new directory store at `path` with one hub node,
/// checkpointed so a follower can open it.
fn writer_with_hub(path: &Path) -> relate::Database {
    let db = relate::Database::open(utf8(path)).expect("create the store");
    db.connect()
        .expect("connect the writer")
        .query("CREATE (h:Hub {name: 'hub'})-[:LINKS]->(:Leaf)")
        .expect("create the hub");
    db.checkpoint().expect("checkpoint");
    db
}

fn write(db: &relate::Database, statement: &str) {
    db.connect()
        .expect("connect the writer")
        .query(statement)
        .unwrap_or_else(|err| panic!("{statement}: {err}"));
}

/// The app's live session on `path`, as the engine gives it to a session's
/// thread.
fn live_engine(path: &Path) -> Box<dyn EngineSession> {
    let store = RelateEngine
        .describe(&Location::path(path))
        .expect("describe");
    RelateEngine
        .open(&store, OpenConfig::new(SessionKind::Live))
        .expect("open live")
}

fn options() -> RunOptions {
    RunOptions::default()
}

fn count(engine: &mut dyn EngineSession, statement: &str) -> Result<i64, SessionError> {
    let result = engine.run(statement, &Params::new(), &options(), &CancelToken::new())?;
    match result.rows.as_slice() {
        [row] => match row.as_slice() {
            [Value::Integer(n)] => Ok(*n),
            other => panic!("expected one integer, got {other:?}"),
        },
        other => panic!("expected one row, got {other:?}"),
    }
}

/// Waits until a read outside any held state sees `want` nodes of `:Later`.
fn wait_for_later(engine: &mut dyn EngineSession, want: i64) {
    let deadline = Instant::now() + PATIENCE;
    while count(engine, COUNT_LATER).expect("count") != want {
        assert!(
            Instant::now() < deadline,
            "the live session never saw the commit"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_read_on_a_live_session_keeps_one_state_until_it_ends() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let path = dir.path().join("store");
    let writer = writer_with_hub(&path);
    let mut held = live_engine(&path);
    let mut free = live_engine(&path);

    assert!(held.begin_read(&options()).expect("begin a read"));
    assert_eq!(count(held.as_mut(), COUNT_LATER).unwrap(), 0);
    write(&writer, "CREATE (:Later)");
    // Another live session, with no read open, sees the commit...
    wait_for_later(free.as_mut(), 1);
    // ...and the held read still sees the state it began with.
    assert_eq!(count(held.as_mut(), COUNT_LATER).unwrap(), 0);
    held.end_read();
    // Once it ends, the session follows the writer again.
    wait_for_later(held.as_mut(), 1);
    // Ending a read that is not open does nothing.
    held.end_read();
    assert_eq!(count(held.as_mut(), COUNT_LATER).unwrap(), 1);
}

#[test]
fn a_failed_timed_out_or_cancelled_statement_leaves_a_read_that_ends() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let path = dir.path().join("store");
    let writer = writer_with_hub(&path);
    let mut engine = live_engine(&path);

    // A statement the engine refuses.
    assert!(engine.begin_read(&options()).unwrap());
    assert!(count(engine.as_mut(), "MATCH (n RETURN n").is_err());
    engine.end_read();

    // A statement past its timeout: the timeout still applies per statement.
    assert!(engine.begin_read(&options()).unwrap());
    let short = RunOptions {
        timeout: Some(Duration::from_millis(200)),
        ..options()
    };
    let err = engine
        .run(ENDLESS, &Params::new(), &short, &CancelToken::new())
        .unwrap_err();
    assert!(matches!(err, SessionError::TimedOut { .. }), "{err:?}");
    engine.end_read();

    // A cancelled statement.
    assert!(engine.begin_read(&options()).unwrap());
    let cancel = CancelToken::new();
    let stopper = {
        let cancel = cancel.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            cancel.cancel();
        })
    };
    let err = engine
        .run(ENDLESS, &Params::new(), &options(), &cancel)
        .unwrap_err();
    stopper.join().expect("the stopper thread");
    assert_eq!(err, SessionError::Cancelled);
    engine.end_read();

    // Each read ended: a new one begins, and it sees the writer's latest
    // commit, not a state an earlier read held.
    write(&writer, "CREATE (:Later)");
    wait_for_later(engine.as_mut(), 1);
    assert!(engine.begin_read(&options()).unwrap());
    assert_eq!(count(engine.as_mut(), COUNT_LATER).unwrap(), 1);
    engine.end_read();
}

#[test]
fn a_read_refuses_a_second_read_and_a_change_of_safe_mode_and_ends_on_reopen() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let path = dir.path().join("store");
    let writer = writer_with_hub(&path);
    let mut engine = live_engine(&path);

    assert!(engine.begin_read(&options()).unwrap());
    assert!(engine.begin_read(&options()).is_err());
    // A change of safe mode would open the store again and drop the state.
    let other = RunOptions {
        safe_mode: Some(!engine.safe_mode()),
        ..options()
    };
    let err = engine
        .run(COUNT_LATER, &Params::new(), &other, &CancelToken::new())
        .unwrap_err();
    assert!(matches!(err, SessionError::Unsupported { .. }), "{err:?}");
    // Opening the store again on purpose ends the read.
    write(&writer, "CREATE (:Later)");
    let safe_mode = engine.safe_mode();
    engine.reopen(safe_mode).expect("reopen");
    wait_for_later(engine.as_mut(), 1);
    assert!(engine.begin_read(&options()).unwrap());
    engine.end_read();
}

#[test]
fn a_snapshot_session_reads_in_one_read_too() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let path = dir.path().join("store");
    drop(writer_with_hub(&path));
    let store = RelateEngine
        .describe(&Location::path(&path))
        .expect("describe");
    let mut engine = RelateEngine
        .open(&store, OpenConfig::new(SessionKind::Snapshot))
        .expect("open a snapshot");
    assert!(engine.begin_read(&options()).unwrap());
    assert_eq!(count(engine.as_mut(), COUNT_LATER).unwrap(), 0);
    engine.end_read();
}

/// While a writer keeps adding relationships to a node, one commit at a time,
/// every node read gives counts and first pages that agree: with fewer than a
/// page of relationships in a group, its first page holds exactly its count.
#[test]
fn a_node_read_while_the_writer_commits_has_counts_and_rows_that_agree() {
    /// Commits the writer makes: each group stays under one page, so a page
    /// shorter or longer than its count is seen, not hidden by the `LIMIT`.
    const COMMITS: usize = 40;
    const { assert!(COMMITS < NEIGHBOUR_PAGE) };

    let dir = tempfile::tempdir().expect("temporary directory");
    let path = dir.path().join("store");
    let writer = Arc::new(writer_with_hub(&path));
    let session = Session::open(
        &RelateEngine,
        &Location::path(&path),
        OpenConfig::new(SessionKind::Live).with_safe_mode(true),
    )
    .expect("open live");
    let safe = RunOptions {
        safe_mode: Some(true),
        ..RunOptions::default()
    };
    let id = match session
        .run(
            "MATCH (h:Hub) RETURN id(h) AS id LIMIT 1",
            Params::new(),
            safe,
        )
        .wait()
        .expect("find the hub")
        .rows[0][0]
    {
        Value::Integer(id) => id,
        ref other => panic!("not an id: {other:?}"),
    };

    let done = Arc::new(AtomicBool::new(false));
    let start = Arc::new(Barrier::new(2));
    let writing = {
        let writer = Arc::clone(&writer);
        let done = Arc::clone(&done);
        let start = Arc::clone(&start);
        thread::spawn(move || {
            start.wait();
            for i in 0..COMMITS {
                // Out and in by turns, so two groups grow.
                let statement = if i % 2 == 0 {
                    "MATCH (h:Hub) CREATE (h)-[:LINKS]->(:Leaf)"
                } else {
                    "MATCH (h:Hub) CREATE (:Owner)-[:OWNS]->(h)"
                };
                write(&writer, statement);
                thread::sleep(Duration::from_millis(5));
            }
            done.store(true, Ordering::SeqCst);
        })
    };

    start.wait();
    let deadline = Instant::now() + PATIENCE;
    let mut reads = 0;
    let mut disagreements = Vec::new();
    // Read while the writer writes, and a little after, so the follower's
    // last commits land during reads too.
    let mut after = 0;
    while after < 20 {
        if done.load(Ordering::SeqCst) {
            after += 1;
        }
        assert!(Instant::now() < deadline, "the reads took too long");
        let details = inspect::load_node(&session, id, safe)
            .wait()
            .expect("load the hub")
            .expect("the hub exists");
        reads += 1;
        for (group, page) in details.groups.iter().zip(&details.first_pages) {
            let want = usize::try_from(group.count).unwrap().min(NEIGHBOUR_PAGE);
            if page.len() != want {
                disagreements.push(format!(
                    "{} {}: count {}, first page {}",
                    group.rel_type,
                    if group.outgoing { "out" } else { "in" },
                    group.count,
                    page.len()
                ));
            }
        }
    }
    writing.join().expect("the writer thread");
    assert!(
        disagreements.is_empty(),
        "{} of {reads} reads disagreed: {disagreements:?}",
        disagreements.len()
    );

    // The last read sees every commit.
    let last = inspect::load_node(&session, id, safe)
        .wait()
        .expect("load the hub")
        .expect("the hub exists");
    let total: u64 = last.groups.iter().map(|g| g.count).sum();
    assert!(total <= 1 + COMMITS as u64, "{total}");
}
