//! Issue #130: the open-database workspace, with real stores.
//!
//! The fixture tests open `basic` and `typed` read-only (`fixtures/README.md`);
//! CI builds the fixtures and requires them. The release test builds its own
//! small `.rl` store in a temporary folder, so it needs no fixture, and checks
//! the store is released the strict way: another process takes its writer lease.

mod support;

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use relatitor_core::engine::RelateEngine;
use relatitor_core::result::Value;
use relatitor_core::session::{Location, Params, RunOptions, Session, SessionError};
use relatitor_core::shell::{
    DatabaseId, DatabaseRef, DatabaseTab, OpenState, Route, Selected, Workspace, open_session,
};

/// Long enough for any open in these tests, short enough that a hang fails.
const PATIENCE: Duration = Duration::from_secs(60);

/// Opens `path` the way the app does: begin, open the session, finish.
fn open(workspace: &mut Workspace, path: &Path) -> DatabaseId {
    let database = DatabaseRef::from_path(path);
    let id = workspace.begin_open(database.clone());
    assert_eq!(workspace.get(id).unwrap().state(), &OpenState::Opening);
    let leftover = workspace.finish_open(id, open_session(&RelateEngine, &database));
    assert!(leftover.is_none());
    id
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

fn people(workspace: &Workspace, id: DatabaseId) -> i64 {
    let session = workspace
        .get(id)
        .unwrap()
        .session()
        .expect("an open session");
    count(session, "MATCH (p:Person) RETURN count(p) AS n")
}

#[test]
fn two_databases_keep_their_own_tab_and_selection() {
    let (Some(basic), Some(typed)) = (support::fixture("basic"), support::fixture("typed")) else {
        return;
    };
    let mut route = Route::new();
    let a = open(route.workspace_mut(), &basic);
    route.select_tab(DatabaseTab::Query);
    route.select(Some(Selected::Label("Person".into())));
    let b = open(route.workspace_mut(), &typed);
    assert_eq!(
        route.tab(),
        DatabaseTab::Overview,
        "a new database starts on Overview"
    );
    route.select_tab(DatabaseTab::Schema);
    route.select(Some(Selected::Node("event-1".into())));

    for (id, open_state) in route.workspace().iter().map(|db| (db.id(), db.state())) {
        assert_eq!(open_state, &OpenState::Open, "{id:?}");
    }
    assert!(route.workspace_mut().activate(a));
    assert_eq!(route.breadcrumb(), ["Fleet", "basic"]);
    assert_eq!(route.tab(), DatabaseTab::Query);
    assert_eq!(route.selection(), Some(&Selected::Label("Person".into())));
    assert_eq!(people(route.workspace(), a), 30);

    assert!(route.workspace_mut().activate(b));
    assert_eq!(route.breadcrumb(), ["Fleet", "typed"]);
    assert_eq!(route.tab(), DatabaseTab::Schema);
    assert_eq!(route.selection(), Some(&Selected::Node("event-1".into())));
    let typed_session = route.workspace().get(b).unwrap().session().unwrap();
    assert_eq!(
        count(typed_session, "MATCH (e:Event) RETURN count(e) AS n"),
        20
    );
}

#[test]
fn closing_a_fixture_releases_it_and_leaves_the_other_open() {
    for fixture in [support::fixture as fn(&str) -> _, support::fixture_rl] {
        let (Some(basic), Some(typed)) = (fixture("basic"), fixture("typed")) else {
            return;
        };
        let mut workspace = Workspace::new();
        let a = open(&mut workspace, &basic);
        let b = open(&mut workspace, &typed);
        workspace.activate(a);

        assert!(workspace.close(a));
        assert_eq!(workspace.active_id(), Some(b));
        assert_eq!(workspace.get(b).unwrap().state(), &OpenState::Open);

        // The store is released: it opens again, from scratch.
        let again = Session::open_snapshot(&RelateEngine, &Location::path(&basic))
            .unwrap_or_else(|err| panic!("{} did not open again: {err}", basic.display()));
        assert_eq!(count(&again, "MATCH (p:Person) RETURN count(p) AS n"), 30);
    }
}

#[test]
fn a_failed_open_leaves_the_other_database_untouched() {
    let Some(basic) = support::fixture("basic") else {
        return;
    };
    let dir = tempfile::tempdir().expect("temporary directory");
    let missing = dir.path().join("no-such-store");
    let not_a_store = dir.path().join("notes");
    std::fs::create_dir(&not_a_store).unwrap();
    std::fs::write(not_a_store.join("readme.txt"), "not a store").unwrap();

    let mut route = Route::new();
    let a = open(route.workspace_mut(), &basic);
    route.select_tab(DatabaseTab::Query);
    route.select(Some(Selected::Node("p1".into())));

    for bad in [&missing, &not_a_store] {
        let id = open(route.workspace_mut(), bad);
        let state = route.workspace().get(id).unwrap().state().clone();
        let OpenState::Failed(err) = state else {
            panic!("{} opened: {state:?}", bad.display());
        };
        assert!(!err.to_string().is_empty());
        assert!(route.workspace().get(id).unwrap().session().is_none());
        // The failed one shows, with its error, until it is closed.
        assert_eq!(route.workspace().active_id(), Some(id));
        assert!(route.workspace_mut().close(id));
    }
    // Opening the missing store wrote nothing there.
    assert!(!missing.exists());

    assert_eq!(route.workspace().active_id(), Some(a));
    assert_eq!(route.workspace().len(), 1);
    assert_eq!(route.tab(), DatabaseTab::Query);
    assert_eq!(route.selection(), Some(&Selected::Node("p1".into())));
    assert_eq!(people(route.workspace(), a), 30);
}

#[test]
fn a_missing_store_fails_as_not_found() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let missing = DatabaseRef::from_path(dir.path().join("gone.rl"));
    let err = open_session(&RelateEngine, &missing).expect_err("nothing is there");
    assert!(matches!(err, SessionError::NotFound { .. }), "{err:?}");
}

#[test]
fn a_session_that_arrives_after_close_is_handed_back() {
    let Some(basic) = support::fixture("basic") else {
        return;
    };
    let mut workspace = Workspace::new();
    let database = DatabaseRef::from_path(&basic);
    let id = workspace.begin_open(database.clone());
    assert!(workspace.close(id));
    let late = workspace.finish_open(id, open_session(&RelateEngine, &database));
    let late = late.expect("the late session comes back to be dropped");
    assert!(workspace.is_empty());
    drop(late);
}

#[test]
fn opening_a_store_that_is_open_shows_it() {
    let (Some(basic), Some(typed)) = (support::fixture("basic"), support::fixture("typed")) else {
        return;
    };
    let mut workspace = Workspace::new();
    let a = open(&mut workspace, &basic);
    let _b = open(&mut workspace, &typed);
    assert_eq!(workspace.begin_open(DatabaseRef::from_path(&basic)), a);
    assert_eq!(workspace.len(), 2);
    assert_eq!(workspace.active_id(), Some(a));
    assert_eq!(workspace.get(a).unwrap().state(), &OpenState::Open);
}

/// Builds a small store at `path` with the engine, writable, then releases it.
fn build_people(path: &Path) {
    let db = relate::Database::open(path.to_str().expect("temporary path is UTF-8"))
        .expect("create the store");
    let mut conn = db.connect().expect("connect");
    for name in ["Ada", "Grace", "Linus"] {
        conn.query_with_params(
            "CREATE (:Person {name: $name})",
            [("name".to_owned(), relate::Value::String(name.into()))].into(),
        )
        .expect("create a person");
    }
    db.checkpoint().expect("checkpoint");
}

/// A `.rl` file cannot be opened by a writer while any session reads it, so a
/// writer process that takes it shows the snapshot let it go. (A directory store
/// lets a writer in beside a snapshot, so it cannot show this.)
#[test]
fn close_releases_the_store_for_a_writer_process() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let path = dir.path().join("people.rl");
    build_people(&path);
    let mut workspace = Workspace::new();
    let id = open(&mut workspace, &path);
    assert_eq!(people(&workspace, id), 3);
    assert!(workspace.close(id));
    // Another process can take the writer lease at once.
    drop(WriterProcess::hold(&path));

    // And the two-step close the app uses releases it too.
    let id = open(&mut workspace, &path);
    let session = workspace.begin_close(id).expect("the open session");
    assert_eq!(workspace.get(id).unwrap().state(), &OpenState::Closing);
    std::thread::spawn(move || drop(session))
        .join()
        .expect("the session drops off this thread");
    workspace.finish_close(id);
    assert!(workspace.is_empty());
    drop(WriterProcess::hold(&path));
}

#[test]
fn writer_owner_does_not_claim_an_external_writer_or_a_replacement() {
    use relatitor_core::fleet::{Registry, Sources, Status};

    let dir = tempfile::tempdir().unwrap();
    let local = dir.path().join("exporter.rl");
    let other = dir.path().join("other").join("exporter.rl");
    std::fs::create_dir(other.parent().unwrap()).unwrap();
    build_people(&local);
    build_people(&other);
    let mut workspace = Workspace::new();
    let id = open(&mut workspace, &local);
    let editor = workspace
        .begin_session_change(id)
        .unwrap()
        .enter_edit()
        .unwrap();
    assert!(workspace.finish_open(id, Ok(editor)).is_none());
    let scan = |path: &Path| {
        let row = Registry::default()
            .scan(&Sources {
                recents: vec![path.to_owned()],
                ..Default::default()
            })
            .rows
            .pop()
            .unwrap();
        assert_eq!(row.status, Status::WriterActive);
        row
    };
    let before = scan(&local);
    assert_eq!(before.writer_owner(workspace.iter()).unwrap().id(), id);
    let _external = WriterProcess::hold(&other);
    let external = scan(&other);
    assert_eq!(before.name(), external.name());
    assert!(external.writer_owner(workspace.iter()).is_none());

    #[cfg(unix)]
    {
        std::fs::rename(&local, dir.path().join("moved.rl")).unwrap();
        std::fs::rename(&other, &local).unwrap();
        let replacement = scan(&local);
        assert!(!replacement.same_store(&before));
        assert!(replacement.writer_owner(workspace.iter()).is_none());
        assert!(before.refreshed(None).is_err());
    }
}

/// The other half of the release test. When the environment variable names a
/// store, this opens it as its writer, says so on stdout, and holds it until its
/// stdin closes. Run on its own it does nothing.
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
    /// Starts this test binary again, running only the helper above. Panics if
    /// it cannot take the store.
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
