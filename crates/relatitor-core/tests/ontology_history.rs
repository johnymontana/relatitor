//! Issue #64. All ontology writes are to new stores in a temporary folder.
use std::time::{Duration, SystemTime};

use relatitor_core::engine::RelateEngine;
use relatitor_core::ontology::{self, Document, Review, SaveError};
use relatitor_core::session::{Location, RunOptions, Session, SessionError};
use relatitor_core::settings::{STORE_FILE, SettingsStore, StoreIdentity};

const SOURCE: &str = include_str!("../../../fixtures/src/ontology.yaml");

fn load(id: &StoreIdentity) -> Option<String> {
    let session = Session::open_snapshot(&RelateEngine, &Location::path(&id.path)).unwrap();
    ontology::get(&session, RunOptions::background())
        .wait()
        .unwrap()
}

fn new_store(dir: &tempfile::TempDir, name: &str) -> StoreIdentity {
    let path = dir.path().join(name);
    drop(relate::Database::open(path.to_str().unwrap()).unwrap());
    StoreIdentity::from_path(&path, None)
}

fn review(before: Option<&str>, source: &str) -> Review {
    Review::new(before, Document::parse(source).unwrap()).unwrap()
}

#[test]
fn confirm_keeps_the_previous_stored_bytes_and_restore_uses_the_same_review() {
    for name in ["test", "test.rl"] {
        let temp = tempfile::tempdir().unwrap();
        let settings = SettingsStore::at(temp.path());
        let id = new_store(&temp, name);
        let options = RunOptions::background();
        let first = review(None, SOURCE);
        assert!(
            first
                .changes()
                .iter()
                .any(|line| line == "Added node person")
        );
        first.confirm(&id, &settings, options).unwrap();
        assert!(settings.ontology_versions(&id).unwrap().is_empty());
        let previous = load(&id).unwrap();
        let save = review(
            Some(&previous),
            &previous.replace("A person.", "A new description."),
        );
        assert_eq!(save.changes(), ["Changed node person"]);
        assert!(
            save.text_diff()
                .contains("+    description: A new description.")
        );
        let start = SystemTime::now() - Duration::from_millis(1);
        save.confirm(&id, &settings, options).unwrap();
        let edited = load(&id).unwrap();
        assert_ne!(edited, previous);
        assert!(
            matches!(
                save.confirm(&id, &settings, options),
                Err(SaveError::Database(SessionError::Unsupported { .. }))
            ),
            "stale confirmation"
        );
        drop(settings);

        let settings = SettingsStore::at(temp.path());
        let other = new_store(&temp, "other.rl");
        assert!(settings.ontology_versions(&other).unwrap().is_empty());
        let versions = settings.ontology_versions(&id).unwrap();
        assert_eq!(versions.len(), 1);
        assert_eq!(versions[0].document, previous);
        assert!(versions[0].at >= start && versions[0].at <= SystemTime::now());
        let restore = review(Some(&edited), &versions[0].document);
        assert_eq!(restore.changes(), ["Changed node person"]);
        assert_eq!(load(&id), Some(edited.clone()), "review is read-only");
        restore.confirm(&id, &settings, options).unwrap();
        assert_eq!(load(&id).as_ref(), Some(&previous));
        let versions = settings.ontology_versions(&id).unwrap();
        assert_eq!(versions.len(), 2);
        assert_eq!(versions[0].document, edited);
        assert_eq!(versions[1].document, previous);
    }
}

#[test]
fn a_lock_or_disabled_history_preserves_the_original_without_phantom_versions() {
    let temp = tempfile::tempdir().unwrap();
    let settings = SettingsStore::at(temp.path());
    let id = new_store(&temp, "locked.rl");
    let options = RunOptions::background();
    review(None, SOURCE)
        .confirm(&id, &settings, options)
        .unwrap();
    let original = load(&id).unwrap();
    let edit = review(Some(&original), &original.replace("A person.", "Changed."));
    let lock = relate::Database::open(id.path.to_str().unwrap()).unwrap();
    assert!(matches!(
        edit.confirm(&id, &settings, options),
        Err(SaveError::Database(SessionError::Locked { .. }))
    ));
    drop(lock);
    assert!(settings.ontology_versions(&id).unwrap().is_empty());
    let broken = temp.path().join("unavailable");
    std::fs::create_dir_all(broken.join(STORE_FILE)).unwrap();
    let unavailable = SettingsStore::at(&broken);
    assert!(matches!(
        edit.confirm(&id, &unavailable, options),
        Err(SaveError::HistoryUnavailable(_))
    ));
    assert_eq!(load(&id), Some(original));
    assert!(settings.ontology_versions(&id).unwrap().is_empty());
}

#[test]
fn history_filters_other_store_rows_and_reports_malformed_matching_rows() {
    use relate::Value;
    use relatitor_core::settings::SettingsError;
    use std::collections::BTreeMap;

    let temp = tempfile::tempdir().unwrap();
    let settings = SettingsStore::at(temp.path());
    let id = new_store(&temp, "selected.rl");
    let options = RunOptions::background();
    review(None, SOURCE)
        .confirm(&id, &settings, options)
        .unwrap();
    let original = load(&id).unwrap();
    review(Some(&original), &original.replace("A person.", "Changed."))
        .confirm(&id, &settings, options)
        .unwrap();
    let modify = |statement| {
        let db = relate::Database::open(settings.store_path().to_str().unwrap()).unwrap();
        db.connect()
            .unwrap()
            .query_with_params(
                statement,
                BTreeMap::from([
                    ("key".into(), Value::String(id.key().into())),
                    (
                        "path".into(),
                        Value::String(id.path.to_string_lossy().as_ref().into()),
                    ),
                ]),
            )
            .unwrap();
    };
    modify(
        "CREATE (d:Database {key:$key, path:'/other.rl'})
            CREATE (d)-[:HAS_ONTOLOGY_VERSION]->(:OntologyVersion {seq:2})",
    );
    let versions = settings.ontology_versions(&id).unwrap();
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0].document, original);

    modify(
        "MATCH (:Database {key:$key, path:$path})-[:HAS_ONTOLOGY_VERSION]->(v)
            SET v.document = 42",
    );
    assert!(matches!(
        ontology::history(&settings, &id, Some(&original)),
        Err(SettingsError::Decode("ontology history revision fields"))
    ));
}
