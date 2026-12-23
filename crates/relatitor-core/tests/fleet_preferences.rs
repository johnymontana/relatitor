//! Fleet preferences (AF1, AF22, AF18). All settings and agent stores are disposable.
#[path = "support/store.rs"]
mod store;

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

use relate::{Database, Value};
use relatitor_core::{
    engine::RelateEngine,
    fleet::{
        Registry, Sources,
        context::{Context, OntologyName, State},
        evidence,
        table::Table,
    },
    session::{CancelToken, Location, Session},
    settings::{
        DatabasePreferences, FleetEdit, SCHEMA_VERSION, STORE_FILE, SettingsError, SettingsNotice,
        SettingsStore, StoreIdentity, ThemeChoice,
    },
};

fn write_version(path: &Path, version: u64) {
    let db = Database::open(path.to_str().unwrap()).unwrap();
    db.connect()
        .unwrap()
        .query_with_params(
            "MERGE (s:SettingsSchema) SET s.version = $version",
            BTreeMap::from([("version".into(), Value::Int(version as i64))]),
        )
        .unwrap();
}

fn read_version(path: &Path) -> Value {
    let db = Database::open_read_only(path.to_str().unwrap()).unwrap();
    db.connect()
        .unwrap()
        .query("MATCH (s:SettingsSchema) RETURN s.version")
        .unwrap()
        .rows[0][0]
        .clone()
}

#[test]
fn upgrade_from_twelve_preserves_the_database_and_app_preferences() {
    let dir = tempfile::tempdir().unwrap();
    let id = StoreIdentity::new(dir.path().join("project.rl"), None);
    let store = SettingsStore::at(dir.path());
    let db = DatabasePreferences {
        embedding_model: Some("local-model".into()),
        ..Default::default()
    };
    store.update_app(|app| app.theme = ThemeChoice::Light);
    store.save_database(&id, &db);
    store.save_fleet_tags(&id, &["active".into()]);
    store.flush().unwrap();
    let path = store.store_path();
    drop(store);
    write_version(&path, 12);

    let store = SettingsStore::at(dir.path());
    assert!(store.fleet_preferences().unwrap().is_empty());
    assert_eq!(read_version(&path), Value::Int(SCHEMA_VERSION as i64));
    let mut context = Context::default();
    context.correction = Some("Docs".into());
    store.save_fleet_edit(&id, &context, FleetEdit::Name);
    store.flush().unwrap();
    let again = SettingsStore::at(dir.path());
    assert_eq!(again.load_app().theme, ThemeChoice::Light);
    assert_eq!(again.load_database(&id).unwrap(), db);
    assert_eq!(again.fleet_tags().unwrap()[&id], ["active"]);
    assert_eq!(again.fleet_preferences().unwrap()[&id].context, context);
}

#[test]
fn new_store_round_trips_by_canonical_path_without_needing_access_to_the_agents() {
    let dir = tempfile::tempdir().unwrap();
    let stores = store::agent_context(&dir.path().join("original")).unwrap();
    let mut sources = Sources::default();
    for (folder, source) in [("Docs", stores.docs), ("Code", stores.coding)] {
        let parent = dir.path().join(folder);
        fs::create_dir(&parent).unwrap();
        let path = parent.join("memory.rl");
        fs::rename(source, &path).unwrap();
        sources.recents.push(path);
    }
    let docs = StoreIdentity::from_path(&sources.recents[0], None);
    let code = StoreIdentity::from_path(&sources.recents[1], None);
    let settings = dir.path().join("settings");
    let store = SettingsStore::at(&settings);
    assert!(store.fleet_preferences().unwrap().is_empty());
    assert!(!store.store_path().exists());

    let mut table = Table::default();
    table.replace(Registry::default().scan(&sources));
    table.correct_context(&docs, "  Lee's docs · $name  ");
    table.correct_context(&code, "Exporter");
    table.click(0, true, false);
    let results = table
        .ontology_check()
        .run(Some(&store.store_path()), &CancelToken::new())
        .unwrap();
    assert_eq!(results.len(), 2);
    table.apply_checks(results);
    let session = Session::open_snapshot(&RelateEngine, &Location::path(&docs.path)).unwrap();
    let report = evidence::inspect(&session).wait().unwrap();
    let suggestion = &report.suggestions[0].mapping;
    let mapping = report
        .confirm(suggestion.claim.clone(), suggestion.steps.clone())
        .unwrap();
    drop(session);
    for row in &table.snapshot().rows {
        let id = row.identity();
        store.save_fleet_edit(&id, &row.context, FleetEdit::Name);
        store.save_fleet_edit(&id, &row.context, FleetEdit::Check);
        if id == docs {
            store.save_fleet_edit(&id, &row.context, FleetEdit::Mapping(Some(mapping.clone())));
        }
    }
    store.flush().unwrap();
    assert_eq!(
        read_version(&store.store_path()),
        Value::Int(SCHEMA_VERSION as i64)
    );
    drop(store);
    let mut fresh = Registry::default().scan(&sources);
    for path in &sources.recents {
        fs::rename(path, path.with_extension("away")).unwrap();
    }
    let reopened = SettingsStore::at(&settings);
    let saved = reopened.fleet_preferences().unwrap();
    assert_eq!(saved.len(), 2);
    for row in &mut fresh.rows {
        let id = row.identity();
        assert!(row.restore_context(&id, &saved[&id].context));
        let original = table
            .snapshot()
            .rows
            .iter()
            .find(|r| r.identity() == id)
            .unwrap();
        assert_eq!(row.context.group_name(), Some("Agent Memory"));
        assert!(row.context.checked_at.is_some());
        assert_eq!(row.context.checked_at, original.context.checked_at);
        assert_eq!(row.context.attempted_at, original.context.attempted_at);
        assert_eq!(row.context.last, original.context.last);
    }
    assert_eq!(
        saved[&docs].context.correction.as_deref(),
        Some("Lee's docs · $name")
    );
    assert_eq!(saved[&code].context.correction.as_deref(), Some("Exporter"));
    assert_eq!(saved[&docs].mapping.as_ref(), Some(&mapping));
    report
        .validate(saved[&docs].mapping.as_ref().unwrap())
        .unwrap();
    assert!(saved[&code].mapping.is_none());

    // A replacement has its own file identity even at the old canonical path.
    fs::rename(stores.compatibility, &sources.recents[1]).unwrap();
    let mut replacement = Registry::default().scan(&sources).rows.remove(0);
    assert_eq!(replacement.identity(), code);
    assert!(!replacement.restore_context(&code, &saved[&code].context));
    replacement.context.correction = Some("Test runs".into());
    reopened.save_fleet_edit(&code, &replacement.context, FleetEdit::Name);
    reopened.save_fleet_edit(&docs, &saved[&docs].context, FleetEdit::Mapping(None));
    let cleared = reopened.fleet_preferences().unwrap();
    assert_eq!(cleared[&docs].context, saved[&docs].context);
    assert!(cleared[&docs].mapping.is_none());
    assert_eq!(cleared[&code].context.state, State::NotChecked);
    assert!(cleared[&code].context.last.is_none());
    assert_eq!(
        cleared[&code].context.correction,
        replacement.context.correction
    );
}

#[test]
fn independent_edits_from_stale_handles_keep_other_fields_and_the_last_dated_hint() {
    let dir = tempfile::tempdir().unwrap();
    let id = StoreIdentity::new(dir.path().join("missing.rl"), None);
    let first = SettingsStore::at(dir.path());
    let other = SettingsStore::at(dir.path());
    let mut named = Context::default();
    named.correction = Some("Docs".into());
    first.save_fleet_edit(&id, &named, FleetEdit::Name);
    first.flush().unwrap();
    let mut check = other.fleet_preferences().unwrap()[&id].context.clone();
    named.correction = Some("Revised".into());
    first.save_fleet_edit(&id, &named, FleetEdit::Name);
    first.save_fleet_tags(&id, &["run-81".into()]);
    first.flush().unwrap();

    check.state = State::NeedsCheck;
    check.last = Some(OntologyName {
        name: Some("Prior".into()),
        id: Some("docs".into()),
        version: Some("1.2".into()),
    });
    check.checked_at = Some(UNIX_EPOCH + Duration::from_nanos(42));
    check.attempted_at = Some(UNIX_EPOCH + Duration::from_secs(30));
    other.save_fleet_edit(&id, &check, FleetEdit::Check);
    other.save_database(
        &id,
        &DatabasePreferences {
            remote_images: true,
            ..Default::default()
        },
    );
    other.flush().unwrap();

    let reopened = SettingsStore::at(dir.path());
    check.correction = named.correction.clone();
    let saved = reopened.fleet_preferences().unwrap();
    assert_eq!(saved[&id].context, check);
    assert_eq!(saved[&id].context.group_name(), None);
    assert_eq!(reopened.fleet_tags().unwrap()[&id], ["run-81"]);
    assert!(reopened.load_database(&id).unwrap().remote_images);
    named.correction = None;
    first.save_fleet_edit(&id, &named, FleetEdit::Name);
    first.flush().unwrap();
    check.correction = None;
    assert_eq!(reopened.fleet_preferences().unwrap()[&id].context, check);
}

#[test]
fn a_check_failure_keeps_the_state_but_does_not_save_engine_diagnostics() {
    let dir = tempfile::tempdir().unwrap();
    let store = SettingsStore::at(dir.path());
    for (index, state) in [
        State::NotChecked,
        State::NoOntology,
        State::Unnamed,
        State::Busy,
        State::Failed("RETURN $private diagnostic with a secret".into()),
    ]
    .into_iter()
    .enumerate()
    {
        let id = StoreIdentity::new(dir.path().join(format!("{index}.rl")), None);
        let mut context = Context::default();
        context.state = state.clone();
        store.save_fleet_edit(&id, &context, FleetEdit::Check);
        store.flush().unwrap();
        let saved = SettingsStore::at(dir.path()).fleet_preferences().unwrap();
        if matches!(state, State::Failed(_)) {
            assert!(matches!(saved[&id].context.state, State::Failed(_)));
            assert!(
                !serde_json::to_string(&saved[&id])
                    .unwrap()
                    .contains("private")
            );
        } else {
            assert_eq!(saved[&id].context.state, state);
        }
    }
}

#[test]
fn a_newer_store_refuses_reads_and_saves_and_stays_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(STORE_FILE);
    write_version(&path, SCHEMA_VERSION + 1);
    let before = fs::read(&path).unwrap();
    let store = SettingsStore::at(dir.path());
    let id = StoreIdentity::new(dir.path().join("project.rl"), None);
    assert!(matches!(
        store.fleet_preferences(),
        Err(SettingsError::Unavailable(SettingsNotice::NewerApp { .. }))
    ));
    store.save_fleet_edit(&id, &Context::default(), FleetEdit::Check);
    assert!(matches!(
        store.flush(),
        Err(SettingsError::Unavailable(SettingsNotice::NewerApp { .. }))
    ));
    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn a_failed_queued_write_surfaces_the_settings_notice() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("settings");
    let store = SettingsStore::at(&root);
    assert!(store.fleet_preferences().unwrap().is_empty());
    fs::write(&root, "not a directory").unwrap();
    let id = StoreIdentity::new(dir.path().join("project.rl"), None);
    store.save_fleet_edit(&id, &Context::default(), FleetEdit::Check);
    assert!(matches!(store.flush(), Err(SettingsError::Unavailable(_))));
    assert!(store.notice().unwrap().saves_disabled());
    assert!(store.fleet_preferences().is_err());
}

#[test]
fn version_fourteen_fleet_rows_have_no_review_until_marked() {
    let dir = tempfile::tempdir().unwrap();
    let store = SettingsStore::at(dir.path());
    let id = StoreIdentity::new(dir.path().join("run.rl"), None);
    let mut context = Context::default();
    context.correction = Some("Previous name".into());
    store.save_fleet_edit(&id, &context, FleetEdit::Name);
    store.flush().unwrap();
    let path = store.store_path();
    drop(store);
    let db = Database::open(path.to_str().unwrap()).unwrap();
    let mut conn = db.connect().unwrap();
    let row = conn
        .query("MATCH (d:Database) RETURN d.fleet_json")
        .unwrap();
    let Value::String(saved) = &row.rows[0][0] else {
        panic!("no Fleet row")
    };
    let mut json: serde_json::Value = serde_json::from_str(saved).unwrap();
    json.as_object_mut().unwrap().remove("review");
    conn.query_with_params(
        "MATCH (d:Database) SET d.fleet_json = $json",
        BTreeMap::from([("json".into(), Value::String(json.to_string().into()))]),
    )
    .unwrap();
    drop(conn);
    drop(db);
    write_version(&path, 14);
    let reopened = SettingsStore::at(dir.path());
    let saved = reopened.fleet_preferences().unwrap();
    assert_eq!(read_version(&path), Value::Int(SCHEMA_VERSION as i64));
    assert_eq!(
        saved[&id].context.correction.as_deref(),
        Some("Previous name")
    );
    assert!(saved[&id].review.is_none());
}
