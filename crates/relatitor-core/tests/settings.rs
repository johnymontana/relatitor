//! Settings store acceptance tests (issues #7 and #137, ADR-0051). Every test
//! builds its store in a temporary folder and uses the in-memory secrets; none
//! touches the real config folder or keychain.
//!
//! Two tests run this test binary again as a child process, to hold or read the
//! store from another process. The child is chosen by the [`CHILD_ENV`]
//! variable; without it the child tests do nothing.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use relatitor_core::fleet::compose::{AcceptedMatch, MatchEnd};
use relatitor_core::query::saved::{new_saved_query, params_of};
use relatitor_core::result::{Date, DateTime, LocalDateTime, LocalTime, Point, Time, Value};
use relatitor_core::settings::{
    AppSettings, ColourSlot, Composition, DEFAULT_TIMEOUT_SECS, DatabaseGuardrails,
    DatabasePreferences, DocumentMapping, HistoryEntry, HistoryOutcome, Lens,
    MAX_HISTORY_PER_DATABASE, MemorySecrets, ModelChoice, ModelProvider, PropertyRef,
    RememberedRowLimit, RootSource, SCHEMA_VERSION, STORE_FILE, SavedParameter, SavedQuery,
    SecretKey, SecretValue, Secrets, SettingsError, SettingsNotice, SettingsStore, StoreIdentity,
    ThemeChoice, TimeGrain, default_root,
};
use relatitor_core::shell::{Rect, WindowPlacement};

/// Set on a child process: which helper to run, and the store path.
const CHILD_ENV: &str = "RELATITOR_SETTINGS_TEST_CHILD";

fn typed_parameters() -> Vec<SavedParameter> {
    let values = [
        ("int", Value::Integer(-42)),
        ("float", Value::Float(0.1 + 0.2)),
        ("text", Value::String("O'Brien's \"quote\"".into())),
        ("flag", Value::Boolean(true)),
        (
            "day",
            Value::Date(Date {
                year: 2026,
                month: 12,
                day: 11,
            }),
        ),
        ("when", sample_datetime()),
        (
            "where",
            Value::Point(Point {
                srid: 4326,
                x: -0.1276,
                y: 51.5072,
                z: None,
            }),
        ),
        (
            "list",
            Value::List(vec![Value::Integer(1), Value::String("two".into())]),
        ),
        ("nothing", Value::Null),
        ("local_time", Value::LocalTime(sample_time())),
        (
            "time",
            Value::Time(Time {
                time: sample_time(),
                offset_seconds: -18_000,
            }),
        ),
        (
            "local_datetime",
            Value::LocalDateTime(LocalDateTime {
                date: Date {
                    year: 1969,
                    month: 7,
                    day: 20,
                },
                time: sample_time(),
            }),
        ),
        ("bytes", Value::Bytes(vec![0, 255, 39, 34])),
        (
            "map",
            Value::Map(
                [
                    ("a".to_owned(), Value::Integer(1)),
                    ("b'".to_owned(), Value::Float(-2.5)),
                ]
                .into(),
            ),
        ),
    ];
    values
        .into_iter()
        .map(|(name, value)| SavedParameter {
            name: name.into(),
            value,
        })
        .collect()
}

fn sample_time() -> LocalTime {
    LocalTime {
        hour: 9,
        minute: 30,
        second: 5,
        nanosecond: 120_000_000,
    }
}

fn sample_datetime() -> Value {
    Value::DateTime(DateTime {
        date: Date {
            year: 2026,
            month: 12,
            day: 11,
        },
        time: sample_time(),
        offset_seconds: 3600,
        zone: Some("Europe/Paris".into()),
    })
}

fn sample_preferences() -> DatabasePreferences {
    let mut prefs = DatabasePreferences::default();
    prefs
        .label_colours
        .assign("Person", ColourSlot::new(0).unwrap());
    prefs
        .label_colours
        .assign("Place", ColourSlot::new(7).unwrap());
    let person = prefs.graph_style.labels.entry("Person".into()).or_default();
    person.caption = Some("name".into());
    person.size_by = Some("age".into());
    person.colour_by = Some("team".into());
    let knows = prefs
        .graph_style
        .relationships
        .entry("KNOWS".into())
        .or_default();
    knows.width_by = Some("weight".into());
    knows.caption = Some("since".into());
    prefs.saved_queries.push(SavedQuery {
        name: "O'Brien's \"query\"".into(),
        description: String::new(),
        statement:
            "MATCH (p:Person {name: 'it''s'}) WHERE p.note = \"a \\\"b\\\"\" RETURN p LIMIT $n"
                .into(),
        parameters: typed_parameters(),
        keeps_values: true,
        parameter_names: Vec::new(),
    });
    prefs.saved_queries.push(SavedQuery {
        name: "No parameters".into(),
        description: String::new(),
        statement: "RETURN 1".into(),
        parameters: Vec::new(),
        keeps_values: true,
        parameter_names: Vec::new(),
    });
    prefs.lenses.last_lens = Some(Lens::Map);
    prefs.lenses.map_point = Some(PropertyRef {
        label: "Place".into(),
        property: "location".into(),
    });
    prefs.lenses.time_date = Some(PropertyRef {
        label: "Event".into(),
        property: "at".into(),
    });
    prefs.lenses.time_grain = Some(TimeGrain::Week);
    prefs.lenses.vectors_property = Some(PropertyRef {
        label: "Chunk".into(),
        property: "embedding".into(),
    });
    prefs.lenses.vectors_colour_by = Some("topic".into());
    prefs.ai_data.sample_values = true;
    prefs.embedding_model = Some("text-embedding-3-small".into());
    prefs.place_dots.insert("204".into());
    prefs.document_mapping = Some(DocumentMapping {
        document_label: "Document".into(),
        chunk_label: "Chunk".into(),
        chunk_to_document: "PART_OF".into(),
        next_chunk: "NEXT".into(),
        chunk_to_entity: "MENTIONS".into(),
    });
    prefs
}

fn sample_app(dir: &Path) -> AppSettings {
    let mut app = AppSettings {
        theme: ThemeChoice::Dark,
        model: Some(ModelChoice {
            provider: ModelProvider::Anthropic,
            model: "a-model".into(),
        }),
        history_stores_values: true,
        saved_query_keeps_values: false,
        ..AppSettings::default()
    };
    app.push_recent(dir.join("old.rl"));
    app.push_recent(dir.join("news.rl"));
    app.watch_folder(dir.join("data"));
    app.watch_folder(dir.join("more data"));
    app.default_guardrails.row_limit = 250;
    app.default_guardrails.timeout_secs = 12;
    app.default_guardrails.safe_mode = false;
    app.shell.window = Some(WindowPlacement {
        bounds: Rect::new(120.5, -64., 1400., 900.),
        maximized: true,
    });
    app.shell.sidebar.width = 260.;
    app.shell.inspector.collapsed = true;
    app
}

fn entry(statement: &str, at_ms: u64) -> HistoryEntry {
    HistoryEntry {
        statement: statement.into(),
        at: UNIX_EPOCH + Duration::from_millis(at_ms),
        duration: Duration::from_millis(37),
        rows: Some(3),
        outcome: HistoryOutcome::Succeeded,
        parameter_names: vec!["n".into()],
        parameter_values: Some(vec![SavedParameter {
            name: "n".into(),
            value: Value::Integer(5),
        }]),
    }
}

#[test]
fn every_kind_of_setting_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let id = StoreIdentity::new(dir.path().join("news.rl"), Some("store-1".into()));
    let app = sample_app(dir.path());
    let prefs = sample_preferences();
    let failed = HistoryEntry {
        outcome: HistoryOutcome::Failed {
            message: "Neo.ClientError: it's \"bad\"".into(),
        },
        rows: None,
        ..entry("RETURN $n / 0", 1_765_000_000_500)
    };
    let cancelled = HistoryEntry {
        outcome: HistoryOutcome::Cancelled,
        parameter_values: None,
        parameter_names: Vec::new(),
        ..entry("MATCH (n) RETURN n", 1_765_000_000_600)
    };
    let timed_out = HistoryEntry {
        outcome: HistoryOutcome::TimedOut,
        ..entry("MATCH (n)-[*]-(m) RETURN m", 1_765_000_000_700)
    };
    {
        let store = SettingsStore::at(dir.path());
        store.save_app(&app);
        store.save_database(&id, &prefs);
        store.record_history(&id, entry("RETURN $n", 1_765_000_000_000));
        store.record_history(&id, failed.clone());
        store.record_history(&id, cancelled.clone());
        store.record_history(&id, timed_out.clone());
        store.flush().unwrap();
        assert_eq!(store.notice(), None);
    }

    // A new store over the same folder stands in for the next launch.
    let store = SettingsStore::at(dir.path());
    assert_eq!(store.load_app(), app);
    assert_eq!(store.load_database(&id).unwrap(), prefs);
    let history = store.history(&id).unwrap();
    assert_eq!(
        history,
        [
            timed_out,
            cancelled,
            failed,
            entry("RETURN $n", 1_765_000_000_000)
        ]
    );
    assert_eq!(store.notice(), None);

    // Another store, or the same path with another id, has its own preferences.
    let other = StoreIdentity::new(dir.path().join("news.rl"), Some("store-2".into()));
    assert_eq!(
        store.load_database(&other).unwrap(),
        DatabasePreferences::default()
    );
    assert!(store.history(&other).unwrap().is_empty());

    // Only the store is in the folder: no JSON.
    let files = walk(dir.path());
    assert_eq!(files, [dir.path().join(STORE_FILE)], "{files:?}");
}

#[test]
fn saving_again_replaces_and_keeps_history() {
    let dir = tempfile::tempdir().unwrap();
    let id = StoreIdentity::new(dir.path().join("a.rl"), None);
    let store = SettingsStore::at(dir.path());
    store.save_database(&id, &sample_preferences());
    store.record_history(&id, entry("RETURN 1", 1));
    store.flush().unwrap();

    let mut fewer = DatabasePreferences::default();
    fewer
        .label_colours
        .assign("Person", ColourSlot::new(3).unwrap());
    store.save_database(&id, &fewer);
    store.save_app(&AppSettings::default());
    store.flush().unwrap();

    let reopened = SettingsStore::at(dir.path());
    assert_eq!(reopened.load_database(&id).unwrap(), fewer);
    assert_eq!(reopened.load_app(), AppSettings::default());
    assert_eq!(reopened.history(&id).unwrap().len(), 1);
}

#[test]
fn queued_saves_are_read_back_before_they_are_written() {
    let dir = tempfile::tempdir().unwrap();
    let id = StoreIdentity::new(dir.path().join("a.rl"), None);
    let store = SettingsStore::at(dir.path());
    let prefs = sample_preferences();
    store.save_database(&id, &prefs);
    store.record_history(&id, entry("RETURN 1", 1));
    store.record_history(&id, entry("RETURN 2", 2));
    assert_eq!(store.load_database(&id).unwrap(), prefs);
    let history = store.history(&id).unwrap();
    assert_eq!(history[0].statement, "RETURN 2");
    assert_eq!(history.len(), 2);
    store.flush().unwrap();
    assert_eq!(store.history(&id).unwrap(), history);
}

#[test]
fn theme_and_layout_changes_do_not_undo_each_other() {
    let dir = tempfile::tempdir().unwrap();
    let store = SettingsStore::at(dir.path());
    let theme_side = store.clone();
    theme_side.update_app(|app| app.theme = ThemeChoice::Light);
    store.update_app(|app| app.shell.sidebar.width = 300.);
    theme_side.flush().unwrap();

    let loaded = SettingsStore::at(dir.path()).load_app();
    assert_eq!(loaded.theme, ThemeChoice::Light);
    assert_eq!(loaded.shell.sidebar.width, 300.);
}

#[test]
fn history_is_capped_and_values_need_the_switch() {
    let dir = tempfile::tempdir().unwrap();
    let id = StoreIdentity::new(dir.path().join("a.rl"), None);
    let store = SettingsStore::at(dir.path());
    assert!(!store.load_app().history_stores_values);

    // Values off (the default): names kept, values dropped.
    store.record_history(&id, entry("RETURN $n", 1));
    store.flush().unwrap();
    let first = &SettingsStore::at(dir.path()).history(&id).unwrap()[0];
    assert_eq!(first.parameter_names, ["n"]);
    assert_eq!(first.parameter_values, None);

    // Over the cap, written in two saves: only the newest are kept.
    store.update_app(|app| app.history_stores_values = true);
    let total = MAX_HISTORY_PER_DATABASE + 20;
    for i in 2..=total as u64 {
        store.record_history(&id, entry(&format!("RETURN {i}"), i));
        if i == 300 {
            store.flush().unwrap();
        }
    }
    store.flush().unwrap();
    let history = SettingsStore::at(dir.path()).history(&id).unwrap();
    assert_eq!(history.len(), MAX_HISTORY_PER_DATABASE);
    assert_eq!(history[0].statement, format!("RETURN {total}"));
    assert_eq!(
        history.last().unwrap().statement,
        format!("RETURN {}", total - MAX_HISTORY_PER_DATABASE + 1)
    );
    assert_eq!(
        history[0].parameter_values.as_deref(),
        Some(
            &[SavedParameter {
                name: "n".into(),
                value: Value::Integer(5)
            }][..]
        )
    );
}

#[test]
fn the_keep_values_choice_is_read_and_written() {
    // A new store: the switch opens on (issue #322).
    let dir = tempfile::tempdir().unwrap();
    let store = SettingsStore::at(dir.path());
    assert!(store.load_app().saved_query_keeps_values);

    // Off is written and read back by the next launch.
    store.update_app(|app| app.saved_query_keeps_values = false);
    store.flush().unwrap();
    drop(store);
    let reopened = SettingsStore::at(dir.path());
    assert!(!reopened.load_app().saved_query_keeps_values);
    assert_eq!(reopened.notice(), None);

    // And on again.
    reopened.update_app(|app| app.saved_query_keeps_values = true);
    reopened.flush().unwrap();
    drop(reopened);
    let next = SettingsStore::at(dir.path());
    assert!(next.load_app().saved_query_keeps_values);
    drop(next);

    // A store written before the property existed has none: it reads on, and the
    // rest of its app settings still load.
    let old = tempfile::tempdir().unwrap();
    let path = old.path().join(STORE_FILE);
    let schema = format!("CREATE (:SettingsSchema {{version: {SCHEMA_VERSION}}})");
    write_raw_store(
        &path,
        &[
            schema.as_str(),
            "CREATE (:AppSettings {theme: 'light', history_stores_values: false})",
        ],
    );
    let store = SettingsStore::at(old.path());
    let app = store.load_app();
    assert_eq!(store.notice(), None);
    assert_eq!(app.theme, ThemeChoice::Light);
    assert!(app.saved_query_keeps_values);
    drop(store);
    let stored = read_raw(
        &path,
        "MATCH (a:AppSettings) RETURN a.saved_query_keeps_values",
    );
    assert_eq!(stored, [[relate::Value::Null]], "reading writes nothing");
}

#[test]
fn clearing_history_removes_one_databases_entries_and_later_ones_survive() {
    let dir = tempfile::tempdir().unwrap();
    let id = StoreIdentity::new(dir.path().join("a.rl"), None);
    let other = StoreIdentity::new(dir.path().join("b.rl"), None);
    let store = SettingsStore::at(dir.path());
    let prefs = sample_preferences();
    store.save_database(&id, &prefs);
    store.record_history(&id, entry("RETURN 1", 1));
    store.record_history(&other, entry("RETURN 'other'", 2));
    store.flush().unwrap();

    // One saved and one queued entry go; the other database keeps its own.
    store.record_history(&id, entry("RETURN 2", 3));
    store.clear_history(&id);
    assert!(
        store.history(&id).unwrap().is_empty(),
        "read before written"
    );
    store.record_history(&id, entry("RETURN 3", 4));
    let queued = store.history(&id).unwrap();
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].statement, "RETURN 3");
    store.flush().unwrap();

    let reopened = SettingsStore::at(dir.path());
    let history = reopened.history(&id).unwrap();
    assert_eq!(history.len(), 1, "{history:?}");
    assert_eq!(history[0].statement, "RETURN 3");
    assert_eq!(reopened.history(&other).unwrap().len(), 1);
    assert_eq!(reopened.load_database(&id).unwrap(), prefs, "prefs kept");

    // Cleared and written, then recorded again: numbering goes on.
    store.clear_history(&id);
    store.flush().unwrap();
    assert!(
        SettingsStore::at(dir.path())
            .history(&id)
            .unwrap()
            .is_empty()
    );
    store.record_history(&id, entry("RETURN 4", 5));
    store.record_history(&id, entry("RETURN 5", 6));
    store.flush().unwrap();
    let history = SettingsStore::at(dir.path()).history(&id).unwrap();
    let statements: Vec<_> = history.iter().map(|e| e.statement.as_str()).collect();
    assert_eq!(statements, ["RETURN 5", "RETURN 4"]);
}

#[test]
fn quotes_in_names_and_statements_are_values_not_cypher() {
    let dir = tempfile::tempdir().unwrap();
    let id = StoreIdentity::new(dir.path().join("it's \"here\".rl"), Some("a'b".into()));
    let store = SettingsStore::at(dir.path());
    let mut prefs = DatabasePreferences::default();
    prefs.saved_queries.push(SavedQuery {
        name: "O'Brien's \"query\"".into(),
        description: String::new(),
        statement: "RETURN 'it''s' AS a, \"x\" AS b // '; MATCH (n) DETACH DELETE n".into(),
        parameters: vec![SavedParameter {
            name: "who's".into(),
            value: Value::String("'); DROP".into()),
        }],
        keeps_values: true,
        parameter_names: Vec::new(),
    });
    let mut app = AppSettings::default();
    app.push_recent(dir.path().join("O'Brien's.rl"));
    store.save_app(&app);
    store.save_database(&id, &prefs);
    store.flush().unwrap();

    let reopened = SettingsStore::at(dir.path());
    assert_eq!(reopened.load_database(&id).unwrap(), prefs);
    assert_eq!(reopened.load_app(), app);
}

#[test]
fn a_corrupt_store_is_moved_aside_and_defaults_load() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(STORE_FILE);
    let garbage: Vec<u8> = (0..4096u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect();
    fs::write(&path, &garbage).unwrap();

    let store = SettingsStore::at(dir.path());
    assert_eq!(store.load_app(), AppSettings::default());
    let notice = store.notice().expect("a notice");
    let SettingsNotice::MovedAside { moved_to, .. } = &notice else {
        panic!("{notice:?}");
    };
    assert!(!notice.saves_disabled());
    assert_eq!(fs::read(moved_to).unwrap(), garbage);
    let name = moved_to.file_name().unwrap().to_string_lossy();
    assert!(name.starts_with("settings.rl.corrupt-"), "{name}");
    assert!(notice.message().contains(&*name), "{}", notice.message());

    // Saving starts a new store, which the next launch reads.
    store.update_app(|app| app.theme = ThemeChoice::Light);
    store.flush().unwrap();
    let next = SettingsStore::at(dir.path());
    assert_eq!(next.load_app().theme, ThemeChoice::Light);
    assert_eq!(next.notice(), None);
}

/// Builds a store as another build would, with the engine directly.
fn write_raw_store(path: &Path, statements: &[&str]) {
    let db = relate::Database::open(path.to_str().unwrap()).unwrap();
    let mut conn = db.connect().unwrap();
    for statement in statements {
        conn.query(statement).unwrap();
    }
}

fn read_raw(path: &Path, statement: &str) -> Vec<Vec<relate::Value>> {
    let db = relate::Database::open_read_only(path.to_str().unwrap()).unwrap();
    let mut conn = db.connect().unwrap();
    conn.query(statement).unwrap().rows
}

#[test]
fn a_store_from_a_newer_app_is_left_byte_for_byte_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(STORE_FILE);
    write_raw_store(
        &path,
        &[
            "CREATE (:SettingsSchema {version: 99})",
            "CREATE (:AppSettings {theme: 'light', some_future_field: 1})",
        ],
    );
    let before = fs::read(&path).unwrap();

    let store = SettingsStore::at(dir.path());
    assert_eq!(store.load_app(), AppSettings::default());
    assert_eq!(
        store.notice(),
        Some(SettingsNotice::NewerApp {
            found: 99,
            supported: SCHEMA_VERSION
        })
    );
    store.update_app(|app| app.theme = ThemeChoice::Dark);
    let id = StoreIdentity::new(dir.path().join("a.rl"), None);
    store.save_database(&id, &sample_preferences());
    store.record_history(&id, entry("RETURN 1", 1));
    assert!(matches!(
        store.flush(),
        Err(SettingsError::Unavailable(SettingsNotice::NewerApp { .. }))
    ));
    assert_eq!(
        store.load_database(&id).unwrap(),
        DatabasePreferences::default()
    );
    drop(store);

    assert_eq!(fs::read(&path).unwrap(), before, "byte for byte");
    assert_eq!(walk(dir.path()), [path]);
}

#[test]
fn a_store_at_an_older_schema_version_is_migrated() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(STORE_FILE);
    // Version 0: no schema node, as an unversioned store.
    write_raw_store(
        &path,
        &[
            "CREATE (:AppSettings {theme: 'light', row_limit: 77})",
            "CREATE (:Recent {path: '/data/a.rl', order: 0})",
        ],
    );

    let store = SettingsStore::at(dir.path());
    let app = store.load_app();
    assert_eq!(store.notice(), None);
    assert_eq!(app.theme, ThemeChoice::Light);
    assert_eq!(app.default_guardrails.row_limit, 77);
    assert_eq!(app.recents, [PathBuf::from("/data/a.rl")]);
    drop(store);

    let version = read_raw(&path, "MATCH (s:SettingsSchema) RETURN s.version");
    assert_eq!(
        version,
        [[relate::Value::Int(SCHEMA_VERSION as i64)]],
        "migrated to this build's version"
    );
}

/// The secret the Keep parameter values tests save, and look for.
const SECRET: &str = "s3cret-token-value";

fn secret_params() -> relatitor_core::session::Params {
    relatitor_core::session::Params::from([
        ("token".to_owned(), Value::String(SECRET.into())),
        ("n".to_owned(), Value::Integer(424242)),
    ])
}

/// Whether `value`, or any string inside it, contains `needle`.
fn holds_text(value: &relate::Value, needle: &str) -> bool {
    match value {
        relate::Value::String(s) => s.contains(needle),
        relate::Value::List(items) => items.iter().any(|v| holds_text(v, needle)),
        relate::Value::Map(map) => map.values().any(|v| holds_text(v, needle)),
        _ => false,
    }
}

/// Saves a query built with the Keep parameter values switch at `keep`, and
/// returns the store's folder and the identity it was saved for.
fn save_secret_query(keep: bool) -> (tempfile::TempDir, StoreIdentity) {
    let dir = tempfile::tempdir().unwrap();
    let id = StoreIdentity::new(dir.path().join("a.rl"), None);
    let store = SettingsStore::at(dir.path());
    let mut prefs = DatabasePreferences::default();
    prefs.saved_queries.push(new_saved_query(
        "With a token".into(),
        "MATCH (n) WHERE n.token = $token RETURN n LIMIT $n".into(),
        &secret_params(),
        keep,
    ));
    store.save_database(&id, &prefs);
    store.flush().unwrap();
    (dir, id)
}

#[test]
fn saved_query_without_values_keeps_no_value_in_the_store() {
    let (dir, id) = save_secret_query(false);
    let path = dir.path().join(STORE_FILE);

    let values = read_raw(
        &path,
        "MATCH (p:SavedParameter) RETURN p.name, p.value_json",
    );
    assert_eq!(values.len(), 2, "one node per name: {values:?}");
    for row in &values {
        assert_eq!(row[1], relate::Value::Null, "no value_json: {row:?}");
    }
    let kept = read_raw(&path, "MATCH (q:SavedQuery) RETURN q.keeps_values");
    assert_eq!(kept, [[relate::Value::Bool(false)]]);
    let nodes = read_raw(&path, "MATCH (n) RETURN properties(n)");
    assert!(!nodes.is_empty());
    for row in &nodes {
        for value in row {
            assert!(!holds_text(value, SECRET), "{value:?}");
            assert!(!holds_text(value, "424242"), "{value:?}");
        }
    }
    let bytes = fs::read(&path).unwrap();
    let found = bytes.windows(SECRET.len()).any(|w| w == SECRET.as_bytes());
    assert!(!found, "the secret is not in settings.rl");

    let prefs = SettingsStore::at(dir.path()).load_database(&id).unwrap();
    let query = &prefs.saved_queries[0];
    assert!(!query.keeps_values);
    assert_eq!(query.parameter_names, ["n", "token"], "in order");
    assert!(query.parameters.is_empty());
    assert!(params_of(query).is_empty());
}

#[test]
fn saved_query_with_values_keeps_them_with_their_types() {
    let (dir, id) = save_secret_query(true);
    let path = dir.path().join(STORE_FILE);
    let kept = read_raw(&path, "MATCH (q:SavedQuery) RETURN q.keeps_values");
    assert_eq!(kept, [[relate::Value::Bool(true)]]);
    // The same walk the test without values uses finds the value here.
    let nodes = read_raw(&path, "MATCH (n) RETURN properties(n)");
    assert!(nodes.iter().flatten().any(|v| holds_text(v, SECRET)));

    let prefs = SettingsStore::at(dir.path()).load_database(&id).unwrap();
    let query = &prefs.saved_queries[0];
    assert!(query.keeps_values);
    assert!(query.parameter_names.is_empty());
    assert_eq!(params_of(query), secret_params());
    assert_eq!(params_of(query)["n"], Value::Integer(424242));
}

#[test]
fn a_saved_query_from_before_the_switch_keeps_its_values() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(STORE_FILE);
    // No path in the Cypher text: a fixed one, so Windows backslashes do
    // not meet a string literal.
    let id = StoreIdentity::new("/data/old.rl", None);
    let value_json = serde_json::to_string(&Value::Integer(5)).unwrap();
    assert!(!value_json.contains('\''), "{value_json}");
    let schema = format!("CREATE (:SettingsSchema {{version: {SCHEMA_VERSION}}})");
    let database = format!(
        "CREATE (d:Database {{key: '{}', path: '/data/old.rl'}})\
         -[:HAS_SAVED_QUERY]->(q:SavedQuery {{name: 'Old', statement: 'RETURN $n', order: 0}})\
         -[:HAS_PARAMETER]->(:SavedParameter {{name: 'n', value_json: '{value_json}', order: 0}})",
        id.key()
    );
    write_raw_store(&path, &[&schema, &database]);

    let store = SettingsStore::at(dir.path());
    let prefs = store.load_database(&id).unwrap();
    assert_eq!(store.notice(), None);
    assert_eq!(
        prefs.saved_queries,
        [SavedQuery {
            name: "Old".into(),
            description: String::new(),
            statement: "RETURN $n".into(),
            parameters: vec![SavedParameter {
                name: "n".into(),
                value: Value::Integer(5),
            }],
            keeps_values: true,
            parameter_names: Vec::new(),
        }]
    );
}

#[test]
fn a_zero_timeout_is_saved_as_the_default() {
    // The timeout is always on (ADR-0048): a zero is written as 30 s.
    let dir = tempfile::tempdir().unwrap();
    let store = SettingsStore::at(dir.path());
    store.update_app(|app| app.default_guardrails.timeout_secs = 0);
    store.flush().unwrap();
    drop(store);

    let stored = read_raw(
        &dir.path().join(STORE_FILE),
        "MATCH (a:AppSettings) RETURN a.timeout_secs",
    );
    assert_eq!(
        stored,
        [[relate::Value::Int(i64::from(DEFAULT_TIMEOUT_SECS))]]
    );
    let app = SettingsStore::at(dir.path()).load_app();
    assert_eq!(app.default_guardrails.timeout_secs, 30);
}

#[test]
fn a_zero_timeout_in_the_store_is_read_as_the_default() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(STORE_FILE);
    let schema = format!("CREATE (:SettingsSchema {{version: {SCHEMA_VERSION}}})");
    write_raw_store(
        &path,
        &[
            &schema,
            "CREATE (:AppSettings {theme: 'dark', timeout_secs: 0, safe_mode: false, row_limit: 0})",
        ],
    );

    let store = SettingsStore::at(dir.path());
    let app = store.load_app();
    assert_eq!(store.notice(), None);
    assert_eq!(app.theme, ThemeChoice::Dark);
    assert_eq!(app.default_guardrails.timeout_secs, 30);
    assert!(!app.default_guardrails.safe_mode);
    assert_eq!(app.default_guardrails.row_limit, 0, "0 is no display limit");
}

#[test]
fn a_save_takes_the_lease_and_releases_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(STORE_FILE);
    let store = SettingsStore::at(dir.path());
    store.update_app(|app| app.theme = ThemeChoice::Dark);
    store.flush().unwrap();

    // After the save, the lease is free: a reader and then a writer open it.
    assert_eq!(
        read_raw(&path, "MATCH (a:AppSettings) RETURN a.theme"),
        [[relate::Value::String("dark".into())]]
    );
    drop(relate::Database::open(path.to_str().unwrap()).unwrap());

    // Between saves, a second store reads what the first wrote.
    let second = SettingsStore::at(dir.path());
    assert_eq!(second.load_app().theme, ThemeChoice::Dark);
    store.update_app(|app| app.theme = ThemeChoice::Light);
    store.flush().unwrap();
    assert_eq!(
        SettingsStore::at(dir.path()).load_app().theme,
        ThemeChoice::Light
    );
}

/// Runs this test binary again as a child running `test`, with `mode` and the
/// store path in [`CHILD_ENV`].
fn child(test: &str, mode: &str, path: &Path) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([test, "--exact", "--nocapture", "--test-threads=1"])
        .env(CHILD_ENV, format!("{mode}|{}", path.display()));
    command
}

fn child_request() -> Option<(String, PathBuf)> {
    let value = std::env::var(CHILD_ENV).ok()?;
    let (mode, path) = value.split_once('|')?;
    Some((mode.to_owned(), PathBuf::from(path)))
}

/// Child helper: reads the store and prints the theme, or holds its writer
/// lease until standard input closes. Does nothing in a normal run.
#[test]
fn child_helper() {
    let Some((mode, path)) = child_request() else {
        return;
    };
    match mode.as_str() {
        "read" => {
            let store = SettingsStore::at(path.parent().unwrap());
            println!(
                "CHILD theme={:?} notice={:?}",
                store.load_app().theme,
                store.notice()
            );
        }
        "hold" => {
            let db = relate::Database::open(path.to_str().unwrap()).unwrap();
            println!("CHILD HELD");
            std::io::stdout().flush().unwrap();
            let mut rest = Vec::new();
            let _ = std::io::stdin().read_to_end(&mut rest);
            drop(db);
        }
        other => panic!("unknown child mode {other}"),
    }
}

#[test]
fn another_process_reads_between_saves_and_is_locked_out_while_held() {
    if child_request().is_some() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(STORE_FILE);
    let store = SettingsStore::at(dir.path());
    store.update_app(|app| app.theme = ThemeChoice::Light);
    store.flush().unwrap();

    // Another process reads the store between saves.
    let output = child("child_helper", "read", &path).output().unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{text}");
    assert!(text.contains("CHILD theme=Light notice=None"), "{text}");

    // Another process holds the writer lease: a save retries, then stops, with
    // the notice, and a new store runs on defaults.
    let mut holder = child("child_helper", "hold", &path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(holder.stdout.take().unwrap()).lines();
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let line = lines.next().expect("the child printed").unwrap();
        if line.contains("CHILD HELD") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the child did not take the lease"
        );
    }

    let started = Instant::now();
    store.update_app(|app| app.theme = ThemeChoice::Dark);
    let err = store.flush().unwrap_err();
    assert!(
        matches!(
            &err,
            SettingsError::Unavailable(SettingsNotice::Locked { .. })
        ),
        "{err}"
    );
    assert!(
        started.elapsed() >= Duration::from_millis(400),
        "it retried first"
    );
    let blocked = SettingsStore::at(dir.path());
    assert_eq!(blocked.load_app().theme, ThemeChoice::Auto);
    assert!(matches!(
        blocked.notice(),
        Some(SettingsNotice::Locked { .. })
    ));

    drop(holder.stdin.take());
    assert!(holder.wait().unwrap().success());
    // The store as last saved, before the lease was taken.
    assert_eq!(
        SettingsStore::at(dir.path()).load_app().theme,
        ThemeChoice::Light
    );
}

#[test]
fn api_keys_go_through_secrets_not_settings() {
    let dir = tempfile::tempdir().unwrap();
    let store = SettingsStore::at(dir.path());
    let secrets = MemorySecrets::new();
    let key = SecretKey::ApiKey(ModelProvider::OpenAi);

    let app = AppSettings {
        model: Some(ModelChoice {
            provider: ModelProvider::OpenAi,
            model: "m".into(),
        }),
        ..AppSettings::default()
    };
    secrets
        .set(key, &SecretValue::new("sk-kept-in-the-keychain"))
        .unwrap();
    store.save_app(&app);
    store.flush().unwrap();

    for entry in walk(dir.path()) {
        let bytes = fs::read(&entry).unwrap();
        let needle = b"sk-kept-in-the-keychain";
        assert!(
            !bytes.windows(needle.len()).any(|w| w == needle),
            "{}",
            entry.display()
        );
    }
    assert_eq!(
        secrets.get(key).unwrap().unwrap().expose(),
        "sk-kept-in-the-keychain"
    );
}

/// What is in a folder: each file's path below it, its size and a hash of its bytes,
/// in order. `None` when the folder does not exist. Only reads.
fn snapshot(root: &Path) -> Option<Vec<(PathBuf, u64, u64)>> {
    use std::hash::{DefaultHasher, Hasher};
    if !root.exists() {
        return None;
    }
    let mut files: Vec<_> = walk(root)
        .into_iter()
        .map(|path| {
            let bytes = fs::read(&path).unwrap_or_default();
            let mut hasher = DefaultHasher::new();
            hasher.write(&bytes);
            let relative = path.strip_prefix(root).unwrap().to_path_buf();
            (relative, bytes.len() as u64, hasher.finish())
        })
        .collect();
    files.sort();
    Some(files)
}

#[test]
fn an_override_folder_is_created_and_holds_everything_saved() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("nested").join("new");
    assert!(!dir.exists());
    let real = default_root();
    let before = real.as_deref().and_then(snapshot);

    let (store, source) = SettingsStore::open_with(Some(&dir), None, tmp.path()).unwrap();
    assert_eq!(source, RootSource::Flag);
    assert_eq!(store.root(), dir);
    assert!(dir.is_dir(), "the folder is created when it is missing");

    let mut app = AppSettings::default();
    app.shell.sidebar.width = 280.;
    app.push_recent(tmp.path().join("news.rl"));
    store.save_app(&app);
    let id = StoreIdentity::new(tmp.path().join("news.rl"), Some("store-1".into()));
    store.save_database(&id, &sample_preferences());
    store.flush().unwrap();

    assert_eq!(store.store_path(), dir.join(STORE_FILE));
    assert_eq!(walk(&dir), [dir.join(STORE_FILE)]);
    let loaded = SettingsStore::at(&dir).load_app();
    assert_eq!(loaded.shell.sidebar.width, 280.);
    assert_eq!(loaded.recents.len(), 1);

    // The real settings folder is read, never written: its listing and every
    // file's bytes are the same as before.
    assert_eq!(real.as_deref().and_then(snapshot), before);
}

#[test]
fn an_override_from_the_environment_or_a_relative_path_is_created() {
    let tmp = tempfile::tempdir().unwrap();
    let env_dir = tmp.path().join("from-env");
    let (store, source) =
        SettingsStore::open_with(None, Some(env_dir.as_os_str()), tmp.path()).unwrap();
    assert_eq!(source, RootSource::Environment);
    assert_eq!(store.root(), env_dir);
    assert!(env_dir.is_dir());

    // Both given: only the flag's folder is used and created.
    let flag_dir = tmp.path().join("from-flag");
    let unused = tmp.path().join("unused-env");
    let (store, source) =
        SettingsStore::open_with(Some(&flag_dir), Some(unused.as_os_str()), tmp.path()).unwrap();
    assert_eq!(source, RootSource::Flag);
    assert_eq!(store.root(), flag_dir);
    assert!(flag_dir.is_dir());
    assert!(!unused.exists());

    // A relative path is taken from the current folder.
    let relative = Path::new("rel").join("settings");
    let (store, _) = SettingsStore::open_with(Some(&relative), None, tmp.path()).unwrap();
    assert_eq!(store.root(), tmp.path().join("rel").join("settings"));
    // Saving what is already there writes nothing; a change is written.
    store.save_app(&AppSettings::default());
    store.flush().unwrap();
    assert!(
        !tmp.path()
            .join("rel")
            .join("settings")
            .join(STORE_FILE)
            .exists()
    );
    store.update_app(|app| app.theme = ThemeChoice::Light);
    store.flush().unwrap();
    assert!(
        tmp.path()
            .join("rel")
            .join("settings")
            .join(STORE_FILE)
            .is_file()
    );
}

#[test]
fn an_override_that_names_a_file_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("settings.rl");
    fs::write(&file, b"not a folder").unwrap();
    let err = SettingsStore::open_with(Some(&file), None, tmp.path()).unwrap_err();
    assert!(matches!(err, SettingsError::Io { .. }), "{err}");
    assert_eq!(fs::read(&file).unwrap(), b"not a folder");
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(walk(&path));
        } else {
            files.push(path);
        }
    }
    files.sort();
    files
}

#[test]
fn the_clock_is_not_needed_to_order_history() {
    // Entries recorded in the same millisecond keep the order they were recorded.
    let dir = tempfile::tempdir().unwrap();
    let id = StoreIdentity::new(dir.path().join("a.rl"), None);
    let store = SettingsStore::at(dir.path());
    let now = SystemTime::now();
    for i in 0..3 {
        store.record_history(
            &id,
            HistoryEntry {
                at: now,
                ..entry(&format!("RETURN {i}"), 0)
            },
        );
    }
    store.flush().unwrap();
    let statements: Vec<_> = SettingsStore::at(dir.path())
        .history(&id)
        .unwrap()
        .into_iter()
        .map(|e| e.statement)
        .collect();
    assert_eq!(statements, ["RETURN 2", "RETURN 1", "RETURN 0"]);
}

// --- Guardrails per database (issues #276, #321) -------------------------------

fn chosen_guardrails() -> DatabaseGuardrails {
    DatabaseGuardrails {
        timeout: Some(Duration::from_secs(45)),
        safe_mode: Some(false),
        row_limit: Some(RememberedRowLimit::All),
    }
}

#[test]
fn guardrails_come_back_after_a_restart_for_their_database_only() {
    let dir = tempfile::tempdir().unwrap();
    let a = StoreIdentity::new(dir.path().join("a.rl"), None);
    let b = StoreIdentity::new(dir.path().join("b.rl"), Some("b-id".into()));
    let store = SettingsStore::at(dir.path());
    assert_eq!(
        store.load_guardrails(&a).unwrap(),
        None,
        "nothing saved yet"
    );
    store.save_guardrails(&a, chosen_guardrails());
    assert_eq!(
        store.load_guardrails(&a).unwrap(),
        Some(chosen_guardrails()),
        "read back while queued"
    );
    store.flush().unwrap();
    drop(store);

    let reopened = SettingsStore::at(dir.path());
    assert_eq!(reopened.notice(), None);
    assert_eq!(
        reopened.load_guardrails(&a).unwrap(),
        Some(chosen_guardrails())
    );
    assert_eq!(reopened.load_guardrails(&b).unwrap(), None, "unaffected");

    // A later choice replaces the first; the first N rows round-trip too.
    let later = DatabaseGuardrails {
        timeout: Some(Duration::from_millis(1_500)),
        safe_mode: Some(true),
        row_limit: Some(RememberedRowLimit::First(250)),
    };
    reopened.save_guardrails(&a, later);
    reopened.flush().unwrap();
    drop(reopened);
    let store = SettingsStore::at(dir.path());
    assert_eq!(store.load_guardrails(&a).unwrap(), Some(later));
    drop(store);
    let nodes = read_raw(
        &dir.path().join(STORE_FILE),
        "MATCH (g:QueryGuardrails) RETURN count(g)",
    );
    assert_eq!(nodes, [[relate::Value::Int(1)]], "replaced, not added");
}

#[test]
fn guardrails_and_preferences_are_saved_apart_and_keep_each_other() {
    // The lost-update hazard of issue #245 does not apply: neither save
    // rewrites the other's nodes, in either order.
    let dir = tempfile::tempdir().unwrap();
    let id = StoreIdentity::new(dir.path().join("a.rl"), None);
    let store = SettingsStore::at(dir.path());

    // Guardrails first, then preferences, in separate writes.
    store.save_guardrails(&id, chosen_guardrails());
    store.flush().unwrap();
    store.save_database(&id, &sample_preferences());
    store.flush().unwrap();
    let reopened = SettingsStore::at(dir.path());
    assert_eq!(
        reopened.load_guardrails(&id).unwrap(),
        Some(chosen_guardrails())
    );
    assert_eq!(reopened.load_database(&id).unwrap(), sample_preferences());
    drop(reopened);

    // Preferences first, then guardrails: saved queries are kept.
    let other = StoreIdentity::new(dir.path().join("b.rl"), None);
    store.save_database(&other, &sample_preferences());
    store.flush().unwrap();
    store.save_guardrails(&other, chosen_guardrails());
    store.flush().unwrap();
    // And both queued into one write.
    let third = StoreIdentity::new(dir.path().join("c.rl"), None);
    store.save_guardrails(&third, chosen_guardrails());
    store.save_database(&third, &sample_preferences());
    store.flush().unwrap();
    drop(store);

    let reopened = SettingsStore::at(dir.path());
    for id in [&other, &third] {
        let prefs = reopened.load_database(id).unwrap();
        assert!(!prefs.saved_queries.is_empty());
        assert_eq!(prefs, sample_preferences());
        assert_eq!(
            reopened.load_guardrails(id).unwrap(),
            Some(chosen_guardrails())
        );
    }
}

#[test]
fn a_store_at_schema_two_is_migrated_and_keeps_its_preferences() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(STORE_FILE);
    // A store as the build before issue #276 wrote it: version 2, a database
    // with a saved query, and no guardrails. A fixed path keeps Windows
    // backslashes out of the Cypher text.
    let id = StoreIdentity::new("/data/old.rl", None);
    let database = format!(
        "CREATE (d:Database {{key: '{}', path: '/data/old.rl'}})\
         -[:HAS_SAVED_QUERY]->(:SavedQuery {{name: 'Old', statement: 'RETURN 1', order: 0, \
         keeps_values: true}})",
        id.key()
    );
    write_raw_store(
        &path,
        &[
            "CREATE (:SettingsSchema {version: 2})",
            "CREATE (:AppSettings {theme: 'light'})",
            &database,
        ],
    );

    let store = SettingsStore::at(dir.path());
    assert_eq!(store.load_app().theme, ThemeChoice::Light);
    assert_eq!(store.notice(), None);
    let prefs = store.load_database(&id).unwrap();
    assert_eq!(prefs.saved_queries.len(), 1);
    assert_eq!(prefs.saved_queries[0].name, "Old");
    assert_eq!(store.load_guardrails(&id).unwrap(), None, "the defaults");

    // Saving guardrails then keeps the saved query.
    store.save_guardrails(&id, chosen_guardrails());
    store.flush().unwrap();
    drop(store);
    let version = read_raw(&path, "MATCH (s:SettingsSchema) RETURN s.version");
    assert_eq!(version, [[relate::Value::Int(SCHEMA_VERSION as i64)]]);
    let store = SettingsStore::at(dir.path());
    assert_eq!(store.load_database(&id).unwrap(), prefs);
    assert_eq!(
        store.load_guardrails(&id).unwrap(),
        Some(chosen_guardrails())
    );
}

#[test]
fn guardrails_are_not_saved_into_a_store_from_a_newer_app() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(STORE_FILE);
    let schema = format!(
        "CREATE (:SettingsSchema {{version: {}}})",
        SCHEMA_VERSION + 1
    );
    write_raw_store(&path, &[&schema]);
    let before = fs::read(&path).unwrap();

    let store = SettingsStore::at(dir.path());
    assert!(matches!(
        store.notice(),
        Some(SettingsNotice::NewerApp { found, .. }) if found == SCHEMA_VERSION + 1
    ));
    let id = StoreIdentity::new(dir.path().join("a.rl"), None);
    store.save_guardrails(&id, chosen_guardrails());
    assert!(store.flush().is_err());
    assert_eq!(store.load_guardrails(&id).unwrap(), None);
    // A save of one pill is refused the same way.
    store.save_guardrails(
        &id,
        DatabaseGuardrails {
            timeout: Some(Duration::from_secs(45)),
            ..DatabaseGuardrails::default()
        },
    );
    assert!(store.flush().is_err());
    assert_eq!(store.load_guardrails(&id).unwrap(), None);
    drop(store);
    assert_eq!(fs::read(&path).unwrap(), before, "byte for byte");
}

#[test]
fn unreadable_saved_guardrails_give_the_defaults() {
    // Each pill is read on its own (issue #321): one that is absent or cannot
    // be read follows the default, and the others are kept. A zero timeout is
    // never read: the timeout is always on (ADR-0048).
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(STORE_FILE);
    let zero = StoreIdentity::new("/data/zero.rl", None);
    let partial = StoreIdentity::new("/data/partial.rl", None);
    let unreadable = StoreIdentity::new("/data/unreadable.rl", None);
    let schema = format!("CREATE (:SettingsSchema {{version: {SCHEMA_VERSION}}})");
    let zero_node = format!(
        "CREATE (:Database {{key: '{}', path: '/data/zero.rl'}})-[:HAS_GUARDRAILS]->\
         (:QueryGuardrails {{timeout_ms: 0, safe_mode: true, row_limit: 10, all_rows: false}})",
        zero.key()
    );
    let partial_node = format!(
        "CREATE (:Database {{key: '{}', path: '/data/partial.rl'}})-[:HAS_GUARDRAILS]->\
         (:QueryGuardrails {{timeout_ms: 5000, all_rows: true}})",
        partial.key()
    );
    let unreadable_node = format!(
        "CREATE (:Database {{key: '{}', path: '/data/unreadable.rl'}})-[:HAS_GUARDRAILS]->\
         (:QueryGuardrails {{timeout_ms: -5, safe_mode: 'yes', row_limit: 0, all_rows: 'no'}})",
        unreadable.key()
    );
    write_raw_store(
        &path,
        &[&schema, &zero_node, &partial_node, &unreadable_node],
    );

    let store = SettingsStore::at(dir.path());
    assert_eq!(store.notice(), None);
    assert_eq!(
        store.load_guardrails(&zero).unwrap(),
        Some(DatabaseGuardrails {
            timeout: None,
            safe_mode: Some(true),
            row_limit: Some(RememberedRowLimit::First(10)),
        })
    );
    assert_eq!(
        store.load_guardrails(&partial).unwrap(),
        Some(DatabaseGuardrails {
            timeout: Some(Duration::from_secs(5)),
            safe_mode: None,
            row_limit: Some(RememberedRowLimit::All),
        })
    );
    assert_eq!(store.load_guardrails(&unreadable).unwrap(), None);
}

#[test]
fn one_changed_pill_leaves_the_others_following_the_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let id = StoreIdentity::new(dir.path().join("a.rl"), None);
    let timeout_only = DatabaseGuardrails {
        timeout: Some(Duration::from_secs(45)),
        ..DatabaseGuardrails::default()
    };
    let store = SettingsStore::at(dir.path());
    store.save_guardrails(&id, timeout_only);
    store.flush().unwrap();
    drop(store);

    let reopened = SettingsStore::at(dir.path());
    assert_eq!(reopened.load_guardrails(&id).unwrap(), Some(timeout_only));
    drop(reopened);
    // The pills not changed are not stored.
    let raw = read_raw(
        &dir.path().join(STORE_FILE),
        "MATCH (g:QueryGuardrails) RETURN g.timeout_ms, g.safe_mode, g.row_limit, g.all_rows",
    );
    assert_eq!(
        raw,
        [[
            relate::Value::Int(45_000),
            relate::Value::Null,
            relate::Value::Null,
            relate::Value::Null,
        ]]
    );

    // A second pill changed later joins the first; the third still follows
    // the defaults.
    let store = SettingsStore::at(dir.path());
    let both = DatabaseGuardrails {
        row_limit: Some(RememberedRowLimit::First(250)),
        ..timeout_only
    };
    store.save_guardrails(&id, both);
    store.flush().unwrap();
    drop(store);
    let reopened = SettingsStore::at(dir.path());
    assert_eq!(reopened.load_guardrails(&id).unwrap(), Some(both));
    drop(reopened);
    let raw = read_raw(
        &dir.path().join(STORE_FILE),
        "MATCH (g:QueryGuardrails) RETURN g.timeout_ms, g.safe_mode, g.row_limit, g.all_rows",
    );
    assert_eq!(
        raw,
        [[
            relate::Value::Int(45_000),
            relate::Value::Null,
            relate::Value::Int(250),
            relate::Value::Bool(false),
        ]]
    );
}

#[test]
fn a_schema_3_store_is_migrated_and_its_guardrails_read_as_chosen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(STORE_FILE);
    // A store as the build of issue #276 wrote it: version 3, a database with
    // a saved query and all three pills saved. Which of them were chosen is
    // not known, so all three are read as chosen. A fixed path keeps Windows
    // backslashes out of the Cypher text.
    let id = StoreIdentity::new("/data/three.rl", None);
    let database = format!(
        "CREATE (d:Database {{key: '{}', path: '/data/three.rl'}})\
         -[:HAS_SAVED_QUERY]->(:SavedQuery {{name: 'Old', statement: 'RETURN 1', order: 0, \
         keeps_values: true}})",
        id.key()
    );
    let guardrails = format!(
        "MATCH (d:Database {{key: '{}'}}) CREATE (d)-[:HAS_GUARDRAILS]->\
         (:QueryGuardrails {{timeout_ms: 45000, safe_mode: false, row_limit: 250, \
         all_rows: false}})",
        id.key()
    );
    write_raw_store(
        &path,
        &[
            "CREATE (:SettingsSchema {version: 3})",
            "CREATE (:AppSettings {theme: 'light', row_limit: 77})",
            &database,
            &guardrails,
        ],
    );

    let store = SettingsStore::at(dir.path());
    assert_eq!(store.notice(), None);
    assert_eq!(store.load_app().theme, ThemeChoice::Light);
    assert_eq!(store.load_app().default_guardrails.row_limit, 77);
    let prefs = store.load_database(&id).unwrap();
    assert_eq!(prefs.saved_queries.len(), 1);
    assert_eq!(
        store.load_guardrails(&id).unwrap(),
        Some(DatabaseGuardrails {
            timeout: Some(Duration::from_secs(45)),
            safe_mode: Some(false),
            row_limit: Some(RememberedRowLimit::First(250)),
        })
    );
    drop(store);

    let version = read_raw(&path, "MATCH (s:SettingsSchema) RETURN s.version");
    assert_eq!(
        version,
        [[relate::Value::Int(SCHEMA_VERSION as i64)]],
        "migrated to this build's version"
    );
    let raw = read_raw(
        &path,
        "MATCH (g:QueryGuardrails) RETURN g.timeout_ms, g.safe_mode, g.row_limit, g.all_rows",
    );
    assert_eq!(
        raw,
        [[
            relate::Value::Int(45_000),
            relate::Value::Bool(false),
            relate::Value::Int(250),
            relate::Value::Bool(false),
        ]],
        "the guardrails are kept as they were"
    );
}

// --- Two handles on one folder (issue #245) -----------------------------------
//
// Each `SettingsStore::at` is its own handle, with its own copy in memory and
// its own writer thread, as a second window's shell in tests or a second
// running copy of the app has. A save writes only the fields its handle
// changed, merged under the writer lease with what the store holds.

fn moved_layout(app: &mut AppSettings) {
    app.shell.window = Some(WindowPlacement {
        bounds: Rect::new(40., 30., 1200., 800.),
        maximized: false,
    });
    app.shell.sidebar.width = 310.;
}

#[test]
fn a_setting_saved_by_one_handle_survives_another_handles_layout_save() {
    let dir = tempfile::tempdir().unwrap();
    let a = SettingsStore::at(dir.path());
    let b = SettingsStore::at(dir.path());
    a.load_app();
    b.load_app();

    b.update_app(|app| app.theme = ThemeChoice::Light);
    b.flush().unwrap();
    // `a` still holds the theme it loaded; its layout save must not write it.
    assert_eq!(a.load_app().theme, AppSettings::default().theme);
    a.update_app(moved_layout);
    a.flush().unwrap();
    drop(a);
    drop(b);

    let loaded = SettingsStore::at(dir.path()).load_app();
    assert_eq!(loaded.theme, ThemeChoice::Light, "b's theme is kept");
    let mut expected = AppSettings::default();
    moved_layout(&mut expected);
    assert_eq!(loaded.shell, expected.shell, "a's layout is saved");
}

#[test]
fn settings_saved_by_two_handles_on_an_existing_store_keep_each_other() {
    let dir = tempfile::tempdir().unwrap();
    let seed = SettingsStore::at(dir.path());
    seed.update_app(|app| app.default_guardrails.row_limit = 77);
    seed.flush().unwrap();
    drop(seed);

    let a = SettingsStore::at(dir.path());
    let b = SettingsStore::at(dir.path());
    a.load_app();
    b.load_app();
    b.update_app(|app| {
        app.theme = ThemeChoice::Dark;
        app.push_recent(dir.path().join("b.rl"));
    });
    b.flush().unwrap();
    // Two changes from `a` combined into one pending save, then a third.
    a.update_app(moved_layout);
    a.update_app(|app| app.history_stores_values = true);
    a.flush().unwrap();
    a.update_app(|app| app.shell.inspector.collapsed = true);
    a.flush().unwrap();
    drop(a);
    drop(b);

    let loaded = SettingsStore::at(dir.path()).load_app();
    assert_eq!(loaded.theme, ThemeChoice::Dark);
    assert_eq!(loaded.recents, vec![dir.path().join("b.rl")]);
    assert_eq!(loaded.default_guardrails.row_limit, 77);
    assert!(loaded.history_stores_values);
    assert_eq!(loaded.shell.sidebar.width, 310.);
    assert!(loaded.shell.inspector.collapsed);
}

#[test]
fn a_field_both_handles_changed_keeps_the_last_write() {
    // The merge is by field: a field is one value, so when both handles
    // change it the later save wins, whole. The recents are one field.
    let dir = tempfile::tempdir().unwrap();
    let a = SettingsStore::at(dir.path());
    let b = SettingsStore::at(dir.path());
    a.load_app();
    b.load_app();
    b.update_app(|app| {
        app.theme = ThemeChoice::Light;
        app.push_recent(dir.path().join("b.rl"));
    });
    b.flush().unwrap();
    a.update_app(|app| {
        app.theme = ThemeChoice::Dark;
        app.push_recent(dir.path().join("a.rl"));
    });
    a.flush().unwrap();
    drop(a);
    drop(b);

    let loaded = SettingsStore::at(dir.path()).load_app();
    assert_eq!(loaded.theme, ThemeChoice::Dark);
    assert_eq!(loaded.recents, vec![dir.path().join("a.rl")]);
}

fn saved_query(name: &str) -> SavedQuery {
    SavedQuery {
        name: name.into(),
        description: String::new(),
        statement: "MATCH (n) RETURN n LIMIT $n".into(),
        parameters: vec![SavedParameter {
            name: "n".into(),
            value: Value::Integer(5),
        }],
        keeps_values: true,
        parameter_names: Vec::new(),
    }
}

fn chosen_lenses(prefs: &mut DatabasePreferences) {
    prefs.lenses.last_lens = Some(Lens::Time);
    prefs.lenses.time_date = Some(PropertyRef {
        label: "Event".into(),
        property: "at".into(),
    });
    prefs.lenses.time_grain = Some(TimeGrain::Month);
    prefs
        .label_colours
        .assign("Event", ColourSlot::new(2).unwrap());
}

/// Two handles load one database's preferences. One saves another saved
/// query; the other, from its own older copy, saves lenses and label colours.
/// `queries_first` says which saves first. A fresh handle reads both.
fn two_handles_save_one_database(queries_first: bool) {
    let dir = tempfile::tempdir().unwrap();
    let id = StoreIdentity::new(dir.path().join("a.rl"), None);
    let seed = SettingsStore::at(dir.path());
    let mut start = DatabasePreferences::default();
    start.saved_queries.push(saved_query("kept"));
    seed.save_database(&id, &start);
    seed.flush().unwrap();
    drop(seed);

    let a = SettingsStore::at(dir.path());
    let b = SettingsStore::at(dir.path());
    let mut a_prefs = a.load_database(&id).unwrap();
    let mut b_prefs = b.load_database(&id).unwrap();
    assert_eq!(a_prefs, start);
    assert_eq!(b_prefs, start);

    let save_query = |store: &SettingsStore, prefs: &mut DatabasePreferences| {
        prefs.saved_queries.push(saved_query("added"));
        store.save_database(&id, prefs);
        store.flush().unwrap();
    };
    let save_lenses = |store: &SettingsStore, prefs: &mut DatabasePreferences| {
        chosen_lenses(prefs);
        store.save_database(&id, prefs);
        store.flush().unwrap();
    };
    if queries_first {
        save_query(&b, &mut b_prefs);
        save_lenses(&a, &mut a_prefs);
    } else {
        save_lenses(&a, &mut a_prefs);
        save_query(&b, &mut b_prefs);
    }
    drop(a);
    drop(b);

    let mut expected = start;
    expected.saved_queries.push(saved_query("added"));
    chosen_lenses(&mut expected);
    let loaded = SettingsStore::at(dir.path()).load_database(&id).unwrap();
    assert_eq!(loaded, expected);
}

#[test]
fn saved_queries_and_lenses_survive_a_save_from_another_handle() {
    two_handles_save_one_database(true);
}

#[test]
fn lenses_and_label_colours_survive_a_saved_query_from_another_handle() {
    two_handles_save_one_database(false);
}

#[test]
fn a_queued_row_edit_cannot_restore_revoked_sample_sharing() {
    let dir = tempfile::tempdir().unwrap();
    let id = StoreIdentity::new(dir.path().join("database.rl"), None);
    let store = SettingsStore::at(dir.path());
    let mut original = DatabasePreferences::default();
    original.ai_data.sample_values = true;
    store.save_database(&id, &original);
    store.flush().unwrap();
    let stale = store.load_database(&id).unwrap();
    let mut revoked = stale.clone();
    revoked.ai_data.sample_values = false;
    store.save_database_edit(&id, &stale, &revoked);
    let mut rows = stale.clone();
    rows.ai_data.result_rows = true;
    store.save_database_edit(&id, &stale, &rows);
    let mut expected = revoked;
    expected.ai_data.result_rows = true;
    assert_eq!(store.load_database(&id).unwrap().ai_data, expected.ai_data);
    store.flush().unwrap();
    drop(store);
    let reopened = SettingsStore::at(dir.path());
    assert_eq!(
        reopened.load_database(&id).unwrap().ai_data,
        expected.ai_data
    );
}

#[test]
fn a_handle_merges_against_the_preferences_it_last_saved() {
    // `b` saves twice; `a` loads between the two saves, so its copy has the
    // first saved query only, and its lens save keeps both.
    let dir = tempfile::tempdir().unwrap();
    let id = StoreIdentity::new(dir.path().join("a.rl"), None);
    let b = SettingsStore::at(dir.path());
    let mut b_prefs = DatabasePreferences::default();
    b_prefs.saved_queries.push(saved_query("from b"));
    b.save_database(&id, &b_prefs);
    b.flush().unwrap();

    let a = SettingsStore::at(dir.path());
    let mut a_prefs = a.load_database(&id).unwrap();
    assert_eq!(a_prefs, b_prefs);
    b_prefs.saved_queries.push(saved_query("later from b"));
    b.save_database(&id, &b_prefs);
    b.flush().unwrap();
    chosen_lenses(&mut a_prefs);
    a.save_database(&id, &a_prefs);
    a.flush().unwrap();
    // A second save from `a`, of a field `b` never changed, keeps `b`'s too.
    a_prefs.embedding_model = Some("a-model".into());
    a.save_database(&id, &a_prefs);
    a.flush().unwrap();
    drop(a);
    drop(b);

    let loaded = SettingsStore::at(dir.path()).load_database(&id).unwrap();
    assert_eq!(loaded.saved_queries, b_prefs.saved_queries);
    assert_eq!(loaded.lenses, a_prefs.lenses);
    assert_eq!(loaded.label_colours, a_prefs.label_colours);
    assert_eq!(loaded.embedding_model.as_deref(), Some("a-model"));
}

/// A saved query with a zoned and a local time of day comes back from the
/// store with the same values, and loads into the Params panel as two Time
/// rows (issue #351).
#[test]
fn a_saved_query_with_times_loads_with_the_time_kind() {
    use relatitor_core::query::saved::param_rows_of;
    use relatitor_core::query::{ParamKind, params_from_rows};

    let dir = tempfile::tempdir().unwrap();
    let id = StoreIdentity::new(dir.path().join("a.rl"), None);
    let params = relatitor_core::session::Params::from([
        (
            "at".to_owned(),
            Value::Time(Time {
                time: sample_time(),
                offset_seconds: 5 * 3600 + 45 * 60,
            }),
        ),
        ("local".to_owned(), Value::LocalTime(sample_time())),
    ]);
    let store = SettingsStore::at(dir.path());
    let mut prefs = DatabasePreferences::default();
    prefs.saved_queries.push(new_saved_query(
        "Times".into(),
        "RETURN $at, $local".into(),
        &params,
        true,
    ));
    store.save_database(&id, &prefs);
    store.flush().unwrap();
    drop(store);

    let loaded = SettingsStore::at(dir.path()).load_database(&id).unwrap();
    let query = &loaded.saved_queries[0];
    assert_eq!(params_of(query), params);
    let rows = param_rows_of(query);
    let kinds: Vec<(&str, ParamKind, &str)> = rows
        .iter()
        .map(|row| (row.name.as_str(), row.kind, row.text.as_str()))
        .collect();
    assert_eq!(
        kinds,
        [
            ("at", ParamKind::Time, "09:30:05.12+05:45"),
            ("local", ParamKind::Time, "09:30:05.12"),
        ]
    );
    assert_eq!(params_from_rows(&rows), Ok(params));
}

#[test]
fn a_version_13_settings_store_migrates_and_keeps_accepted_matches() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(STORE_FILE);
    write_raw_store(
        &path,
        &[
            "CREATE (:SettingsSchema {version: 13})",
            "CREATE (:AppSettings {theme: 'light'})",
        ],
    );
    let store = SettingsStore::at(dir.path());
    assert_eq!(store.notice(), None);
    assert_eq!(SCHEMA_VERSION, 15);
    assert_eq!(store.composition("Agent Memory").unwrap(), None);

    let end = |file: &str, text: &str| {
        use relatitor_core::fleet::{Registry, Sources};
        let path = dir.path().join(file);
        write_raw_store(&path, &["CREATE (:Concept)"]);
        let snapshot = Registry::default().scan(&Sources {
            recents: vec![path],
            ..Default::default()
        });
        MatchEnd::reviewed(&snapshot.rows[0], text)
    };
    let composition = Composition {
        ontology_name: "Agent Memory".into(),
        matches: vec![AcceptedMatch {
            label: "Concept".into(),
            left: end("planner", "export API"),
            right: end("researcher", "legacy download endpoint"),
        }],
    };
    store.save_composition(&composition).unwrap();
    drop(store);

    let again = SettingsStore::at(dir.path());
    assert_eq!(
        again.composition("Agent Memory").unwrap(),
        Some(composition.clone())
    );
    assert_eq!(
        again.composition("agent memory").unwrap(),
        None,
        "case-sensitive"
    );
    let mut fewer = composition.clone();
    fewer.matches.clear();
    again.save_composition(&fewer).unwrap();
    assert_eq!(again.composition("Agent Memory").unwrap(), Some(fewer));
    drop(again);

    assert_eq!(
        read_raw(&path, "MATCH (s:SettingsSchema) RETURN s.version"),
        [[relate::Value::Int(15)]]
    );
    assert_eq!(
        read_raw(&path, "MATCH (c:Composition) RETURN size(keys(c))"),
        [[relate::Value::Int(2)]],
        "only key and ontology_name"
    );
    let theme = read_raw(&path, "MATCH (a:AppSettings) RETURN a.theme");
    assert_eq!(theme, [[relate::Value::String("light".into())]]);
}

#[test]
fn a_malformed_accepted_match_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(STORE_FILE);
    let key = Composition::key("Agent Memory");
    write_raw_store(
        &path,
        &[
            &format!("CREATE (:SettingsSchema {{version: {SCHEMA_VERSION}}})"),
            &format!(
                "CREATE (:Composition {{key: '{key}', ontology_name: 'Agent Memory'}})\
                 -[:HAS_ACCEPTED_MATCH]->(:AcceptedMatch {{label: 'Concept', left_path: '/a'}})"
            ),
        ],
    );
    let store = SettingsStore::at(dir.path());
    assert!(matches!(
        store.composition("Agent Memory"),
        Err(SettingsError::Engine(_))
    ));
}

#[test]
fn saving_a_composition_when_saves_are_stopped_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(STORE_FILE);
    write_raw_store(&path, &["CREATE (:SettingsSchema {version: 99})"]);
    let store = SettingsStore::at(dir.path());
    let composition = Composition {
        ontology_name: "Agent Memory".into(),
        matches: Vec::new(),
    };
    assert!(matches!(
        store.save_composition(&composition),
        Err(SettingsError::Unavailable(SettingsNotice::NewerApp { .. }))
    ));
}
