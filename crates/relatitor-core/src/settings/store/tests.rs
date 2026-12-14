use super::*;
use crate::query::library::{MAX_LIBRARY_QUERIES, Transfer, transfer_to_library};
use crate::query::saved::new_saved_query;
use crate::session::{Location, Params, Store};
use crate::settings::ThemeChoice;

/// An engine that reports every store as written by a newer engine.
struct TooNewEngine;

impl Engine for TooNewEngine {
    fn version(&self) -> &str {
        crate::engine::ENGINE_VERSION
    }

    fn describe(&self, _: &Location) -> Result<Store, SessionError> {
        Err(SessionError::FormatTooNew {
            store_format: 99,
            engine_version: crate::engine::ENGINE_VERSION.into(),
        })
    }

    fn open(
        &self,
        _: &Store,
        _: OpenConfig,
    ) -> Result<Box<dyn crate::engine::EngineSession>, SessionError> {
        panic!("a store too new to describe is never opened")
    }
}

fn quick() -> Retry {
    Retry {
        attempts: 2,
        pause: Duration::from_millis(10),
    }
}

fn query(name: impl Into<String>) -> SavedQuery {
    new_saved_query(name.into(), "RETURN 1".into(), &Params::new(), true)
}

fn move_first(source: &DatabasePreferences) -> LibraryMove {
    let saved = &source.saved_queries;
    transfer_to_library(saved, &mut Vec::new(), &saved[0].name, Transfer::Move)
        .unwrap()
        .movement
        .unwrap()
}

fn queries(count: usize) -> Vec<SavedQuery> {
    (0..count).map(|i| query(format!("Query {i}"))).collect()
}

/// Two independent caches and writers on the same settings file. The
/// second handle has read both lists before the first edits either one.
struct LibraryStores {
    first: SettingsStore,
    second: SettingsStore,
    id: StoreIdentity,
    source: DatabasePreferences,
    dir: tempfile::TempDir,
}

fn library_stores(library: &[SavedQuery]) -> LibraryStores {
    let dir = tempfile::tempdir().unwrap();
    let first = SettingsStore::at(dir.path());
    let second = SettingsStore::at(dir.path());
    let id = StoreIdentity::new("/data/a.rl", None);
    let source = DatabasePreferences {
        saved_queries: vec![query("Move me"), query("Keep me")],
        ..DatabasePreferences::default()
    };
    first.save_database(&id, &source);
    first.save_library(library).wait().unwrap();
    assert_eq!(second.load_library().unwrap(), library);
    assert_eq!(second.load_database(&id).unwrap(), source);
    LibraryStores {
        first,
        second,
        id,
        source,
        dir,
    }
}

#[test]
fn a_full_library_rejects_only_the_move_and_allows_a_retry() {
    let mut original = queries(MAX_LIBRARY_QUERIES - 1);
    let LibraryStores {
        first,
        second,
        id,
        source: mut prefs,
        dir,
    } = library_stores(&original);
    let mut stale = original.clone();
    original.push(query("Last slot"));
    first.save_library(&original).wait().unwrap();

    // Prevent the writer taking part of this batch before the rest
    // arrives. All three changes share one transaction.
    let file = lock(&second.inner.shared.file);
    second.update_app(|app| app.theme = ThemeChoice::Light);
    prefs.ai_data.result_rows = true;
    second.save_database(&id, &prefs);
    stale.push(prefs.saved_queries[0].clone());
    let moved = second.save_library_move(&stale, &id, &prefs, move_first(&prefs));
    drop(file);
    assert_eq!(
        moved.wait(),
        Err(LibrarySaveError::Conflict(LibraryConflict::Capacity))
    );
    second.flush().unwrap();
    assert_eq!(second.notice(), None);
    let observed = SettingsStore::at(dir.path());
    assert_eq!(observed.load_app().theme, ThemeChoice::Light);
    assert_eq!(observed.load_database(&id).unwrap(), prefs);
    assert_eq!(observed.load_library().unwrap(), original);

    // Even the same edit must be retried against the last accepted
    // base, not mistaken for a no-op after the rejected save.
    original.remove(0);
    first.save_library(&original).wait().unwrap();
    second
        .save_library_move(&stale, &id, &prefs, move_first(&prefs))
        .wait()
        .unwrap();
    second.update_app(|app| app.theme = ThemeChoice::Dark);
    second.flush().unwrap();
    original.push(prefs.saved_queries.remove(0));
    let observed = SettingsStore::at(dir.path());
    assert_eq!(observed.load_app().theme, ThemeChoice::Dark);
    assert_eq!(observed.load_library().unwrap(), original);
    assert_eq!(observed.load_database(&id).unwrap(), prefs);
}

#[test]
fn reloading_after_a_conflict_rebases_the_library_and_protects_a_changed_source() {
    let LibraryStores {
        first,
        second,
        id,
        mut source,
        dir: _dir,
    } = library_stores(&[]);
    let stale = source.clone();
    source.saved_queries[0].statement = "RETURN 2".into();
    first.save_database(&id, &source);
    let full = queries(MAX_LIBRARY_QUERIES);
    first.save_library(&full).wait().unwrap();
    let save = second.save_library_move(&stale.saved_queries[..1], &id, &stale, move_first(&stale));
    assert_eq!(
        save.wait(),
        Err(LibrarySaveError::Conflict(LibraryConflict::Capacity))
    );
    assert_eq!(first.load_database(&id).unwrap(), source);

    // Without a refreshed merge base the deletion would be ignored
    // and the retry would still exceed capacity.
    let mut refreshed = second.load_library().unwrap();
    assert_eq!(refreshed, full);
    refreshed.pop();
    refreshed.push(stale.saved_queries[0].clone());
    second
        .save_library_move(&refreshed, &id, &stale, move_first(&stale))
        .wait()
        .unwrap();
    assert_eq!(first.load_library().unwrap(), refreshed);
    assert_eq!(first.load_database(&id).unwrap(), source);
}

#[test]
fn a_move_keeps_the_loaded_source_until_commit_and_a_stale_style_edit_cannot_restore_it() {
    let stores = library_stores(&[]);
    let (store, source, id) = (&stores.second, &stores.source, &stores.id);
    let shared = &store.inner.shared;
    let file = lock(&shared.file);
    let receipt =
        store.save_library_move(&source.saved_queries[..1], id, source, move_first(source));
    let (batch, through) = take_batch(shared);
    assert_eq!(batch.databases[&id.key()].change.new, *source);
    assert_eq!(lock(&shared.state).known[&id.key()], *source);
    let mut edited = source.clone();
    edited.ai_data.result_rows = true;
    store.save_database_edit(id, source, &edited);
    writer::commit(shared, batch, through);
    drop(file);
    let LibraryReceipt::Moved(moved) = receipt.wait_with_source() else {
        panic!("expected a committed move");
    };
    assert_eq!(moved.id, *id);
    let snapshot = moved.preferences;
    assert_eq!(snapshot.saved_queries, source.saved_queries[1..]);
    assert_eq!(snapshot.ai_data, source.ai_data);
    store.flush().unwrap();
    let mut expected = edited.clone();
    expected.saved_queries.remove(0);
    assert_eq!(stores.first.load_database(id).unwrap(), expected);

    // The GPUI callback has not applied the receipt to this view yet.
    store.save_database_edit(id, &edited, source);
    store.flush().unwrap();
    expected.ai_data.result_rows = false;
    assert_eq!(stores.first.load_database(id).unwrap(), expected);
}

#[test]
fn coalesced_moves_remove_only_sources_with_surviving_destinations() {
    for replace in [false, true] {
        let stores = library_stores(&[]);
        let (store, source, id) = (&stores.second, &stores.source, &stores.id);
        let file = lock(&store.inner.shared.file);
        let saved = &source.saved_queries;
        let cancelled = store.save_library_move(&saved[..1], id, source, move_first(source));
        let mut remaining = source.clone();
        remaining.saved_queries.remove(0);
        let delivered = store.save_library_move(saved, id, &remaining, move_first(&remaining));
        let mut final_list = saved.clone();
        if replace {
            final_list[0].statement = "RETURN 2".into();
        } else {
            final_list.remove(0);
        }
        let edit = store.save_library(&final_list);
        drop(file);

        assert_eq!(
            cancelled.wait(),
            Err(LibrarySaveError::Conflict(
                LibraryConflict::DestinationMissing
            ))
        );
        delivered.wait().unwrap();
        edit.wait().unwrap();
        assert_eq!(stores.first.load_library().unwrap(), final_list);
        assert_eq!(
            stores.first.load_database(id).unwrap().saved_queries,
            saved[..1]
        );
        assert_eq!(
            lock(&store.inner.shared.state).known[&id.key()].saved_queries,
            saved[..1]
        );
    }
}

#[test]
fn a_staged_move_cannot_be_redirected_by_a_reordered_source() {
    let stores = library_stores(&[]);
    let mut prefs = stores.source.clone();
    let movement = move_first(&prefs);
    prefs.saved_queries.swap(0, 1);
    stores.second.save_database(&stores.id, &prefs);
    let receipt =
        stores
            .second
            .save_library_move(&prefs.saved_queries, &stores.id, &prefs, movement);
    receipt.wait().unwrap();
    let saved = stores
        .first
        .load_database(&stores.id)
        .unwrap()
        .saved_queries;
    assert_eq!(saved, prefs.saved_queries[..1]);
}

#[test]
fn a_move_needs_its_destination_in_the_merged_library() {
    let stores = library_stores(&[query("Move me")]);
    stores.first.save_library(&[]).wait().unwrap();
    // The destination in the stale snapshot is unchanged. The merge
    // keeps the other handle's removal, so the source must stay too.
    let moved = stores.second.save_library_move(
        &stores.source.saved_queries[..1],
        &stores.id,
        &stores.source,
        move_first(&stores.source),
    );
    assert_eq!(
        moved.wait(),
        Err(LibrarySaveError::Conflict(
            LibraryConflict::DestinationMissing
        ))
    );
    assert!(stores.first.load_library().unwrap().is_empty());
    assert_eq!(
        stores.first.load_database(&stores.id).unwrap(),
        stores.source
    );
}

/// Hold the writer's file lock and take the first batch just as the
/// writer does. The next save is then guaranteed to be in a later batch.
fn take_batch(shared: &Shared) -> (Batch, u64) {
    let mut state = lock(&shared.state);
    (std::mem::take(&mut state.pending), state.queued)
}

#[test]
fn a_pending_edit_does_not_inherit_the_rejected_addition_at_capacity() {
    let mut stale = queries(MAX_LIBRARY_QUERIES - 1);
    let stores = library_stores(&stale);
    let mut full = stale.clone();
    full.push(query("Other handle"));
    stores.first.save_library(&full).wait().unwrap();
    let store = &stores.second;
    let shared = &store.inner.shared;
    let file = lock(&shared.file);
    stale.push(query("Rejected"));
    let rejected = store.save_library(&stale);
    let (batch, through) = take_batch(shared);
    stale[0].description = "Independent edit".into();
    let later = store.save_library(&stale);
    writer::commit(shared, batch, through);
    drop(file);

    assert_eq!(
        rejected.wait(),
        Err(LibrarySaveError::Conflict(LibraryConflict::Capacity))
    );
    later.wait().unwrap();
    full[0] = stale[0].clone();
    assert_eq!(stores.first.load_library().unwrap(), full);
    stale.pop();
    assert_eq!(&*lock(&shared.state).library, stale);
}

#[test]
fn a_pending_move_keeps_the_rejected_source_and_never_retries_its_destination() {
    let mut stale = queries(MAX_LIBRARY_QUERIES - 1);
    let stores = library_stores(&stale);
    let (store, source, id) = (&stores.second, &stores.source, &stores.id);
    let mut full = stale.clone();
    full.push(query("Other handle"));
    let mut concurrent = source.clone();
    concurrent.saved_queries.push(query("Other saved query"));
    stores.first.save_database(id, &concurrent);
    stores.first.save_library(&full).wait().unwrap();

    let shared = &store.inner.shared;
    let file = lock(&shared.file);
    stale.push(source.saved_queries[0].clone());
    let rejected = store.save_library_move(&stale, id, source, move_first(source));
    let (batch, through) = take_batch(shared);
    // Make room for two queries. The inherited one would now fit, but
    // the later move only requested the second row.
    stale.drain(..2);
    let mut remaining = source.clone();
    remaining.saved_queries.remove(0);
    stale.push(remaining.saved_queries[0].clone());
    let later = store.save_library_move(&stale, id, &remaining, move_first(&remaining));
    writer::commit(shared, batch, through);
    drop(file);

    assert_eq!(
        rejected.wait(),
        Err(LibrarySaveError::Conflict(LibraryConflict::Capacity))
    );
    later.wait().unwrap();
    full.drain(..2);
    full.push(concurrent.saved_queries.remove(1));
    assert_eq!(stores.first.load_library().unwrap(), full);
    assert_eq!(stores.first.load_database(id).unwrap(), concurrent);
}

#[test]
fn nothing_is_created_until_something_is_saved() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("never");
    let store = SettingsStore::at(&root);
    assert_eq!(store.store_path(), root.join(STORE_FILE));
    assert_eq!(store.load_app(), AppSettings::default());
    assert_eq!(store.notice(), None);
    let id = StoreIdentity::new("/data/a.rl", None);
    assert_eq!(
        store.load_database(&id).unwrap(),
        DatabasePreferences::default()
    );
    assert!(store.history(&id).unwrap().is_empty());
    store.flush().unwrap();
    assert!(!root.exists());

    // The first save creates the folder and the store.
    store.update_app(|app| app.history_stores_values = true);
    store.flush().unwrap();
    assert!(root.join(STORE_FILE).is_file());
}

#[test]
fn a_store_from_a_newer_engine_is_left_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(STORE_FILE);
    let bytes = b"written by a newer engine".to_vec();
    fs::write(&path, &bytes).unwrap();

    let store = SettingsStore::with_engine(dir.path(), Box::new(TooNewEngine), quick());
    assert_eq!(store.load_app(), AppSettings::default());
    let notice = store.notice().expect("a notice");
    assert!(
        matches!(&notice, SettingsNotice::NewerEngine { message } if message.contains("99")),
        "{notice:?}"
    );
    assert!(notice.saves_disabled());

    store.update_app(|app| app.history_stores_values = true);
    assert!(store.load_app().history_stores_values, "kept for this run");
    store.save_database(
        &StoreIdentity::new("/data/a.rl", None),
        &DatabasePreferences::default(),
    );
    assert!(matches!(
        store.flush(),
        Err(SettingsError::Unavailable(
            SettingsNotice::NewerEngine { .. }
        ))
    ));
    assert_eq!(fs::read(&path).unwrap(), bytes);
    let names: Vec<_> = fs::read_dir(dir.path()).unwrap().collect();
    assert_eq!(names.len(), 1, "nothing moved aside or added");
}

#[test]
fn a_writer_held_in_this_process_shows_the_locked_behaviour() {
    let dir = tempfile::tempdir().unwrap();
    let store = SettingsStore::with_engine(dir.path(), Box::new(RelateEngine), quick());
    store.update_app(|app| app.default_guardrails.row_limit = 7);
    store.flush().unwrap();

    // Another writer takes the lease, as another Relatitor would.
    let holder =
        Session::open_writer(&RelateEngine, &Location::path(store.store_path()), false).unwrap();

    // A fresh store cannot read it: defaults, the notice, no saving.
    let blocked = SettingsStore::with_engine(dir.path(), Box::new(RelateEngine), quick());
    assert_eq!(blocked.load_app(), AppSettings::default());
    assert!(matches!(
        blocked.notice(),
        Some(SettingsNotice::Locked { .. })
    ));

    // The first store, already loaded, tries to save, retries, then stops.
    store.update_app(|app| app.default_guardrails.row_limit = 8);
    let err = store.flush().unwrap_err();
    assert!(
        matches!(
            err,
            SettingsError::Unavailable(SettingsNotice::Locked { .. })
        ),
        "{err}"
    );
    store.update_app(|app| app.default_guardrails.row_limit = 9);
    store.flush().unwrap_err();

    drop(holder);
    let later = SettingsStore::at(dir.path());
    assert_eq!(later.load_app().default_guardrails.row_limit, 7);
    assert_eq!(later.notice(), None);
}

#[test]
fn a_store_that_cannot_be_read_by_this_process_is_not_moved() {
    // A folder where the store file should be: it cannot be opened as a
    // file on any platform, and is left alone.
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join(STORE_FILE)).unwrap();
    let store = SettingsStore::at(dir.path());
    assert_eq!(store.load_app(), AppSettings::default());
    let notice = store.notice().expect("a notice");
    assert!(
        matches!(notice, SettingsNotice::Unavailable { .. }),
        "{notice:?}"
    );
    store.update_app(|app| app.theme = ThemeChoice::Dark);
    assert!(store.flush().is_err());
    assert!(dir.path().join(STORE_FILE).is_dir());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn write_failures_map_to_notices() {
    let path = Path::new("settings.rl");
    assert!(matches!(
        write_failure(path, SessionError::Locked { path: path.into() }),
        SettingsNotice::Locked { .. }
    ));
    assert!(matches!(
        write_failure(
            path,
            SessionError::FormatTooNew {
                store_format: 3,
                engine_version: "1".into()
            }
        ),
        SettingsNotice::NewerEngine { .. }
    ));
    assert!(matches!(
        write_failure(
            path,
            SessionError::Io {
                message: "x".into()
            }
        ),
        SettingsNotice::Unavailable { .. }
    ));
}

#[test]
fn ontology_versions_are_capped_by_commit_order_and_survive_preference_changes() {
    let dir = tempfile::tempdir().unwrap();
    let settings = SettingsStore::at(dir.path());
    let id = StoreIdentity::new("/data/per-store.rl", None);
    let other = StoreIdentity::new("/data/other.rl", None);
    let version = |n| OntologyVersion {
        at: UNIX_EPOCH + Duration::from_millis(42),
        document: format!("# O'Brien\nid: graph-{n}\n"),
    };
    settings.archive_ontology(&other, version(0)).unwrap();
    let count = MAX_ONTOLOGY_VERSIONS + 2;
    for n in 0..count {
        settings.archive_ontology(&id, version(n)).unwrap();
    }
    let prefs = DatabasePreferences {
        saved_queries: vec![query("Saved")],
        ..Default::default()
    };
    settings.save_database(&id, &prefs);
    settings.clear_history(&id);
    settings.flush().unwrap();
    drop(settings);
    let settings = SettingsStore::at(dir.path());
    assert_eq!(
        settings.ontology_versions(&id).unwrap(),
        (2..count).rev().map(version).collect::<Vec<_>>()
    );
    assert_eq!(settings.ontology_versions(&other).unwrap(), [version(0)]);
    assert_eq!(settings.load_database(&id).unwrap(), prefs);
    let snapshot = settings.inner.shared.open_snapshot().unwrap();
    let count = snapshot
        .run(
            "MATCH (n:OntologyVersion) RETURN count(n)",
            Params::new(),
            model::run_options(),
        )
        .wait()
        .unwrap();
    assert_eq!(
        count.rows[0][0],
        crate::result::Value::Integer((MAX_ONTOLOGY_VERSIONS + 1) as i64),
        "old entries are deleted, not hidden"
    );
}
