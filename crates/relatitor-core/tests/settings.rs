//! Settings store acceptance tests (issue #7). Every test uses a temporary folder and
//! the in-memory secrets; none touches the real config folder or keychain.

use std::fs;
use std::sync::{Mutex, OnceLock};

use relatitor_core::settings::{
    AppSettings, ColourSlot, DatabasePreferences, DocumentMapping, Lens, MemorySecrets,
    ModelChoice, ModelProvider, PropertyRef, RootSource, SavedQuery, SecretKey, SecretValue,
    Secrets, SettingsError, SettingsStore, StoreIdentity, ThemeChoice, default_root,
};
use relatitor_core::shell::{Rect, ShellLayout, WindowPlacement};

/// Collects warnings so a test can check that one was logged.
struct CaptureLogger {
    lines: Mutex<Vec<String>>,
}

impl log::Log for CaptureLogger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() <= log::Level::Warn
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            self.lines
                .lock()
                .unwrap()
                .push(format!("{} {}", record.level(), record.args()));
        }
    }

    fn flush(&self) {}
}

fn logger() -> &'static CaptureLogger {
    static LOGGER: OnceLock<&'static CaptureLogger> = OnceLock::new();
    LOGGER.get_or_init(|| {
        let logger: &'static CaptureLogger = Box::leak(Box::new(CaptureLogger {
            lines: Mutex::new(Vec::new()),
        }));
        log::set_logger(logger).expect("no other logger in this test binary");
        log::set_max_level(log::LevelFilter::Warn);
        logger
    })
}

fn warnings_mentioning(needle: &str) -> Vec<String> {
    logger()
        .lines
        .lock()
        .unwrap()
        .iter()
        .filter(|line| line.starts_with("WARN") && line.contains(needle))
        .cloned()
        .collect()
}

fn sample_preferences() -> DatabasePreferences {
    let mut prefs = DatabasePreferences::default();
    prefs
        .label_colours
        .assign("Person", ColourSlot::new(0).unwrap());
    prefs
        .label_colours
        .assign("Place", ColourSlot::new(1).unwrap());
    prefs
        .graph_style
        .labels
        .entry("Person".into())
        .or_default()
        .caption = Some("name".into());
    prefs
        .graph_style
        .relationships
        .entry("KNOWS".into())
        .or_default()
        .width_by = Some("weight".into());
    prefs.saved_queries.push(SavedQuery {
        name: "People".into(),
        statement: "MATCH (p:Person) RETURN p LIMIT $n".into(),
    });
    prefs.lenses.last_lens = Some(Lens::Map);
    prefs.lenses.map_point = Some(PropertyRef {
        label: "Place".into(),
        property: "location".into(),
    });
    prefs.ai_data.sample_values = true;
    prefs.embedding_model = Some("text-embedding-3-small".into());
    prefs.document_mapping = Some(DocumentMapping {
        document_label: "Document".into(),
        chunk_label: "Chunk".into(),
        chunk_to_document: "PART_OF".into(),
        next_chunk: "NEXT".into(),
        chunk_to_entity: "MENTIONS".into(),
    });
    prefs
}

#[test]
fn settings_survive_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let store_id = StoreIdentity::new(dir.path().join("news.rl"), Some("store-1".into()));

    let mut app = AppSettings {
        theme: ThemeChoice::Dark,
        model: Some(ModelChoice {
            provider: ModelProvider::Anthropic,
            model: "a-model".into(),
        }),
        ..AppSettings::default()
    };
    app.push_recent(dir.path().join("news.rl"));
    app.watch_folder(dir.path().join("data"));
    app.default_guardrails.row_limit = 250;
    let prefs = sample_preferences();

    {
        let store = SettingsStore::at(dir.path());
        store.save_app(&app).unwrap();
        store.save_database(&store_id, &prefs).unwrap();
    }

    // A new store over the same folder stands in for the next launch.
    let store = SettingsStore::at(dir.path());
    let loaded_app = store.load_app().unwrap();
    assert!(loaded_app.recovered.is_none());
    assert_eq!(loaded_app.value, app);

    let loaded_prefs = store.load_database(&store_id).unwrap();
    assert!(loaded_prefs.recovered.is_none());
    assert_eq!(loaded_prefs.value, prefs);

    // Another store, or the same path with another id, has its own preferences.
    let other = StoreIdentity::new(dir.path().join("news.rl"), Some("store-2".into()));
    assert_eq!(
        store.load_database(&other).unwrap().value,
        DatabasePreferences::default()
    );
}

#[test]
fn window_and_panel_sizes_survive_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = AppSettings::default();
    app.shell.window = Some(WindowPlacement {
        bounds: Rect::new(120., 64., 1400., 900.),
        maximized: false,
    });
    app.shell.sidebar.width = 260.;
    app.shell.inspector.collapsed = true;
    SettingsStore::at(dir.path()).save_app(&app).unwrap();

    let loaded = SettingsStore::at(dir.path()).load_app().unwrap();
    assert!(loaded.recovered.is_none());
    assert_eq!(loaded.value.shell, app.shell);
}

#[test]
fn a_settings_file_from_before_the_shell_layout_still_loads() {
    let dir = tempfile::tempdir().unwrap();
    let store = SettingsStore::at(dir.path());
    // Written by a build that had no `shell` field, at the same schema version.
    fs::write(
        store.app_path(),
        r#"{"schema_version": 1, "theme": "light", "recents": ["/data/a.rl"]}"#,
    )
    .unwrap();

    let loaded = store.load_app().unwrap();
    assert!(loaded.recovered.is_none(), "the file is not moved aside");
    assert_eq!(loaded.value.theme, ThemeChoice::Light);
    assert_eq!(loaded.value.recents.len(), 1);
    assert_eq!(loaded.value.shell, ShellLayout::default());
}

#[test]
fn saved_file_carries_a_schema_version() {
    let dir = tempfile::tempdir().unwrap();
    let store = SettingsStore::at(dir.path());
    store.save_app(&AppSettings::default()).unwrap();
    let json: serde_json::Value =
        serde_json::from_slice(&fs::read(store.app_path()).unwrap()).unwrap();
    assert_eq!(json["schema_version"], 1);
}

#[test]
fn corrupt_settings_file_is_moved_aside_with_a_warning() {
    logger();
    let dir = tempfile::tempdir().unwrap();
    let store = SettingsStore::at(dir.path());
    let path = store.app_path();
    fs::write(&path, "{ this is not json").unwrap();

    let loaded = store.load_app().unwrap();

    assert_eq!(loaded.value, AppSettings::default());
    let recovery = loaded.recovered.expect("the corrupt file is reported");
    assert!(!path.exists(), "the corrupt file is no longer in place");
    assert_eq!(
        fs::read_to_string(&recovery.moved_to).unwrap(),
        "{ this is not json"
    );
    let moved_name = recovery.moved_to.file_name().unwrap().to_string_lossy();
    assert!(
        moved_name.starts_with("settings.json.corrupt-"),
        "{moved_name}"
    );
    let warnings = warnings_mentioning(&recovery.moved_to.display().to_string());
    assert_eq!(warnings.len(), 1, "one warning names the moved file");

    // The next save writes a fresh file, and the next load uses it.
    store.save_app(&AppSettings::default()).unwrap();
    assert!(store.load_app().unwrap().recovered.is_none());
}

#[test]
fn corrupt_database_file_is_moved_aside_with_a_warning() {
    logger();
    let dir = tempfile::tempdir().unwrap();
    let store = SettingsStore::at(dir.path());
    let id = StoreIdentity::new(dir.path().join("a.rl"), None);
    let path = store.database_path(&id);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        &path,
        r#"{"schema_version": 1, "store": {"path": 5}, "preferences": {}}"#,
    )
    .unwrap();

    let loaded = store.load_database(&id).unwrap();

    assert_eq!(loaded.value, DatabasePreferences::default());
    let recovery = loaded.recovered.expect("the corrupt file is reported");
    assert!(!path.exists());
    assert_eq!(
        warnings_mentioning(&recovery.moved_to.display().to_string()).len(),
        1
    );
}

#[test]
fn an_api_key_added_to_the_file_is_never_read_or_written_back() {
    let dir = tempfile::tempdir().unwrap();
    let store = SettingsStore::at(dir.path());
    fs::write(
        store.app_path(),
        r#"{
            "schema_version": 1,
            "theme": "light",
            "api_key": "sk-not-for-files",
            "model": {"provider": "openai", "model": "m", "api_key": "sk-not-for-files"}
        }"#,
    )
    .unwrap();

    let loaded = store.load_app().unwrap();
    assert!(loaded.recovered.is_none());
    assert_eq!(loaded.value.theme, ThemeChoice::Light);
    assert!(!format!("{:?}", loaded.value).contains("sk-not-for-files"));

    store.save_app(&loaded.value).unwrap();
    let written = fs::read_to_string(store.app_path()).unwrap();
    assert!(!written.contains("sk-not-for-files"), "{written}");
    assert!(!written.contains("api_key"), "{written}");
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
    store.save_app(&app).unwrap();

    for entry in walk(dir.path()) {
        let text = fs::read_to_string(&entry).unwrap();
        assert!(
            !text.contains("sk-kept-in-the-keychain"),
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
fn snapshot(root: &std::path::Path) -> Option<Vec<(std::path::PathBuf, u64, u64)>> {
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
    store.save_app(&app).unwrap();
    let id = StoreIdentity::new(tmp.path().join("news.rl"), Some("store-1".into()));
    store.save_database(&id, &sample_preferences()).unwrap();

    assert!(dir.join("settings.json").is_file());
    assert!(store.database_path(&id).starts_with(&dir));
    assert!(store.database_path(&id).is_file());
    let loaded = store.load_app().unwrap().value;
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
    let relative = std::path::Path::new("rel").join("settings");
    let (store, _) = SettingsStore::open_with(Some(&relative), None, tmp.path()).unwrap();
    assert_eq!(store.root(), tmp.path().join("rel").join("settings"));
    store.save_app(&AppSettings::default()).unwrap();
    assert!(
        tmp.path()
            .join("rel")
            .join("settings")
            .join("settings.json")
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

fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(walk(&path));
        } else {
            files.push(path);
        }
    }
    files
}
