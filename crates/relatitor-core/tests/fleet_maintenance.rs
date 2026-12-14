//! The preview must be read-only. Confirmation rechecks each target, and a
//! failed or locked middle store must not prevent the last item from running.
mod support;

use relatitor_core::{
    engine::RelateEngine,
    fleet::{
        Registry, Row, Sources,
        maintenance::{Action, InUse, Outcome, preview},
    },
    ontology::{self, Document},
    operate::clone::count_store,
    session::{Location, RunOptions, Session},
    settings::{SettingsStore, StoreIdentity},
};
use std::fs;
use std::path::Path;

fn stores() -> Option<(tempfile::TempDir, SettingsStore, Vec<Row>)> {
    let root = tempfile::tempdir().unwrap();
    let settings = SettingsStore::at(root.path().join("settings"));
    let folder = root.path().join("stores");
    fs::create_dir(&folder).unwrap();
    for (i, name) in ["basic", "ontology", "typed"].iter().enumerate() {
        let path = folder.join(i.to_string());
        fs::create_dir(&path).unwrap();
        fs::copy(support::fixture_rl(name)?, path.join("copy.rl")).unwrap();
    }
    let rows = Registry::default()
        .scan(&Sources {
            watched_folders: vec![folder],
            ..Default::default()
        })
        .rows;
    assert_eq!(rows.len(), 3);
    Some((root, settings, rows))
}

fn get(path: &Path) -> Option<String> {
    let session = Session::open_snapshot(&RelateEngine, &Location::path(path)).unwrap();
    ontology::get(&session, RunOptions::background())
        .wait()
        .unwrap()
}

#[test]
fn three_backups_with_the_same_name_and_no_writes_before_confirmation() {
    let Some((root, settings, rows)) = stores() else {
        return;
    };
    let dir = root.path().join("backups");
    fs::create_dir(&dir).unwrap();
    let plan = preview(
        &rows,
        Action::Backup(dir.clone()),
        &settings,
        &InUse::default(),
    );
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    for entry in plan {
        let path = entry.destination().unwrap().to_owned();
        let expected = count_store(&RelateEngine, entry.path()).unwrap();
        let outcome = entry.confirm(&settings, &InUse::default());
        assert!(matches!(outcome, Outcome::Completed(_)), "{outcome:?}");
        assert_eq!(count_store(&RelateEngine, &path).unwrap(), expected);
    }
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);
}

#[test]
fn an_occupied_destination_never_gets_overwritten_and_later_stores_still_run() {
    let Some((root, settings, rows)) = stores() else {
        return;
    };
    let plan = preview(
        &rows,
        Action::Backup(root.path().to_owned()),
        &settings,
        &InUse::default(),
    );
    let target = plan[1].destination().unwrap().to_owned();
    fs::write(&target, b"keep").unwrap();
    let results = plan
        .into_iter()
        .map(|p| p.confirm(&settings, &InUse::default()))
        .collect::<Vec<_>>();
    assert!(
        matches!(
            &results[..],
            [
                Outcome::Completed(_),
                Outcome::Failed(_),
                Outcome::Completed(_)
            ]
        ),
        "{results:?}"
    );
    assert_eq!(fs::read(target).unwrap(), b"keep");
}

#[test]
fn one_checkpoint_lease_at_a_time_with_a_new_writer_in_the_middle() {
    let Some((_root, settings, rows)) = stores() else {
        return;
    };
    let plan = preview(&rows, Action::Checkpoint, &settings, &InUse::default());
    let writer = Session::open_snapshot(&RelateEngine, &Location::path(&rows[1].path))
        .unwrap()
        .enter_edit()
        .unwrap();
    for (i, item) in plan.into_iter().enumerate() {
        let outcome = item.confirm(&settings, &InUse::default());
        if i == 1 {
            assert!(matches!(outcome, Outcome::Skipped(_)), "{outcome:?}");
        } else {
            assert!(matches!(outcome, Outcome::Completed(_)), "{outcome:?}");
            drop(
                Session::open_snapshot(&RelateEngine, &Location::path(&rows[i].path))
                    .unwrap()
                    .enter_edit()
                    .unwrap(),
            );
        }
    }
    drop(writer);
}

#[test]
fn diff_and_explicit_confirmation_save_history_and_recheck_served_paths() {
    let Some((_root, settings, rows)) = stores() else {
        return;
    };
    let source = include_str!("../../../fixtures/src/ontology.yaml")
        .replace("Relatitor basic fixture", "Revised");
    let doc = Document::parse(source).unwrap();
    let before: Vec<_> = rows.iter().map(|r| get(&r.path)).collect();
    let plan = preview(
        &rows,
        Action::Ontology(Box::new(doc.clone())),
        &settings,
        &InUse::default(),
    );
    let now = InUse {
        served: vec![rows[2].path.clone()],
        ..Default::default()
    };
    for (i, item) in plan.into_iter().enumerate() {
        assert_eq!(get(item.path()), before[i]);
        let review = item.review().unwrap();
        assert!(!review.changes().is_empty());
        assert!(review.text_diff().contains("Revised"));
        let result = item.confirm(&settings, &now);
        if i == 2 {
            assert!(matches!(result, Outcome::Skipped(_)));
            assert_eq!(get(&rows[i].path), before[i]);
        } else {
            assert!(matches!(result, Outcome::Completed(_)), "{result:?}");
            assert_eq!(
                Document::parse(get(&rows[i].path).unwrap())
                    .unwrap()
                    .model(),
                doc.model()
            );
            if let Some(old) = &before[i] {
                let id = StoreIdentity::from_path(&rows[i].path, None);
                assert_eq!(&settings.ontology_versions(&id).unwrap()[0].document, old);
            }
        }
    }
}

#[test]
fn changed_store_between_preview_and_confirmation_is_skipped() {
    let Some((_root, settings, rows)) = stores() else {
        return;
    };
    let plan = preview(&rows, Action::Checkpoint, &settings, &InUse::default());
    let item = plan.into_iter().next().unwrap();
    fs::copy(&rows[2].path, item.path()).unwrap();
    let result = item.confirm(&settings, &InUse::default());
    assert!(matches!(result, Outcome::Skipped(_)), "{result:?}");
}

#[test]
fn a_directory_checkpoint_releases_the_writer_and_a_bundle_alias_is_skipped() {
    let Some((root, settings, rows)) = stores() else {
        return;
    };
    let folder = root.path().join("directory");
    {
        let db = relate::Database::open_with(
            folder.to_str().unwrap(),
            relate::OpenOptions::with_mode(relate::OpenMode::Writable),
        )
        .unwrap();
        db.connect().unwrap().query("CREATE (:Note)").unwrap();
        db.checkpoint().unwrap();
    }
    let bundle = rows[0].path.clone();
    let alias = root.path().join("alias.rl");
    fs::hard_link(&bundle, &alias).unwrap();
    let snapshot = Registry::default().scan(&Sources {
        recents: vec![folder.clone(), bundle, alias],
        ..Default::default()
    });
    let entries = preview(
        &snapshot.rows,
        Action::Checkpoint,
        &settings,
        &InUse::default(),
    );
    assert_eq!(entries.len(), 3);
    assert_eq!(
        entries.iter().filter(|v| v.skip_reason().is_some()).count(),
        1
    );
    let directory = entries
        .into_iter()
        .find(|entry| entry.path().is_dir())
        .unwrap();
    let result = directory.confirm(&settings, &InUse::default());
    assert!(matches!(result, Outcome::Completed(_)), "{result:?}");
    drop(
        Session::open_snapshot(&RelateEngine, &Location::path(folder))
            .unwrap()
            .enter_edit()
            .unwrap(),
    );
}
