//! Issue #3 spike: consume the Relate engine from Rust (ADR-0005, ADR-0006).
//!
//! These tests prove that `relatitor-core` can embed the engine through the
//! `relate` crate: open a store read-only, run `RETURN 1` and a parameterized
//! `MATCH`, read column types, plan with `EXPLAIN`, read store metadata without
//! opening, and switch the ontology preview on. Each test builds its own small
//! store in a temporary directory, so it never touches a database it did not
//! create. The findings are written up in `docs/architecture.md`, "Engine".

use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant};

use relate::{
    Database, Namespace, OpenMode, OpenOptions, PreviewFeature, PreviewFeatures, QueryResult,
    QueryType, Value,
};
use relate_storage::{StoreLayout, StoreSnapshot};
use relatitor_core::engine::ENGINE_VERSION;

/// The path as the engine's URI string. Temporary directories are UTF-8 here.
fn uri(path: &Path) -> &str {
    path.to_str().expect("temporary path is UTF-8")
}

fn params(pairs: &[(&str, Value)]) -> BTreeMap<String, Value> {
    pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), value.clone()))
        .collect()
}

fn text(value: &str) -> Value {
    Value::String(value.into())
}

/// The fixture: three people and two `KNOWS` relationships, written through a
/// writable open with parameters, then checkpointed so a cold metadata read
/// sees a Parquet manifest. The writer is dropped before the function returns,
/// which releases the writer lease.
fn build_people_store(uri: &str) {
    let db = Database::open(uri).expect("create the fixture store");
    let mut conn = db.connect().expect("connect to the fixture store");
    for (name, age) in [("Ada", 36), ("Grace", 45), ("Linus", 28)] {
        conn.query_with_params(
            "CREATE (:Person {name: $name, age: $age})",
            params(&[("name", text(name)), ("age", Value::Int(age))]),
        )
        .expect("create a person");
    }
    conn.query(
        "MATCH (a:Person {name: 'Ada'}), (g:Person {name: 'Grace'}), (l:Person {name: 'Linus'}) \
         CREATE (a)-[:KNOWS]->(g), (g)-[:KNOWS]->(l)",
    )
    .expect("connect the people");
    db.checkpoint().expect("checkpoint the fixture store");
}

/// Column `index` of every row, as strings.
fn strings(result: &QueryResult, index: usize) -> Vec<String> {
    result
        .rows
        .iter()
        .map(|row| match &row[index] {
            Value::String(s) => s.to_string(),
            other => panic!("expected a string, got {other:?}"),
        })
        .collect()
}

fn count(result: &QueryResult) -> i64 {
    match result.rows.as_slice() {
        [row] => match row.as_slice() {
            [Value::Int(n)] => *n,
            other => panic!("expected one integer, got {other:?}"),
        },
        other => panic!("expected one row, got {other:?}"),
    }
}

/// The acceptance test: a directory store opened read-only returns rows for
/// `RETURN 1` and for a parameterized `MATCH`, with column names and types.
#[test]
fn opens_a_directory_store_read_only_and_returns_rows() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let store = dir.path().join("people");
    build_people_store(uri(&store));

    let db = Database::open_read_only(uri(&store)).expect("open read-only");
    assert!(db.is_read_only());
    let mut conn = db.connect().expect("connect");

    let one = conn.query("RETURN 1 AS one").expect("RETURN 1");
    assert_eq!(one.header.columns, ["one"]);
    assert_eq!(one.header.column_types, ["INTEGER"]);
    assert_eq!(one.header.query_type, QueryType::Read);
    assert_eq!(one.rows, [[Value::Int(1)]]);

    let older = conn
        .query_with_params(
            "MATCH (p:Person) WHERE p.age > $min RETURN p.name AS name, p.age AS age ORDER BY name",
            params(&[("min", Value::Int(30))]),
        )
        .expect("parameterized MATCH");
    assert_eq!(older.header.columns, ["name", "age"]);
    assert_eq!(older.header.column_types, ["STRING", "INTEGER"]);
    assert_eq!(strings(&older, 0), ["Ada", "Grace"]);

    let knows = conn
        .query("MATCH (:Person)-[k:KNOWS]->(:Person) RETURN k")
        .expect("MATCH relationships");
    assert_eq!(knows.header.column_types, ["RELATIONSHIP"]);
    assert_eq!(knows.rows.len(), 2);
}

/// ADR-0006: a read-only open refuses every write and leaves the store as it was.
#[test]
fn a_read_only_open_refuses_writes() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let store = dir.path().join("people");
    build_people_store(uri(&store));

    let db = Database::open_read_only(uri(&store)).expect("open read-only");
    let mut conn = db.connect().expect("connect");
    assert!(conn.query("CREATE (:Person {name: 'Eve'})").is_err());
    assert!(db.checkpoint().is_err());
    let people = conn
        .query("MATCH (p:Person) RETURN count(p) AS n")
        .expect("count");
    assert_eq!(count(&people), 3);
}

/// A read-only open does not create a missing store.
#[test]
fn a_read_only_open_does_not_create_a_store() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let missing = dir.path().join("missing");
    assert!(Database::open_read_only(uri(&missing)).is_err());
    assert!(!missing.exists());
}

/// A `.rl` single-file bundle opens read-only once its writer has gone.
#[test]
fn opens_a_bundle_file_read_only() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let bundle = dir.path().join("people.rl");
    build_people_store(uri(&bundle));
    assert!(bundle.is_file());

    let db = Database::open_read_only(uri(&bundle)).expect("open the bundle read-only");
    let mut conn = db.connect().expect("connect");
    let people = conn
        .query("MATCH (p:Person) RETURN count(p) AS n")
        .expect("count");
    assert_eq!(count(&people), 3);
}

/// The in-memory store needs no path.
#[test]
fn opens_an_in_memory_store() {
    let db = Database::open(":memory:").expect("open :memory:");
    let mut conn = db.connect().expect("connect");
    let one = conn.query("RETURN 1 AS one").expect("RETURN 1");
    assert_eq!(one.rows, [[Value::Int(1)]]);
}

/// `--read-only=live`: a follower opened beside the writer sees its commits land.
#[test]
fn a_follower_sees_the_writers_commits() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let store = dir.path().join("people");
    build_people_store(uri(&store));

    let writer = Database::open(uri(&store)).expect("open the writer");
    let follower = Database::open_with(uri(&store), OpenOptions::with_mode(OpenMode::Follow))
        .expect("open a follower beside the writer");
    assert!(follower.is_read_only());
    assert!(follower.is_follower());

    let mut written = writer.connect().expect("connect the writer");
    written
        .query_with_params(
            "CREATE (:Person {name: $name, age: $age})",
            params(&[("name", text("Eve")), ("age", Value::Int(31))]),
        )
        .expect("write through the writer");

    let mut reader = follower.connect().expect("connect the follower");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let people = reader
            .query("MATCH (p:Person) RETURN count(p) AS n")
            .expect("count on the follower");
        if count(&people) == 4 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the follower did not see the commit"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// `EXPLAIN` plans without running, and returns the plan tree and notifications.
#[test]
fn explain_returns_a_plan_and_notifications() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let store = dir.path().join("people");
    build_people_store(uri(&store));

    let db = Database::open_read_only(uri(&store)).expect("open read-only");
    let mut conn = db.connect().expect("connect");

    let plan = conn
        .query("EXPLAIN MATCH (a:Person), (b:Person) RETURN a.name, b.name")
        .expect("EXPLAIN");
    assert!(plan.rows.is_empty(), "EXPLAIN runs nothing");
    assert!(plan.plan_root().is_some(), "EXPLAIN returns a plan tree");
    assert!(
        !plan.notifications().is_empty(),
        "a disconnected pattern carries a notification"
    );

    // EXPLAIN of a write plans it on a read-only store without running it.
    let write = conn
        .query("EXPLAIN CREATE (:Person)")
        .expect("EXPLAIN a write");
    assert_eq!(write.header.query_type, QueryType::Write);
}

/// What `relate info` prints, read cold: no open, no lock, no WAL replay.
#[test]
fn reads_store_metadata_without_opening() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let store = dir.path().join("people");
    build_people_store(uri(&store));

    // A writer holds the store while the metadata is read beside it.
    let _writer = Database::open(uri(&store)).expect("open the writer");

    let info = relate_storage::store_info_uri(uri(&store)).expect("cold store info");
    assert_eq!(info.layout, StoreLayout::NativeDir);
    assert!(info.total_bytes > 0);
    let StoreSnapshot::Parquet(manifest) = info.snapshot else {
        panic!("expected a Parquet manifest, got {:?}", info.snapshot);
    };
    let nodes: u64 = manifest.node_parts.iter().map(|part| part.rows).sum();
    let rels: u64 = manifest.rel_parts.iter().map(|part| part.rows).sum();
    assert_eq!((nodes, rels), (3, 2));
}

/// ADR-0035: the ontology preview is an opt-in at open, for this handle only.
#[test]
fn the_ontology_preview_is_switched_on_at_open() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let store = dir.path().join("people");
    build_people_store(uri(&store));

    let plain = Database::open_read_only(uri(&store)).expect("open without the preview");
    assert!(plain.connect_typed(Namespace::SystemOntologies).is_err());
    drop(plain);

    let options = OpenOptions {
        preview: PreviewFeatures::none().with_feature(PreviewFeature::Ontology),
        ..OpenOptions::with_mode(OpenMode::ReadOnly)
    };
    let db = Database::open_with(uri(&store), options).expect("open with the preview");
    assert!(db.connect_typed(Namespace::SystemOntologies).is_ok());
}

/// The version the app reports is the version Cargo resolved.
#[test]
fn engine_version_matches_the_lockfile() {
    // Git on Windows may check the lockfile out with CRLF line endings.
    let lock =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.lock"))
            .expect("read Cargo.lock")
            .replace("\r\n", "\n");
    for name in [
        "relate",
        "relate-model",
        "relate-storage",
        "relate-ontology",
        "relate-parser",
    ] {
        let entry = format!("name = \"{name}\"\nversion = \"{ENGINE_VERSION}\"\n");
        assert!(
            lock.contains(&entry),
            "Cargo.lock does not resolve {name} {ENGINE_VERSION}"
        );
    }
}
