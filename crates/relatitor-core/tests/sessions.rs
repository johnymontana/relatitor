//! Issue #5: open stores and run queries through sessions.
//!
//! Every test that must run in CI builds its own small store in a temporary
//! directory with the embedded engine, so it needs neither the `relate` CLI
//! nor the fixtures. The fixture tests run as well when the fixtures have been
//! built (`scripts/build-fixtures.sh`), and skip with a message when not.

mod support;

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use relatitor_core::engine::{ENGINE_VERSION, Engine, RelateEngine};
use relatitor_core::result::{ColumnType, QueryKind, Value};
use relatitor_core::session::{
    Location, Namespace, OpenConfig, Params, Rejection, RunOptions, Session, SessionError,
    SessionKind, SnapshotFormat, StoreForm,
};

/// Long enough for any statement in these tests, short enough that a hang
/// fails the test instead of the run.
const PATIENCE: Duration = Duration::from_secs(60);

/// A statement that runs until it is stopped: a billion rows filtered away.
const ENDLESS: &str = "UNWIND range(1, 1000000000) AS x WITH x WHERE x < 0 RETURN count(x) AS n";

/// Safe mode on, as sessions open, with no timeout and no row limit.
fn no_limits() -> RunOptions {
    RunOptions {
        timeout: None,
        row_limit: None,
        ..RunOptions::default()
    }
}

fn params(pairs: &[(&str, Value)]) -> Params {
    pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), value.clone()))
        .collect()
}

fn text(value: &str) -> Value {
    Value::String(value.into())
}

/// Builds a small store at `path` with the engine, writable, then releases
/// it: five people, each `KNOWS` the next. The engine writes a directory, or
/// a `.rl` file when the path ends in `.rl`.
fn build_people(path: &Path) {
    let db = relate::Database::open(path.to_str().expect("temporary path is UTF-8"))
        .expect("create the store");
    let mut conn = db.connect().expect("connect");
    for (i, name) in ["Ada", "Grace", "Linus", "Barbara", "Edsger"]
        .into_iter()
        .enumerate()
    {
        let i = i64::try_from(i).expect("small index");
        conn.query_with_params(
            "CREATE (:Person {id: $id, name: $name, age: $age})",
            [
                ("id".to_owned(), relate::Value::Int(i)),
                ("name".to_owned(), relate::Value::String(name.into())),
                ("age".to_owned(), relate::Value::Int(30 + i * 5)),
            ]
            .into(),
        )
        .expect("create a person");
    }
    conn.query("MATCH (a:Person), (b:Person) WHERE b.id = a.id + 1 CREATE (a)-[:KNOWS]->(b)")
        .expect("connect the people");
    db.checkpoint().expect("checkpoint");
}

fn open(location: &Location, kind: SessionKind) -> Session {
    Session::open(&RelateEngine, location, OpenConfig::new(kind)).expect("open the store")
}

fn count(session: &Session, statement: &str) -> i64 {
    let result = session
        .run(statement, Params::new(), RunOptions::default())
        .wait()
        .expect("count");
    match result.rows.as_slice() {
        [row] => match row.as_slice() {
            [Value::Integer(n)] => *n,
            other => panic!("expected one integer, got {other:?}"),
        },
        other => panic!("expected one row, got {other:?}"),
    }
}

/// Runs a parameterized read and checks the rows, the columns and their types.
fn check_people(session: &Session) {
    let older = session
        .run(
            "MATCH (p:Person) WHERE p.age >= $min RETURN p.name AS name, p.age AS age \
             ORDER BY name LIMIT $limit",
            params(&[("min", Value::Integer(40)), ("limit", Value::Integer(10))]),
            RunOptions::default(),
        )
        .wait()
        .expect("parameterized MATCH");
    let names: Vec<&Value> = older.rows.iter().map(|row| &row[0]).collect();
    assert_eq!(names, [&text("Barbara"), &text("Edsger"), &text("Linus")]);
    assert_eq!(older.columns[0].name, "name");
    assert_eq!(older.columns[0].column_type, ColumnType::String);
    assert_eq!(older.columns[1].column_type, ColumnType::Integer);
    assert_eq!(older.query_kind, QueryKind::Read);
}

#[test]
fn opens_a_directory_and_a_bundle_read_only_and_runs_parameterized_queries() {
    let dir = tempfile::tempdir().expect("temporary directory");
    for (name, form) in [
        ("people", StoreForm::Directory),
        ("people.rl", StoreForm::Bundle),
    ] {
        let path = dir.path().join(name);
        build_people(&path);
        let session = open(&Location::path(&path), SessionKind::Snapshot);
        let store = session.store();
        assert_eq!(store.form, form, "{name}");
        assert_eq!(store.snapshot_format, Some(SnapshotFormat::Parquet));
        assert!(store.format_version.is_some(), "{name}");
        assert_eq!(store.bundle_version.is_some(), form == StoreForm::Bundle);
        assert_eq!(store.engine_version, ENGINE_VERSION);
        assert_eq!(session.kind(), SessionKind::Snapshot);
        check_people(&session);
    }
}

#[test]
fn a_read_only_session_rejects_a_write() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let path = dir.path().join("people");
    build_people(&path);
    for kind in [SessionKind::Snapshot, SessionKind::Live] {
        let session = open(&Location::path(&path), kind);
        let err = session
            .run(
                "CREATE (:Person {name: $name})",
                params(&[("name", text("Eve"))]),
                RunOptions::default(),
            )
            .wait()
            .expect_err("a write on a read-only session");
        assert!(
            matches!(
                err,
                SessionError::Rejected {
                    reason: Rejection::ReadOnly,
                    ..
                }
            ),
            "{kind:?}: {err:?}"
        );
        assert_eq!(count(&session, "MATCH (p:Person) RETURN count(p) AS n"), 5);
    }
    // Nothing reached the store.
    let session = open(&Location::path(&path), SessionKind::Snapshot);
    assert_eq!(count(&session, "MATCH (p:Person) RETURN count(p) AS n"), 5);
}

#[test]
fn a_timeout_stops_a_statement() {
    let session = open(&Location::Memory, SessionKind::Snapshot);
    let limit = Duration::from_millis(200);
    let started = Instant::now();
    let err = session
        .run(
            ENDLESS,
            Params::new(),
            RunOptions {
                timeout: Some(limit),
                ..RunOptions::default()
            },
        )
        .wait()
        .expect_err("the statement times out");
    assert_eq!(err, SessionError::TimedOut { limit });
    assert!(started.elapsed() < PATIENCE, "took {:?}", started.elapsed());

    // The session is still usable.
    assert_eq!(count(&session, "RETURN 7 AS n"), 7);
}

#[test]
fn a_row_limit_keeps_only_that_many_rows() {
    let session = open(&Location::Memory, SessionKind::Snapshot);
    let result = session
        .run(
            "UNWIND range(1, $n) AS x RETURN x",
            params(&[("n", Value::Integer(50))]),
            RunOptions {
                row_limit: Some(10),
                ..RunOptions::default()
            },
        )
        .wait()
        .expect("run");
    assert_eq!(result.rows.len(), 10);
    assert_eq!(result.rows[9], [Value::Integer(10)]);
    assert!(result.truncated);
    assert_eq!((result.kept_rows, result.total_rows), (10, 50));

    let all = session
        .run(
            "UNWIND range(1, $n) AS x RETURN x",
            params(&[("n", Value::Integer(50))]),
            RunOptions {
                row_limit: None,
                ..RunOptions::default()
            },
        )
        .wait()
        .expect("run");
    assert_eq!(all.rows.len(), 50);
    assert!(!all.truncated);
}

/// The other half of the locked-store test. When the environment variable
/// names a store, this opens it as its writer, says so on stdout, and holds
/// it until its stdin closes. Run on its own it does nothing.
#[test]
fn writer_process_helper() {
    let Some(path) = std::env::var_os(WRITER_ENV) else {
        return;
    };
    let path = path.into_string().expect("UTF-8 path");
    let db = relate::Database::open(&path).expect("open the store as its writer");
    let mut out = std::io::stdout();
    writeln!(out, "{WRITER_READY}").expect("write to stdout");
    out.flush().expect("flush stdout");
    let mut rest = Vec::new();
    let _ = std::io::stdin().read_to_end(&mut rest);
    drop(db);
}

const WRITER_ENV: &str = "RELATITOR_TEST_HOLD_WRITER";
const WRITER_READY: &str = "RELATITOR WRITER READY";

/// A writer process that holds a store until it is dropped.
struct WriterProcess(std::process::Child);

impl WriterProcess {
    /// Starts this test binary again, running only the helper above.
    fn hold(path: &Path) -> Self {
        let mut child = Command::new(std::env::current_exe().expect("test binary"))
            .args([
                "writer_process_helper",
                "--exact",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(WRITER_ENV, path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("start the writer process");
        let stdout = child.stdout.take().expect("piped stdout");
        let (ready, is_ready) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                // The test harness may print the test's name on the same line.
                if line.contains(WRITER_READY) {
                    let _ = ready.send(());
                }
            }
        });
        let mut writer = Self(child);
        if is_ready.recv_timeout(PATIENCE).is_err() {
            let status = writer.0.try_wait();
            panic!("the writer process did not take the store: {status:?}");
        }
        writer
    }
}

impl Drop for WriterProcess {
    fn drop(&mut self) {
        // Closing stdin lets the writer go; kill it if it does not.
        drop(self.0.stdin.take());
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = self.0.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Opens `location` on another thread, so a hang fails the test.
fn open_within_patience(location: Location) -> Result<Session, SessionError> {
    let (sent, received) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = sent.send(Session::open_snapshot(&RelateEngine, &location));
    });
    received
        .recv_timeout(PATIENCE)
        .expect("opening a locked store must not hang")
}

#[test]
fn a_bundle_held_by_a_writer_process_is_locked() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let path = dir.path().join("people.rl");
    build_people(&path);
    check_locked(&path);
}

fn check_locked(path: &Path) {
    let writer = WriterProcess::hold(path);
    let started = Instant::now();
    let err = open_within_patience(Location::path(path)).expect_err("the bundle is locked");
    assert_eq!(
        err,
        SessionError::Locked {
            path: path.to_path_buf()
        }
    );
    assert!(started.elapsed() < PATIENCE);
    drop(writer);

    // Once the writer has gone the bundle opens.
    let session = open_within_patience(Location::path(path)).expect("open after the writer");
    drop(session);
}

#[test]
fn a_running_statement_can_be_cancelled() {
    let session = open(&Location::Memory, SessionKind::Snapshot);
    let mut pending = session.run(ENDLESS, Params::new(), no_limits());
    // `run` returned while the statement runs on the session's thread.
    std::thread::sleep(Duration::from_millis(100));
    assert!(!pending.is_done(), "the statement should still be running");
    let started = Instant::now();
    pending.cancel();
    let result = pending
        .wait_timeout(PATIENCE)
        .expect("a cancelled statement stops");
    assert_eq!(result.expect_err("cancelled"), SessionError::Cancelled);
    assert!(started.elapsed() < PATIENCE);

    // The session is still usable.
    assert_eq!(count(&session, "RETURN 3 AS n"), 3);
}

#[test]
fn a_queued_statement_that_is_cancelled_never_runs() {
    let session = open(&Location::Memory, SessionKind::Snapshot);
    let first = session.run(ENDLESS, Params::new(), no_limits());
    let second = session.run("RETURN 1 AS n", Params::new(), no_limits());
    second.cancel();
    first.cancel();
    assert_eq!(first.wait().unwrap_err(), SessionError::Cancelled);
    assert_eq!(second.wait().unwrap_err(), SessionError::Cancelled);
}

#[test]
fn closing_a_session_stops_its_statements_and_releases_the_store() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let path = dir.path().join("people.rl");
    build_people(&path);
    let session = open(&Location::path(&path), SessionKind::Snapshot);
    let running = session.run(ENDLESS, Params::new(), no_limits());
    let queued = session.run("RETURN 1 AS n", Params::new(), no_limits());
    // Give the first statement time to start.
    std::thread::sleep(Duration::from_millis(200));
    drop(session);
    // Stopped while running; on a slow machine it may not have started, and
    // then it is refused as closed. Either way it does not run on.
    let first = running.wait().unwrap_err();
    assert!(
        matches!(first, SessionError::Cancelled | SessionError::Closed),
        "{first:?}"
    );
    assert_eq!(queued.wait().unwrap_err(), SessionError::Closed);

    // The store is released: another process can take its writer lease.
    drop(WriterProcess::hold(&path));
}

#[test]
fn statements_run_in_the_namespace_the_options_name() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let path = dir.path().join("people");
    build_people(&path);
    let session = open(&Location::path(&path), SessionKind::Snapshot);
    let in_namespace = |namespace| RunOptions {
        namespace,
        ..RunOptions::default()
    };
    let data = session
        .run(
            "MATCH (n) RETURN count(n) AS n",
            Params::new(),
            in_namespace(Namespace::Data),
        )
        .wait()
        .expect("data namespace");
    assert_eq!(data.rows, [[Value::Integer(5)]]);

    // The system namespace holds no data, only administration.
    let system = session
        .run(
            "SHOW DATABASES YIELD name RETURN name",
            Params::new(),
            in_namespace(Namespace::System),
        )
        .wait()
        .expect("system namespace");
    assert!(!system.rows.is_empty());
    let err = session
        .run(
            "MATCH (n) RETURN count(n) AS n",
            Params::new(),
            in_namespace(Namespace::System),
        )
        .wait()
        .expect_err("the system namespace has no graph");
    assert!(matches!(err, SessionError::Rejected { .. }), "{err:?}");

    // The ontology namespace is visible because sessions opt in to the
    // ontology preview (ADR-0035): switching to it is accepted, and Cypher
    // there is refused because it is read only through `db.ontology.*`.
    let ontologies = session
        .run(
            "MATCH (n) RETURN count(n) AS n",
            Params::new(),
            in_namespace(Namespace::Ontologies),
        )
        .wait()
        .expect_err("the ontology namespace is not queried with MATCH");
    let SessionError::Rejected { code, .. } = &ontologies else {
        panic!("expected a rejection, got {ontologies:?}");
    };
    assert_eq!(
        code.as_deref(),
        Some("Neo.ClientError.Statement.SemanticError")
    );

    // Without the preview the namespace does not exist at all.
    let hidden = Session::open(
        &RelateEngine,
        &Location::path(&path),
        OpenConfig::new(SessionKind::Snapshot).with_ontology_preview(false),
    )
    .expect("open without the preview");
    let err = hidden
        .run(
            "MATCH (n) RETURN count(n) AS n",
            Params::new(),
            in_namespace(Namespace::Ontologies),
        )
        .wait()
        .expect_err("no ontology namespace without the preview");
    assert_ne!(err, ontologies);

    // Back to the data.
    assert_eq!(count(&session, "MATCH (n) RETURN count(n) AS n"), 5);
}

#[test]
fn explain_plans_without_running() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let path = dir.path().join("people");
    build_people(&path);
    let session = open(&Location::path(&path), SessionKind::Snapshot);

    let read = session
        .explain(
            "MATCH (a:Person), (b:Person) WHERE a.age > $min RETURN a.name, b.name LIMIT 5",
            params(&[("min", Value::Integer(30))]),
        )
        .wait()
        .expect("explain a read");
    assert_eq!(read.query_kind, QueryKind::Read);
    assert!(
        !read.notifications.is_empty(),
        "a disconnected pattern carries a notification"
    );

    // A write is planned on a read-only session, and nothing changes.
    let write = session
        .explain(
            "CREATE (:Person {name: $name})",
            params(&[("name", text("Eve"))]),
        )
        .wait()
        .expect("explain a write");
    assert_eq!(write.query_kind, QueryKind::Write);
    assert_eq!(count(&session, "MATCH (p:Person) RETURN count(p) AS n"), 5);
}

/// Issue #192: Explain plans in the namespace it is given, the one Run would
/// use. In Relate 1.6.0 neither the system namespace nor the ontology
/// namespace can be read with `MATCH`, so no label exists only there; the
/// test shows the namespace decides the plan the other way round: `Person`,
/// which only the data namespace holds, is planned there with no warning,
/// and refused in each other namespace with the error Run gives there.
#[test]
fn explain_plans_in_the_namespace_it_is_given() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let path = dir.path().join("people");
    build_people(&path);
    // Sessions open with the ontology preview on (ADR-0035).
    let session = open(&Location::path(&path), SessionKind::Snapshot);
    let statement = "MATCH (p:Person) RETURN count(p) AS n";
    let unknown_label = |notifications: &[relatitor_core::result::Notification]| {
        notifications
            .iter()
            .any(|n| n.code.ends_with("UnknownLabelWarning"))
    };

    for namespace in [Namespace::System, Namespace::Ontologies] {
        let explained = session
            .explain_in(statement, Params::new(), namespace)
            .wait()
            .expect_err("no graph to plan against outside the data namespace");
        let ran = session
            .run(
                statement,
                Params::new(),
                RunOptions {
                    namespace,
                    ..RunOptions::default()
                },
            )
            .wait()
            .expect_err("no graph to run against outside the data namespace");
        assert_eq!(explained, ran, "Run and Explain agree in {namespace:?}");
        assert!(
            matches!(explained, SessionError::Rejected { .. }),
            "{explained:?}"
        );
    }

    // The last statement ran in the ontology namespace. Explain in the data
    // namespace, and `explain`, which names it, switch back.
    let data = session
        .explain_in(statement, Params::new(), Namespace::Data)
        .wait()
        .expect("plans in the data namespace");
    assert!(!unknown_label(&data.notifications), "{data:?}");
    session
        .explain_in(statement, Params::new(), Namespace::System)
        .wait()
        .expect_err("plans in the system namespace again");
    let default = session
        .explain(statement, Params::new())
        .wait()
        .expect("explain plans in the data namespace");
    assert!(!unknown_label(&default.notifications), "{default:?}");

    // A label the data namespace does not hold warns there, so the absence
    // of the warning above is `Person` being found.
    let unknown = session
        .explain_in(
            "MATCH (p:Nobody) RETURN count(p) AS n",
            Params::new(),
            Namespace::Data,
        )
        .wait()
        .expect("plans an unknown label");
    assert!(unknown_label(&unknown.notifications), "{unknown:?}");
    assert_eq!(count(&session, statement), 5);
}

#[test]
fn an_invalid_statement_is_rejected() {
    let session = open(&Location::Memory, SessionKind::Snapshot);
    let err = session
        .run("MATCH (n RETURN n", Params::new(), RunOptions::default())
        .wait()
        .expect_err("a syntax error");
    let SessionError::Rejected { reason, code, .. } = err else {
        panic!("expected a rejection, got {err:?}");
    };
    assert_eq!(reason, Rejection::Invalid);
    assert_eq!(
        code.as_deref(),
        Some("Neo.ClientError.Statement.SyntaxError")
    );
}

#[test]
fn a_missing_store_is_not_found_and_not_created() {
    let dir = tempfile::tempdir().expect("temporary directory");
    for name in ["missing", "missing.rl"] {
        let path = dir.path().join(name);
        let err = Session::open_snapshot(&RelateEngine, &Location::path(&path)).unwrap_err();
        assert_eq!(err, SessionError::NotFound { path: path.clone() });
        assert!(!path.exists());
    }
}

/// Issue #282: something at the path that is not a store is told apart from
/// nothing at all. The engine reports these by message only, so this test
/// matches Relate 1.6.0's text through `NO_STORE_MESSAGES` in
/// `engine/embedded.rs`, and is re-run on an engine upgrade (ADR-0045).
#[test]
fn a_path_that_is_not_a_store_says_so() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let junk = dir.path().join("damaged.rl");
    // 4 KiB with no `.rl` magic: "not a Relate .rl bundle (missing magic …)".
    std::fs::write(&junk, vec![0x5a_u8; 4096]).expect("write a junk file");
    let blank = dir.path().join("blank.rl");
    std::fs::write(&blank, b"").expect("write an empty file");
    let text = dir.path().join("notes.txt");
    std::fs::write(&text, b"hello").expect("write a text file");
    // "read-only open requires an existing database", as for a missing path.
    let empty = dir.path().join("empty");
    std::fs::create_dir(&empty).expect("create a folder");
    let papers = dir.path().join("papers");
    std::fs::create_dir(&papers).expect("create a folder");
    std::fs::write(papers.join("readme.txt"), b"not a store").expect("write a text file");

    for path in [&junk, &blank, &text, &empty, &papers] {
        let err = Session::open_snapshot(&RelateEngine, &Location::path(path)).unwrap_err();
        assert_eq!(
            err,
            SessionError::NotAStore {
                path: path.to_path_buf()
            }
        );
        assert!(err.to_string().ends_with("is not a Relate store"), "{err}");
    }
    // Nothing was written into the folders that are not stores.
    assert_eq!(std::fs::read_dir(&empty).unwrap().count(), 0);
    assert_eq!(std::fs::read_dir(&papers).unwrap().count(), 1);
    assert_eq!(std::fs::read(&junk).unwrap(), vec![0x5a_u8; 4096]);

    // Nothing at the path is still not found.
    for name in ["missing", "missing.rl"] {
        let path = dir.path().join(name);
        let err = Session::open_snapshot(&RelateEngine, &Location::path(&path)).unwrap_err();
        assert_eq!(err, SessionError::NotFound { path });
    }
}

/// Issue #163: a store that is damaged opens as a storage failure
/// (`SessionError::Io`), not as `NotFound` or `NotAStore`. The engine reports
/// damage by message only and none of them match `NO_STORE_MESSAGES`, so this
/// pins that outcome; it is re-run on an engine upgrade (ADR-0045).
#[test]
fn a_damaged_store_is_a_storage_failure() {
    fn truncate(path: &Path, len: u64) {
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap_or_else(|error| panic!("open {}: {error}", path.display()));
        file.set_len(len)
            .unwrap_or_else(|error| panic!("truncate {}: {error}", path.display()));
    }

    fn parquet_parts(root: &Path) -> Vec<std::path::PathBuf> {
        let mut out = Vec::new();
        let mut queue = vec![root.to_path_buf()];
        while let Some(dir) = queue.pop() {
            for entry in std::fs::read_dir(&dir).expect("read store directory") {
                let path = entry.expect("store entry").path();
                if path.is_dir() {
                    queue.push(path);
                } else if path.extension().is_some_and(|ext| ext == "parquet") {
                    out.push(path);
                }
            }
        }
        out
    }

    let dir = tempfile::tempdir().expect("temporary directory");

    // A `.rl` bundle cut to half its length: `.rl file_pages outside physical
    // file`.
    let bundle = dir.path().join("people.rl");
    build_people(&bundle);
    let len = std::fs::metadata(&bundle).expect("bundle metadata").len();
    assert!(len > 128, "bundle too small to truncate: {len}");
    truncate(&bundle, len / 2);
    let err = Session::open_snapshot(&RelateEngine, &Location::path(&bundle)).unwrap_err();
    assert!(
        matches!(err, SessionError::Io { .. }),
        "truncated .rl bundle opened as {err:?}"
    );

    // A directory store with a cut `manifest.json`: `EOF while parsing a
    // value`.
    let store = dir.path().join("damaged-manifest");
    build_people(&store);
    let manifest = store.join("manifest.json");
    let len = std::fs::metadata(&manifest)
        .expect("manifest metadata")
        .len();
    assert!(len > 8, "manifest too small to truncate: {len}");
    truncate(&manifest, len / 2);
    let err = Session::open_snapshot(&RelateEngine, &Location::path(&store)).unwrap_err();
    assert!(
        matches!(err, SessionError::Io { .. }),
        "damaged manifest opened as {err:?}"
    );

    // A directory store with a cut parquet part: `invalid or out-of-bounds
    // footer magic`.
    let store = dir.path().join("damaged-part");
    build_people(&store);
    let parts = parquet_parts(&store);
    assert!(
        !parts.is_empty(),
        "a directory store should hold parquet parts"
    );
    let part = &parts[0];
    let len = std::fs::metadata(part).expect("part metadata").len();
    assert!(len > 8, "part too small to truncate: {len}");
    truncate(part, len / 2);
    let err = Session::open_snapshot(&RelateEngine, &Location::path(&store)).unwrap_err();
    assert!(
        matches!(err, SessionError::Io { .. }),
        "damaged part opened as {err:?}"
    );
}

#[test]
fn a_store_newer_than_the_engine_names_both_versions() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let path = dir.path().join("future");
    std::fs::create_dir(&path).expect("create the store folder");
    // A manifest from a future engine: a snapshot format this one cannot read.
    std::fs::write(
        path.join("manifest.json"),
        br#"{"format_version":9999,"next_node_id":0,"next_rel_id":0}"#,
    )
    .expect("write the manifest");
    let err = Session::open_snapshot(&RelateEngine, &Location::path(&path)).unwrap_err();
    assert_eq!(
        err,
        SessionError::FormatTooNew {
            store_format: 9999,
            engine_version: ENGINE_VERSION.to_owned(),
        }
    );
    let message = err.to_string();
    assert!(
        message.contains("9999") && message.contains(ENGINE_VERSION),
        "{message}"
    );
}

#[test]
fn live_is_for_directory_stores() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let bundle = dir.path().join("people.rl");
    build_people(&bundle);
    for location in [Location::path(&bundle), Location::Memory] {
        let err = Session::open(&RelateEngine, &location, OpenConfig::new(SessionKind::Live))
            .unwrap_err();
        assert!(
            matches!(err, SessionError::Unsupported { .. }),
            "{location}: {err:?}"
        );
    }
}

#[test]
fn a_live_session_sees_a_writers_commits() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let path = dir.path().join("people");
    build_people(&path);
    let writer = relate::Database::open(path.to_str().expect("UTF-8")).expect("open the writer");
    let live = open(&Location::path(&path), SessionKind::Live);
    let snapshot = open(&Location::path(&path), SessionKind::Snapshot);

    writer
        .connect()
        .expect("connect the writer")
        .query("CREATE (:Person {name: 'Eve'})")
        .expect("write");

    let deadline = Instant::now() + PATIENCE;
    while count(&live, "MATCH (p:Person) RETURN count(p) AS n") != 6 {
        assert!(Instant::now() < deadline, "the live session never saw it");
        std::thread::sleep(Duration::from_millis(50));
    }
    // The snapshot does not move.
    assert_eq!(count(&snapshot, "MATCH (p:Person) RETURN count(p) AS n"), 5);
}

#[test]
fn describes_a_store_without_opening_it() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let path = dir.path().join("people");
    build_people(&path);
    // A writer holds the store; describing it still works.
    let _writer = relate::Database::open(path.to_str().expect("UTF-8")).expect("open the writer");
    let store = RelateEngine
        .describe(&Location::path(&path))
        .expect("describe");
    assert_eq!(store.form, StoreForm::Directory);
    assert_eq!(store.snapshot_format, Some(SnapshotFormat::Parquet));

    let memory = RelateEngine.describe(&Location::Memory).expect("describe");
    assert_eq!(memory.form, StoreForm::Memory);
    assert_eq!(memory.snapshot_format, None);
    assert_eq!(RelateEngine.version(), ENGINE_VERSION);
}

#[test]
fn describes_and_opens_a_markdown_vault() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let path = dir.path().join("vault");
    {
        let db = relate::Database::open_with(
            path.to_str().expect("UTF-8"),
            relate::OpenOptions {
                snapshot_codec: Some(relate::SnapshotCodecKind::Markdown),
                ..Default::default()
            },
        )
        .expect("create a vault");
        db.connect()
            .expect("connect")
            .query("CREATE (:Note {title: 'First'})")
            .expect("write a note");
        db.checkpoint().expect("checkpoint");
    }
    let session = open(&Location::path(&path), SessionKind::Snapshot);
    assert_eq!(session.store().form, StoreForm::MarkdownVault);
    assert_eq!(
        session.store().snapshot_format,
        Some(SnapshotFormat::Markdown)
    );
    assert_eq!(count(&session, "MATCH (n:Note) RETURN count(n) AS n"), 1);
    let editor = session
        .enter_edit()
        .expect("a bootstrapped vault is editable");
    let reader = editor.leave_edit().unwrap();
    assert_eq!(count(&reader, "MATCH (n:Note) RETURN count(n) AS n"), 1);
}

#[test]
fn a_node_cannot_be_a_parameter() {
    let session = open(&Location::Memory, SessionKind::Snapshot);
    let node = Value::Node(relatitor_core::result::Node {
        id: 1,
        labels: vec![],
        properties: Default::default(),
    });
    let err = session
        .run(
            "RETURN $n AS n",
            params(&[("n", node)]),
            RunOptions::default(),
        )
        .wait()
        .unwrap_err();
    assert!(
        matches!(
            err,
            SessionError::Rejected {
                reason: Rejection::Invalid,
                code: None,
                ..
            }
        ),
        "{err:?}"
    );
}

#[test]
fn every_parameter_type_reaches_the_engine_and_comes_back() {
    use relatitor_core::result::{
        Date, DateTime, Duration as CypherDuration, LocalDateTime, LocalTime, Point, Time, Uuid,
        Vector,
    };
    let date = Date {
        year: 2024,
        month: 2,
        day: 29,
    };
    let time = LocalTime {
        hour: 13,
        minute: 45,
        second: 7,
        nanosecond: 250_000_000,
    };
    let values = [
        Value::Null,
        Value::Boolean(true),
        Value::Integer(-7),
        Value::Float(2.5),
        text("Grace"),
        Value::Bytes(vec![0, 1, 254, 255]),
        Value::List(vec![Value::Integer(1), text("two")]),
        Value::Map([("k".to_owned(), Value::Integer(1))].into()),
        Value::Point(Point {
            srid: Point::SRID_WGS84,
            x: 2.35,
            y: 48.85,
            z: None,
        }),
        Value::Date(date),
        Value::LocalTime(time),
        Value::Time(Time {
            time,
            offset_seconds: 3600,
        }),
        Value::LocalDateTime(LocalDateTime { date, time }),
        Value::DateTime(DateTime {
            date,
            time,
            offset_seconds: -18_000,
            zone: None,
        }),
        Value::Duration(CypherDuration {
            months: 14,
            days: 3,
            seconds: 3_661,
            nanoseconds: 5,
        }),
        Value::Uuid(Uuid(0x0123_4567_89ab_cdef_0123_4567_89ab_cdef)),
        Value::Vector(Vector::float32(&[0.5, -1.0, 2.0])),
    ];
    let session = open(&Location::Memory, SessionKind::Snapshot);
    for value in values {
        let result = session
            .run(
                "RETURN $value AS value",
                params(&[("value", value.clone())]),
                RunOptions::default(),
            )
            .wait()
            .unwrap_or_else(|err| panic!("{value:?}: {err}"));
        assert_eq!(result.rows, [[value.clone()]], "{value:?}");
    }
}

// The fixtures, when they have been built.

const FIXTURES: [&str; 5] = ["basic", "typed", "vectors", "document", "ontology"];

#[test]
fn fixtures_open_as_directory_and_bundle_and_run_parameterized_queries() {
    let readme = std::fs::read_to_string(support::fixtures_dir().join("README.md"))
        .expect("read fixtures/README.md");
    let counts = support::readme_counts(&readme);
    for name in FIXTURES {
        let expected = counts
            .iter()
            .find(|row| row.name == name)
            .expect("the README lists the fixture");
        for (path, form) in [
            (support::fixture(name), StoreForm::Directory),
            (support::fixture_rl(name), StoreForm::Bundle),
        ] {
            let Some(path) = path else { continue };
            let session = open(&Location::path(&path), SessionKind::Snapshot);
            assert_eq!(session.store().form, form, "{}", path.display());
            let result = session
                .run(
                    "MATCH (n) WHERE size(labels(n)) >= $min RETURN count(n) AS n",
                    params(&[("min", Value::Integer(0))]),
                    RunOptions::default(),
                )
                .wait()
                .expect("count nodes");
            assert_eq!(
                result.rows,
                [[Value::Integer(
                    i64::try_from(expected.nodes).expect("small count")
                )]],
                "{}",
                path.display()
            );
            let rels = session
                .run(
                    "MATCH ()-[r]->() WHERE type(r) <> $none RETURN count(r) AS n",
                    params(&[("none", text(""))]),
                    RunOptions::default(),
                )
                .wait()
                .expect("count relationships");
            assert_eq!(
                rels.rows,
                [[Value::Integer(
                    i64::try_from(expected.relationships).expect("small count")
                )]],
                "{}",
                path.display()
            );
        }
    }
}

#[test]
fn the_ontology_fixture_is_readable_through_the_preview() {
    let Some(path) = support::fixture("ontology") else {
        return;
    };
    let session = open(&Location::path(&path), SessionKind::Snapshot);
    let result = session
        .run(
            "CALL db.ontology.get()",
            Params::new(),
            RunOptions::default(),
        )
        .wait()
        .expect("read the stored ontology");
    assert!(!result.rows.is_empty());
}

#[test]
fn a_fixture_bundle_held_by_a_writer_process_is_locked() {
    let Some(fixture) = support::fixture_rl("basic") else {
        return;
    };
    // Never write to a fixture: hold a copy.
    let dir = tempfile::tempdir().expect("temporary directory");
    let path = dir.path().join("basic.rl");
    std::fs::copy(&fixture, &path).expect("copy the fixture");
    check_locked(&path);
}

#[test]
fn the_engine_refuses_a_writer_built_outside_the_core() {
    // `Engine::open` is public. A writer configuration built outside the
    // core has no grant, so the engine refuses it as `Session::open` does
    // (ADR-0006).
    let dir = tempfile::tempdir().expect("temporary directory");
    let path = dir.path().join("people");
    build_people(&path);
    let store = RelateEngine
        .describe(&Location::path(&path))
        .expect("describe the store");
    for config in [
        OpenConfig::new(SessionKind::Writer),
        OpenConfig::new(SessionKind::Writer).with_safe_mode(false),
        {
            let mut changed = OpenConfig::new(SessionKind::Snapshot);
            changed.kind = SessionKind::Writer;
            changed
        },
    ] {
        let Err(err) = RelateEngine.open(&store, config) else {
            panic!("a writer opened without the grant: {config:?}");
        };
        assert!(matches!(err, SessionError::Unsupported { .. }), "{err:?}");
    }
    // The refusal took no lease: a snapshot still opens.
    open(&Location::path(&path), SessionKind::Snapshot);
}

#[path = "sessions/safe_mode.rs"]
mod safe_mode;

#[test]
fn the_editor_keeps_its_directory_reader_when_another_process_holds_the_lease() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("people");
    build_people(&path);
    let reader = open(&Location::path(&path), SessionKind::Snapshot);
    let writer = WriterProcess::hold(&path);
    let (sent, received) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = sent.send(reader.enter_edit());
    });
    let refusal = received
        .recv_timeout(PATIENCE)
        .expect("editing must not hang")
        .unwrap_err();
    assert_eq!(refusal.reason, SessionError::Locked { path });
    let reader = refusal.reader.unwrap();
    assert_eq!(reader.kind(), SessionKind::Snapshot);
    assert_eq!(count(&reader, "MATCH (n:Person) RETURN count(n)"), 5);
    drop(writer);
    let editor = reader.enter_edit().unwrap();
    assert_eq!(editor.kind(), SessionKind::Writer);
    assert_eq!(editor.leave_edit().unwrap().kind(), SessionKind::Snapshot);
}

#[test]
#[cfg(unix)]
fn editor_refuses_a_replaced_bundle_or_directory_and_keeps_the_reader() {
    for name in ["people.rl", "people"] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        build_people(&path);
        let reader = open(&Location::path(&path), SessionKind::Snapshot);
        let old = dir.path().join(format!("original-{name}"));
        std::fs::rename(&path, &old).unwrap();
        // A different, valid database with no Person rows.
        {
            let replacement = relate::Database::open(path.to_str().unwrap()).unwrap();
            replacement
                .connect()
                .unwrap()
                .query("CREATE (:Other)")
                .unwrap();
            replacement.checkpoint().unwrap();
        }
        let refusal = reader.enter_edit().unwrap_err();
        assert!(matches!(refusal.reason, SessionError::Unsupported { .. }));
        let reader = refusal.reader.unwrap();
        assert_eq!(reader.kind(), SessionKind::Snapshot);
        assert_eq!(count(&reader, "MATCH (n:Person) RETURN count(n)"), 5);
        drop(WriterProcess::hold(&path));
    }
}

#[test]
#[cfg(unix)]
fn editor_checks_the_store_behind_a_symlink() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("first.rl");
    let second = dir.path().join("second.rl");
    let link = dir.path().join("current.rl");
    build_people(&first);
    build_people(&second);
    std::os::unix::fs::symlink(&first, &link).unwrap();
    let reader = open(&Location::path(&link), SessionKind::Snapshot);
    let reader = reader.enter_edit().unwrap().leave_edit().unwrap();
    let next = dir.path().join("next.rl");
    std::os::unix::fs::symlink(&second, &next).unwrap();
    std::fs::rename(next, &link).unwrap();
    let refusal = reader.enter_edit().unwrap_err();
    assert!(matches!(refusal.reason, SessionError::Unsupported { .. }));
    assert_eq!(refusal.reader.unwrap().kind(), SessionKind::Snapshot);
    drop(WriterProcess::hold(&second));
}

#[test]
fn the_editor_releases_a_fixture_copy_and_restores_the_snapshot() {
    let Some(fixture) = support::fixture_rl("basic") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("basic.rl");
    std::fs::copy(fixture, &path).unwrap();
    let reader = open(&Location::path(&path), SessionKind::Snapshot);
    let editor = reader.enter_edit().unwrap();
    assert_eq!(editor.kind(), SessionKind::Writer);
    assert!(matches!(
        relate::Database::open(path.to_str().unwrap()),
        Err(relate::Error::Locked(_))
    ));
    let reader = editor.leave_edit().unwrap();
    assert_eq!(reader.kind(), SessionKind::Snapshot);
    drop(reader);
    drop(WriterProcess::hold(&path));
}

#[test]
fn a_directory_returns_to_following_live_after_editing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("people");
    build_people(&path);
    let reader = open(&Location::path(&path), SessionKind::Live);
    let editor = reader.enter_edit().unwrap();
    assert_eq!(editor.kind(), SessionKind::Writer);
    assert!(matches!(
        relate::Database::open(path.to_str().unwrap()),
        Err(relate::Error::Locked(_))
    ));
    let reader = editor.leave_edit().unwrap();
    assert_eq!(reader.kind(), SessionKind::Live);
    drop(WriterProcess::hold(&path));
}

#[test]
fn an_editor_releases_the_writer_if_its_owner_unwinds() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("people");
    build_people(&path);
    let reader = open(&Location::path(&path), SessionKind::Snapshot);
    let editor = reader.enter_edit().unwrap();
    let task = std::thread::spawn(move || {
        let _lease = editor;
        panic!("simulate a UI owner unwinding");
    });
    assert!(task.join().is_err());
    drop(WriterProcess::hold(&path));
}
