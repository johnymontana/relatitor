//! Reading and writing one settings document on disk.
//!
//! A document is a JSON object with a `schema_version` field beside its body. Writes
//! go to a temporary file in the same folder, are flushed to disk and then renamed
//! over the target, so a crash leaves either the old file or the new one. On load the
//! document is migrated up to the current version. A file that cannot be understood is
//! moved aside, a warning is logged and the caller gets defaults.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use super::SettingsError;

/// The field that carries a document's schema version.
pub(crate) const VERSION_FIELD: &str = "schema_version";

/// One step that rewrites a document from version `n` to version `n + 1`.
///
/// The step receives the document without its `schema_version` field and edits it in
/// place. It may fail with a reason, in which case the file is treated as unreadable.
pub(crate) type Migration = fn(&mut Map<String, Value>) -> Result<(), String>;

/// The current schema version for a list of migrations: version 1 needs no steps,
/// and each step adds one.
pub(crate) const fn current_version(migrations: &[Migration]) -> u64 {
    migrations.len() as u64 + 1
}

/// A value read from disk, and what was done if the file could not be used.
#[derive(Debug, Clone, PartialEq)]
pub struct Loaded<T> {
    /// The settings to use: what was on disk, or defaults.
    pub value: T,
    /// Set when the file on disk could not be used and was moved aside.
    pub recovered: Option<Recovery>,
}

/// A settings file that could not be used and was moved aside.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recovery {
    /// Where the unusable file was moved.
    pub moved_to: PathBuf,
    /// Why it could not be used.
    pub reason: String,
}

/// Reads the document at `path` into `T`.
///
/// - No file: `T::default()`, nothing recovered.
/// - A readable file: migrated to the current version and parsed.
/// - A file that is not valid JSON, has no usable version, comes from a newer
///   version of the app, fails a migration or does not match `T`: moved aside,
///   a warning logged, and `T::default()` returned.
///
/// Errors are returned only for I/O failures other than a missing file, so that a
/// file the app cannot read (permissions, a disk error) is never moved or replaced.
pub(crate) fn load<T>(path: &Path, migrations: &[Migration]) -> Result<Loaded<T>, SettingsError>
where
    T: DeserializeOwned + Default,
{
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Ok(Loaded {
                value: T::default(),
                recovered: None,
            });
        }
        Err(source) => {
            return Err(SettingsError::Io {
                path: path.to_path_buf(),
                source,
            });
        }
    };

    match parse(&bytes, migrations) {
        Ok(value) => Ok(Loaded {
            value,
            recovered: None,
        }),
        Err(reason) => {
            let moved_to = move_aside(path)?;
            log::warn!(
                "settings file {} could not be used ({reason}); moved it to {} and using defaults",
                path.display(),
                moved_to.display(),
            );
            Ok(Loaded {
                value: T::default(),
                recovered: Some(Recovery { moved_to, reason }),
            })
        }
    }
}

/// Parses and migrates a document. The error is a reason fit for a log line.
fn parse<T: DeserializeOwned>(bytes: &[u8], migrations: &[Migration]) -> Result<T, String> {
    let value: Value =
        serde_json::from_slice(bytes).map_err(|err| format!("not valid JSON: {err}"))?;
    let Value::Object(mut doc) = value else {
        return Err("not a JSON object".to_owned());
    };
    let version = match doc.remove(VERSION_FIELD) {
        Some(Value::Number(n)) => n
            .as_u64()
            .ok_or_else(|| format!("{VERSION_FIELD} {n} is not a positive whole number"))?,
        Some(other) => return Err(format!("{VERSION_FIELD} {other} is not a number")),
        None => return Err(format!("no {VERSION_FIELD} field")),
    };
    migrate(&mut doc, version, migrations)?;
    serde_json::from_value(Value::Object(doc))
        .map_err(|err| format!("does not match the settings format: {err}"))
}

/// Runs the migrations that take a document from `found` to the current version.
pub(crate) fn migrate(
    doc: &mut Map<String, Value>,
    found: u64,
    migrations: &[Migration],
) -> Result<(), String> {
    let current = current_version(migrations);
    if found == 0 {
        return Err(format!("{VERSION_FIELD} 0 is not a valid version"));
    }
    if found > current {
        return Err(format!(
            "written by a newer version of the app ({VERSION_FIELD} {found}, this build reads up to {current})"
        ));
    }
    for (step, from) in migrations.iter().zip(1u64..).skip((found - 1) as usize) {
        step(doc).map_err(|reason| {
            format!(
                "migration from {VERSION_FIELD} {from} to {} failed: {reason}",
                from + 1
            )
        })?;
    }
    Ok(())
}

/// Writes `value` to `path` as a versioned document, atomically.
pub(crate) fn save<T: Serialize>(
    path: &Path,
    value: &T,
    migrations: &[Migration],
) -> Result<(), SettingsError> {
    let mut doc = Map::new();
    doc.insert(
        VERSION_FIELD.to_owned(),
        Value::from(current_version(migrations)),
    );
    match serde_json::to_value(value).map_err(SettingsError::Serialize)? {
        Value::Object(body) => doc.extend(body),
        _ => unreachable!("settings documents serialize as JSON objects"),
    }
    let mut bytes = serde_json::to_vec_pretty(&doc).map_err(SettingsError::Serialize)?;
    bytes.push(b'\n');
    write_atomic(path, &bytes).map_err(|source| SettingsError::Io {
        path: path.to_path_buf(),
        source,
    })
}

/// Distinguishes temporary files written by one process at the same moment.
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Writes `bytes` to a temporary file beside `path`, flushes it and renames it over
/// `path`. Creates the parent folder if needed.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?
        .to_string_lossy();
    let tmp = dir.join(format!(
        ".{name}.tmp-{}-{}",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));

    let written = (|| {
        let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)
    })();
    if let Err(err) = written {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }

    // Make the rename itself durable. Not every platform can open a folder for this,
    // and the data is already safe in the file, so a failure here is not an error.
    #[cfg(unix)]
    if let Ok(dir) = fs::File::open(dir) {
        let _ = dir.sync_all();
    }
    Ok(())
}

/// Renames an unusable file to `<name>.corrupt-<unix seconds>`, adding a counter if
/// that name is taken, and returns the new path.
fn move_aside(path: &Path) -> Result<PathBuf, SettingsError> {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut target = path.with_file_name(format!("{name}.corrupt-{secs}"));
    let mut n = 1u32;
    while target.exists() {
        target = path.with_file_name(format!("{name}.corrupt-{secs}-{n}"));
        n += 1;
    }
    fs::rename(path, &target).map_err(|source| SettingsError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;
    use serde_json::json;

    #[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
    #[serde(default)]
    struct Doc {
        name: String,
        count: u32,
    }

    fn rename_field(doc: &mut Map<String, Value>) -> Result<(), String> {
        if let Some(v) = doc.remove("title") {
            doc.insert("name".to_owned(), v);
        }
        Ok(())
    }

    fn double_count(doc: &mut Map<String, Value>) -> Result<(), String> {
        let count = doc.get("count").and_then(Value::as_u64).unwrap_or(0);
        doc.insert("count".to_owned(), Value::from(count * 2));
        Ok(())
    }

    fn refuse(_: &mut Map<String, Value>) -> Result<(), String> {
        Err("cannot convert".to_owned())
    }

    const TWO_STEPS: &[Migration] = &[rename_field, double_count];

    #[test]
    fn version_counts_migrations() {
        assert_eq!(current_version(&[]), 1);
        assert_eq!(current_version(TWO_STEPS), 3);
    }

    #[test]
    fn migrates_from_each_older_version() {
        let mut v1 = json!({"title": "a", "count": 2})
            .as_object()
            .unwrap()
            .clone();
        migrate(&mut v1, 1, TWO_STEPS).unwrap();
        assert_eq!(Value::Object(v1), json!({"name": "a", "count": 4}));

        let mut v2 = json!({"name": "b", "count": 3})
            .as_object()
            .unwrap()
            .clone();
        migrate(&mut v2, 2, TWO_STEPS).unwrap();
        assert_eq!(Value::Object(v2), json!({"name": "b", "count": 6}));

        let mut v3 = json!({"name": "c", "count": 5})
            .as_object()
            .unwrap()
            .clone();
        migrate(&mut v3, 3, TWO_STEPS).unwrap();
        assert_eq!(Value::Object(v3), json!({"name": "c", "count": 5}));
    }

    #[test]
    fn refuses_newer_and_zero_versions() {
        let mut doc = Map::new();
        assert!(
            migrate(&mut doc, 4, TWO_STEPS)
                .unwrap_err()
                .contains("newer")
        );
        assert!(migrate(&mut doc, 0, TWO_STEPS).is_err());
    }

    #[test]
    fn failed_migration_names_the_step() {
        let mut doc = Map::new();
        let err = migrate(&mut doc, 1, &[refuse]).unwrap_err();
        assert!(err.contains("1 to 2"), "{err}");
        assert!(err.contains("cannot convert"), "{err}");
    }

    #[test]
    fn load_migrates_an_old_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("doc.json");
        fs::write(
            &path,
            r#"{"schema_version": 1, "title": "old", "count": 1}"#,
        )
        .unwrap();
        let loaded: Loaded<Doc> = load(&path, TWO_STEPS).unwrap();
        assert_eq!(
            loaded.value,
            Doc {
                name: "old".into(),
                count: 2
            }
        );
        assert!(loaded.recovered.is_none());
    }

    #[test]
    fn save_writes_the_current_version() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("doc.json");
        save(
            &path,
            &Doc {
                name: "x".into(),
                count: 7,
            },
            TWO_STEPS,
        )
        .unwrap();
        let written: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(
            written,
            json!({"schema_version": 3, "name": "x", "count": 7})
        );
        let loaded: Loaded<Doc> = load(&path, TWO_STEPS).unwrap();
        assert_eq!(loaded.value.count, 7);
    }

    #[test]
    fn missing_file_gives_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let loaded: Loaded<Doc> = load(&dir.path().join("none.json"), &[]).unwrap();
        assert_eq!(loaded.value, Doc::default());
        assert!(loaded.recovered.is_none());
    }

    #[test]
    fn unusable_files_are_moved_aside() {
        let cases: &[(&str, &str)] = &[
            ("{ not json", "not valid JSON"),
            ("[1, 2]", "not a JSON object"),
            (r#"{"name": "a"}"#, "no schema_version"),
            (r#"{"schema_version": "1"}"#, "is not a number"),
            (r#"{"schema_version": -1}"#, "positive whole number"),
            (r#"{"schema_version": 99}"#, "newer version"),
            (
                r#"{"schema_version": 1, "count": "many"}"#,
                "settings format",
            ),
        ];
        for (content, expected) in cases {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("doc.json");
            fs::write(&path, content).unwrap();
            let loaded: Loaded<Doc> = load(&path, &[]).unwrap();
            assert_eq!(loaded.value, Doc::default(), "{content}");
            let recovery = loaded.recovered.expect(content);
            assert!(
                recovery.reason.contains(expected),
                "{content}: {}",
                recovery.reason
            );
            assert!(!path.exists());
            assert_eq!(fs::read_to_string(&recovery.moved_to).unwrap(), *content);
        }
    }

    #[test]
    fn moving_aside_never_overwrites_an_earlier_copy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("doc.json");
        let mut moved = Vec::new();
        for i in 0..3 {
            fs::write(&path, format!("broken {i}")).unwrap();
            let loaded: Loaded<Doc> = load(&path, &[]).unwrap();
            moved.push(loaded.recovered.unwrap().moved_to);
        }
        moved.sort();
        moved.dedup();
        assert_eq!(moved.len(), 3);
        for path in &moved {
            assert!(path.exists());
        }
    }

    #[test]
    fn atomic_write_replaces_and_leaves_no_temporary_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("doc.json");
        write_atomic(&path, b"first").unwrap();
        write_atomic(&path, b"second").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"second");
        let names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["doc.json"]);
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_file_is_an_error_and_is_left_in_place() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("doc.json");
        fs::write(&path, "{}").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        // Running as root can read the file anyway; then there is nothing to check.
        if fs::read(&path).is_ok() {
            return;
        }
        let result: Result<Loaded<Doc>, _> = load(&path, &[]);
        assert!(matches!(result, Err(SettingsError::Io { .. })));
        assert!(path.exists());
    }
}
