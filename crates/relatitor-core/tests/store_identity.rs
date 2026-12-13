//! A store's identity from its metadata (issue #224). Relate 1.6.0 reports no
//! id for a store, so the identity is its canonical path, and every key saved
//! so far stays as it was. When a store reports an id, the id is the key, so
//! its preferences and history follow it when it is moved, and what was saved
//! under its path before is still found.
//!
//! Every test builds its stores and its settings folder in a temporary folder;
//! none touches the real config folder or keychain.

use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

use relate_storage::{Manifest, StoreInfo, StoreSnapshot};
use relatitor_core::query::history::{store_identity, store_identity_with};
use relatitor_core::settings::{
    ColourSlot, DatabaseGuardrails, DatabasePreferences, HistoryEntry, HistoryOutcome,
    RememberedRowLimit, SettingsStore, StoreIdentity,
};
use relatitor_core::shell::DatabaseRef;

/// Builds a small store at `path` with the embedded engine and checkpoints
/// it. The engine writes a directory, or a `.rl` file when the path ends in
/// `.rl`.
fn build_store(path: &Path) {
    let db = relate::Database::open(path.to_str().expect("temporary path is UTF-8"))
        .expect("create the store");
    let mut conn = db.connect().expect("connect");
    conn.query("CREATE (:Person {name: 'Ada'})-[:KNOWS]->(:Person {name: 'Grace'})")
        .expect("create two people");
    db.checkpoint().expect("checkpoint");
}

fn entry(statement: &str, at_ms: u64) -> HistoryEntry {
    HistoryEntry {
        statement: statement.into(),
        at: UNIX_EPOCH + Duration::from_millis(at_ms),
        duration: Duration::from_millis(12),
        rows: Some(1),
        outcome: HistoryOutcome::Succeeded,
        parameter_names: Vec::new(),
        parameter_values: None,
    }
}

fn preferences() -> DatabasePreferences {
    let mut prefs = DatabasePreferences::default();
    prefs
        .label_colours
        .assign("Person", ColourSlot::new(2).expect("a slot"));
    prefs.embedding_model = Some("all-minilm".into());
    prefs
}

fn guardrails() -> DatabaseGuardrails {
    DatabaseGuardrails {
        timeout: Some(Duration::from_secs(20)),
        safe_mode: Some(false),
        row_limit: Some(RememberedRowLimit::First(200)),
    }
}

/// What a cold read of the store's metadata holds, field by field. The
/// patterns name every field, so an engine that adds one (a store id, say)
/// stops this from compiling, and the upgrade looks at it (ADR-0045).
fn metadata_fields(path: &Path) -> Vec<String> {
    let StoreInfo {
        layout,
        snapshot,
        total_bytes,
        wal_segments,
    } = relate_storage::store_info(path).expect("read the store's metadata cold");
    let mut fields = vec![
        format!("layout {layout:?}"),
        format!("total_bytes {total_bytes}"),
        format!("wal_segments {wal_segments}"),
    ];
    match snapshot {
        StoreSnapshot::Parquet(Manifest {
            format_version,
            next_node_id,
            next_rel_id,
            checkpoint_lsn,
            commit_ts,
            node_parts,
            rel_parts,
            bytes_per_node: _,
            bytes_per_rel: _,
            codec,
            indexes,
            constraints,
            theater: _,
            ontology_path,
            query_engine,
            write_engine,
        }) => fields.extend([
            format!("format_version {format_version}"),
            format!("next_node_id {next_node_id}"),
            format!("next_rel_id {next_rel_id}"),
            format!("checkpoint_lsn {checkpoint_lsn}"),
            format!("commit_ts {commit_ts}"),
            format!("parts {}", node_parts.len() + rel_parts.len()),
            format!("codec {codec:?}"),
            format!("catalog {}", indexes.len() + constraints.len()),
            format!("ontology_path {ontology_path:?}"),
            format!("engines {query_engine} {write_engine}"),
        ]),
        StoreSnapshot::Envelope {
            codec,
            checkpoint_lsn,
            commit_ts,
        } => fields.extend([
            format!("codec {codec:?}"),
            format!("checkpoint_lsn {checkpoint_lsn}"),
            format!("commit_ts {commit_ts}"),
        ]),
        StoreSnapshot::None => fields.push("no snapshot".into()),
    }
    fields
}

#[test]
fn a_store_from_relate_1_6_reports_no_id() {
    let dir = tempfile::tempdir().unwrap();
    let directory = dir.path().join("people");
    let bundle = dir.path().join("people.rl");
    build_store(&directory);
    build_store(&bundle);

    for path in [&directory, &bundle] {
        // Nothing in the cold metadata names the store itself: it is all
        // layout, checkpoint, sizes, counts, catalog and engines.
        let fields = metadata_fields(path);
        assert!(fields.iter().any(|f| f.starts_with("layout")), "{fields:?}");
        assert!(
            fields
                .iter()
                .any(|f| f.starts_with("format_version") || f.starts_with("codec")),
            "{fields:?}"
        );

        // So the identity is the canonical path, and its key is the one every
        // saved preference has been stored under.
        let id = store_identity(&DatabaseRef::from_path(path));
        assert_eq!(id.store_id, None, "{}", path.display());
        assert_eq!(id, StoreIdentity::from_path(path, None));
        assert_eq!(id.key(), StoreIdentity::from_path(path, None).key());
        assert_eq!(id.path_only(), None);
    }
}

#[test]
fn a_reported_id_is_trimmed_and_an_empty_one_is_none() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("people.rl");
    build_store(&path);
    let canonical = StoreIdentity::from_path(&path, None);

    let with = store_identity_with(&path, Some("  abc \n"));
    assert_eq!(with.store_id.as_deref(), Some("abc"));
    assert_eq!(with.path, canonical.path);
    assert_eq!(with.path_only(), Some(canonical.clone()));

    for empty in [Some(""), Some("  "), None] {
        assert_eq!(store_identity_with(&path, empty), canonical, "{empty:?}");
    }
}

#[test]
fn an_identity_with_an_id_keeps_its_key_when_the_store_moves() {
    let dir = tempfile::tempdir().unwrap();
    let settings = dir.path().join("settings");
    let first = store_identity_with(&dir.path().join("a.rl"), Some("store-7"));
    let moved = store_identity_with(&dir.path().join("moved").join("b.rl"), Some("store-7"));
    assert_eq!(first.key(), moved.key());
    {
        let store = SettingsStore::at(&settings);
        store.save_database(&first, &preferences());
        store.save_guardrails(&first, guardrails());
        store.record_history(&first, entry("RETURN 1", 1_000));
        store.record_history(&first, entry("RETURN 2", 2_000));
        store.flush().unwrap();
    }

    // The next launch finds the store somewhere else.
    let store = SettingsStore::at(&settings);
    assert_eq!(store.load_database(&moved).unwrap(), preferences());
    assert_eq!(store.load_guardrails(&moved).unwrap(), Some(guardrails()));
    assert_eq!(
        store.history(&moved).unwrap(),
        [entry("RETURN 2", 2_000), entry("RETURN 1", 1_000)]
    );

    // A save from the new place brings the saved path up to date, and the
    // store is still found at either path.
    store.record_history(&moved, entry("RETURN 3", 3_000));
    store.flush().unwrap();
    drop(store);
    let store = SettingsStore::at(&settings);
    assert_eq!(store.history(&first).unwrap().len(), 3);
    assert_eq!(store.load_database(&first).unwrap(), preferences());

    // Another id at the first path is another store.
    let other = store_identity_with(&dir.path().join("a.rl"), Some("store-8"));
    assert_eq!(
        store.load_database(&other).unwrap(),
        DatabasePreferences::default()
    );
    assert!(store.history(&other).unwrap().is_empty());
}

#[test]
fn preferences_saved_under_a_path_are_found_once_the_store_reports_an_id() {
    let dir = tempfile::tempdir().unwrap();
    let settings = dir.path().join("settings");
    let path = dir.path().join("news.rl");
    let by_path = StoreIdentity::new(&path, None);
    let by_id = StoreIdentity::new(&path, Some("abc".into()));
    {
        let store = SettingsStore::at(&settings);
        store.save_database(&by_path, &preferences());
        store.save_guardrails(&by_path, guardrails());
        store.record_history(&by_path, entry("RETURN 'old 1'", 1_000));
        store.record_history(&by_path, entry("RETURN 'old 2'", 2_000));
        store.flush().unwrap();
    }

    // The same store, once its engine reports an id.
    let store = SettingsStore::at(&settings);
    assert_eq!(store.load_database(&by_id).unwrap(), preferences());
    assert_eq!(store.load_guardrails(&by_id).unwrap(), Some(guardrails()));
    assert_eq!(
        store.history(&by_id).unwrap(),
        [
            entry("RETURN 'old 2'", 2_000),
            entry("RETURN 'old 1'", 1_000)
        ]
    );

    // New entries go under the id, in front of those saved under the path.
    store.record_history(&by_id, entry("RETURN 'new'", 3_000));
    assert_eq!(
        store.history(&by_id).unwrap()[0],
        entry("RETURN 'new'", 3_000),
        "while queued"
    );
    store.flush().unwrap();
    assert_eq!(
        store.history(&by_id).unwrap(),
        [
            entry("RETURN 'new'", 3_000),
            entry("RETURN 'old 2'", 2_000),
            entry("RETURN 'old 1'", 1_000)
        ]
    );

    // The first save under the id is written whole, not merged into an empty
    // entry: a field it did not change is kept.
    let mut changed = preferences();
    changed.embedding_model = Some("other-model".into());
    store.save_database(&by_id, &changed);
    store.flush().unwrap();
    drop(store);
    let store = SettingsStore::at(&settings);
    let reloaded = store.load_database(&by_id).unwrap();
    assert_eq!(reloaded, changed);
    assert_eq!(reloaded.label_colours, preferences().label_colours);

    // Clearing the history clears both.
    store.clear_history(&by_id);
    assert!(store.history(&by_id).unwrap().is_empty(), "while queued");
    store.flush().unwrap();
    drop(store);
    let store = SettingsStore::at(&settings);
    assert!(store.history(&by_id).unwrap().is_empty());
    assert!(store.history(&by_path).unwrap().is_empty());
}

#[test]
fn an_identity_without_an_id_falls_back_to_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let settings = dir.path().join("settings");
    let a = StoreIdentity::new(dir.path().join("a.rl"), None);
    let b = StoreIdentity::new(dir.path().join("b.rl"), None);
    // Saved under an id, so a path-only identity of the same path must not
    // find it: only the id's own identity does.
    let a_with_id = StoreIdentity::new(dir.path().join("a.rl"), Some("abc".into()));
    {
        let store = SettingsStore::at(&settings);
        store.save_database(&a_with_id, &preferences());
        store.save_guardrails(&a_with_id, guardrails());
        store.record_history(&a_with_id, entry("RETURN 1", 1_000));
        store.flush().unwrap();
    }
    let store = SettingsStore::at(&settings);
    for id in [&a, &b] {
        assert_eq!(
            store.load_database(id).unwrap(),
            DatabasePreferences::default()
        );
        assert_eq!(store.load_guardrails(id).unwrap(), None);
        assert!(store.history(id).unwrap().is_empty());
    }
    assert_eq!(store.load_database(&a_with_id).unwrap(), preferences());
}
