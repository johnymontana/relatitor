//! Fleet registry (#76). Only disposable stores are opened by a writer.
mod support;

use std::collections::BTreeMap;
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use relate::{Database, OpenOptions, SnapshotCodecKind};
use relatitor_core::fleet::{MAX_DEPTH, Registry, Snapshot, Sources, Status, Watcher};
use relatitor_core::session::{SnapshotFormat, StoreForm};
use relatitor_core::settings::{DatabasePreferences, SettingsStore, StoreIdentity};

fn watched(path: &Path) -> Sources {
    Sources {
        watched_folders: vec![path.into()],
        ..Default::default()
    }
}

fn checksums(root: &Path) -> BTreeMap<PathBuf, Option<u64>> {
    let mut results = BTreeMap::new();
    let mut pending = vec![root.to_owned()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path.clone());
                results.insert(path, None);
            } else {
                let mut hash = DefaultHasher::new();
                fs::read(&path).unwrap().hash(&mut hash);
                results.insert(path, Some(hash.finish()));
            }
        }
    }
    results
}

fn make(path: &Path, codec: SnapshotCodecKind) {
    let db = Database::open_with(
        path.to_str().unwrap(),
        OpenOptions {
            snapshot_codec: Some(codec),
            ..Default::default()
        },
    )
    .unwrap();
    db.connect()
        .unwrap()
        .query("CREATE (:Note {title: 'Test'})")
        .unwrap();
    db.checkpoint().unwrap();
}

#[test]
fn every_fixture_matches_cli_metadata_and_stays_byte_identical() {
    let Some(first) = support::fixture("basic") else {
        return;
    };
    // Discovery canonicalizes the stores. Match the platform's canonical
    // prefix too, including verbatim paths on Windows.
    let root = first.parent().unwrap().canonicalize().unwrap();
    let root = root.as_path();
    let before = checksums(root);
    let fleet = Registry::default().scan(&watched(root));
    assert!(fleet.issues.is_empty(), "{:?}", fleet.issues);
    let counts = support::readme_counts(
        &fs::read_to_string(support::fixtures_dir().join("README.md")).unwrap(),
    );
    // Each source has a directory and a Parquet bundle. The browser
    // fixtures are additional JSON clones without a cold catalog.
    let browser = [
        "browser.rl",
        "browser-typed.rl",
        "browser-vectors.rl",
        "browser-document.rl",
        "browser-lens.rl",
        "browser-a.rl",
        "browser-b.rl",
        "browser-c.rl",
    ]
    .map(|file| root.join(file));
    assert_eq!(fleet.rows.len(), 2 * counts.len() + browser.len());
    for path in &browser {
        assert!(
            fleet.rows.iter().any(|row| row.path == *path),
            "{}",
            path.display()
        );
    }
    for row in fleet.rows {
        assert_eq!(row.status, Status::Idle, "{}", row.path.display());
        let facts = row.metadata.as_ref().unwrap();
        if browser.contains(&row.path) {
            assert_eq!(facts.store.snapshot_format, Some(SnapshotFormat::Json));
            assert!(facts.catalog.is_none(), "JSON counts need an explicit open");
            continue;
        }
        let expected = counts.iter().find(|e| e.name == row.group).unwrap();
        let catalog = facts.catalog.as_ref().unwrap();
        assert_eq!(catalog.nodes, expected.nodes);
        assert_eq!(catalog.relationships, expected.relationships);
        assert_eq!(catalog.indexes.len() as u64, expected.indexes);
        assert_eq!(catalog.constraints.len() as u64, expected.constraints);
        if row.group == "basic" {
            assert_eq!(
                row.catalog_labels().into_iter().collect::<Vec<_>>(),
                ["Company", "Person"]
            );
        }
        if let Some(mut cli) = support::relate_cli() {
            let output = cli
                .args(["info", "--json", "--database"])
                .arg(&row.path)
                .output()
                .unwrap();
            assert!(output.status.success());
            let info: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(info["total_bytes"], facts.total_bytes);
            assert_eq!(info["checkpoint_lsn"].as_u64(), facts.checkpoint_lsn);
            assert_eq!(
                info["format_version"].as_u64(),
                facts.store.format_version.map(u64::from)
            );
            assert_eq!(info["node_count"], catalog.nodes);
            assert_eq!(info["rel_count"], catalog.relationships);
            assert_eq!(
                info["indexes"].as_array().unwrap().len(),
                catalog.indexes.len()
            );
            assert_eq!(
                info["constraints"].as_array().unwrap().len(),
                catalog.constraints.len()
            );
        }
    }
    assert_eq!(before, checksums(root));
}

#[test]
fn a_real_writer_is_distinct_from_a_reader_and_from_an_idle_marker() {
    for name in ["notes", "notes.rl"] {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join(name);
        make(&path, SnapshotCodecKind::Parquet);
        let mut registry = Registry::default();
        let mut sources = watched(temp.path());
        let first = registry.scan(&sources);
        assert_eq!(first.rows[0].status, Status::Idle);
        let cached = registry.scan(&sources);
        assert!(Arc::ptr_eq(
            first.rows[0].metadata.as_ref().unwrap(),
            cached.rows[0].metadata.as_ref().unwrap()
        ));
        let reader = relatitor_core::session::Session::open_snapshot(
            &relatitor_core::engine::RelateEngine,
            &relatitor_core::session::Location::path(&path),
        )
        .unwrap();
        assert_eq!(registry.scan(&sources).rows[0].status, Status::Idle);
        drop(reader);
        let writer = Database::open(path.to_str().unwrap()).unwrap();
        writer
            .connect()
            .unwrap()
            .query("CREATE (:Note {title:'New'})")
            .unwrap();
        let busy = registry.scan(&sources);
        assert_eq!(
            busy.rows[0].status,
            Status::WriterActive,
            "{name} {:?}",
            busy.issues
        );
        let cold = Registry::default().scan(&sources);
        assert_eq!(cold.rows[0].status, Status::WriterActive);
        // Windows can deny checkpoint reads while still exposing the file ID.
        assert!(cold.rows[0].same_store(&first.rows[0]));
        let reviewed = first.rows[0].refreshed(None).unwrap();
        assert_eq!(reviewed.status, Status::WriterActive);
        assert!(
            reviewed
                .refreshed(None)
                .unwrap()
                .same_observation(&reviewed)
        );
        if !cfg!(windows) || name == "notes" {
            assert_eq!(
                busy.rows[0]
                    .metadata
                    .as_ref()
                    .unwrap()
                    .catalog
                    .as_ref()
                    .unwrap()
                    .nodes,
                1
            );
        }
        sources.served.insert(path.clone(), vec![7687, 7474]);
        assert_eq!(
            registry.scan(&sources).rows[0].status,
            Status::Served {
                ports: vec![7687, 7474]
            }
        );
        sources.served.clear();
        writer.checkpoint().unwrap();
        drop(writer);
        let changed = registry.scan(&sources);
        assert_eq!(changed.rows[0].status, Status::Idle);
        let facts = changed.rows[0].metadata.as_ref().unwrap();
        assert_ne!(
            facts.checkpoint_lsn,
            first.rows[0].metadata.as_ref().unwrap().checkpoint_lsn
        );
        assert_eq!(facts.catalog.as_ref().unwrap().nodes, 2);
    }
}

#[test]
fn vaults_and_json_have_unknown_cold_counts_and_no_disk_changes() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    make(&root.join("a-json"), SnapshotCodecKind::Json);
    make(&root.join("b-vault"), SnapshotCodecKind::Markdown);
    let notes = root.join("c-notes");
    fs::create_dir(&notes).unwrap();
    fs::write(notes.join("Note.md"), "# Test\n").unwrap();
    let reserved = root.join("empty");
    fs::create_dir(&reserved).unwrap();
    for name in ["index.md", "Log.md", ".hidden.md"] {
        fs::write(reserved.join(name), "ignored").unwrap();
    }
    let before = checksums(root);
    let fleet = Registry::default().scan(&watched(root));
    assert_eq!(fleet.rows.len(), 3, "{fleet:?}");
    assert_eq!(
        fleet.rows[0]
            .metadata
            .as_ref()
            .unwrap()
            .store
            .snapshot_format,
        Some(SnapshotFormat::Json)
    );
    assert_eq!(fleet.rows[1].form, StoreForm::MarkdownVault);
    assert_eq!(fleet.rows[1].status, Status::Idle);
    assert_eq!(fleet.rows[2].form, StoreForm::MarkdownVault);
    assert_eq!(fleet.rows[2].status, Status::UnbootstrappedVault);
    for (i, row) in fleet.rows[1..].iter().enumerate() {
        assert_eq!(row.status_name(), "Vault");
        assert_eq!(row.format().as_deref(), Some("Markdown"));
        assert_eq!(
            row.metadata.as_ref().unwrap().store.unbootstrapped_vault(),
            i == 1
        );
    }
    assert!(
        fleet
            .rows
            .iter()
            .all(|row| row.metadata.as_ref().unwrap().catalog.is_none())
    );
    assert_eq!(before, checksums(root));
    let mut registry = Registry::default();
    let size = |registry: &mut Registry| {
        registry.scan(&watched(root)).rows[2]
            .metadata
            .as_ref()
            .unwrap()
            .total_bytes
    };
    let original = size(&mut registry);
    fs::write(notes.join("Note.md"), "# A longer note\n").unwrap();
    assert!(size(&mut registry) > original);
}

#[test]
fn note_size_stops_at_the_depth_limit_and_skips_links() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let last = (0..MAX_DEPTH).fold(root.to_owned(), |path, _| path.join("more"));
    fs::create_dir_all(last.join("hidden")).unwrap();
    fs::write(root.join("Start.md"), "abc").unwrap();
    fs::write(last.join("End.md"), "de").unwrap();
    fs::write(last.join("hidden/Outside.md"), "excluded").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(last.join("hidden"), root.join("alias")).unwrap();
        symlink(root.join("Start.md"), root.join("link.md")).unwrap();
    }
    let fleet = Registry::default().scan(&watched(root));
    assert_eq!(fleet.rows.len(), 1);
    assert_eq!(fleet.rows[0].status, Status::UnbootstrappedVault);
    assert_eq!(fleet.rows[0].metadata.as_ref().unwrap().total_bytes, 5);
}

#[test]
fn a_project_manifest_or_an_export_cannot_hide_nested_databases() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    fs::write(path.join("manifest.json"), "{}").unwrap();
    fs::write(path.join("ontology.yaml"), "# export").unwrap();
    fs::write(path.join("README.md"), "readme").unwrap();
    make(&path.join("sample.RL"), SnapshotCodecKind::Parquet);
    let mut registry = Registry::default();
    assert_eq!(
        registry.scan(&watched(path)).rows[0].form,
        StoreForm::Bundle
    );
    fs::remove_file(path.join("sample.RL")).unwrap();
    for name in ["first", "second"] {
        let vault = path.join(name);
        fs::create_dir(&vault).unwrap();
        fs::write(vault.join("ontology.yaml"), "# Spec").unwrap();
        fs::write(vault.join("Note.md"), "note").unwrap();
    }
    let listing = registry.scan(&watched(path));
    assert_eq!(listing.rows.len(), 2, "{listing:?}");
    assert!(
        listing
            .rows
            .iter()
            .all(|row| row.status == Status::UnbootstrappedVault)
    );
}

#[test]
fn settings_and_aliases_stay_out_of_the_list_and_tags_survive_a_restart() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let first = root.join("notes.rl");
    make(&first, SnapshotCodecKind::Parquet);
    let id = StoreIdentity::from_path(&first, None);
    let store = SettingsStore::at(root);
    store.update_app(|settings| {
        settings.watched_folders = vec![root.into(), root.into()];
        settings.push_recent(first.clone());
        settings.push_recent(store.store_path());
    });
    store.save_fleet_tags(
        &id,
        &[
            " O'Brien ".into(),
            "".into(),
            "O'Brien".into(),
            "Docs".into(),
        ],
    );
    let prefs = DatabasePreferences {
        embedding_model: Some("embedding".into()),
        ..Default::default()
    };
    store.save_database(&id, &prefs);
    store.flush().unwrap();
    drop(store);
    let store = SettingsStore::at(root);
    let sources = Sources::load(&store).unwrap();
    let rows = Registry::default().scan(&sources).rows;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].tags, ["O'Brien", "Docs"]);
    store.save_fleet_tags(&id, &[]);
    assert!(store.fleet_tags().unwrap().is_empty());
    assert_eq!(store.load_database(&id).unwrap(), prefs);
}

#[test]
fn depth_and_recents_bound_discovery_even_across_symlinks() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let deep = (0..MAX_DEPTH).fold(root.to_owned(), |p, _| p.join("more"));
    fs::create_dir_all(&deep).unwrap();
    let last = deep.parent().unwrap().join("visible.rl");
    let too_deep = deep.join("hidden.rl");
    make(&last, SnapshotCodecKind::Parquet);
    fs::copy(&last, &too_deep).unwrap();
    let outside = tempfile::tempdir().unwrap();
    let recent = outside.path().join("recent.rl");
    fs::copy(&last, &recent).unwrap();
    fs::copy(&last, outside.path().join("unrelated.rl")).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(outside.path(), root.join("outside")).unwrap();
        std::os::unix::fs::symlink(root, root.join("loop")).unwrap();
    }
    let mut sources = watched(root);
    sources.recents.push(recent.clone());
    let listing = Registry::default().scan(&sources);
    assert_eq!(listing.rows.len(), 2, "{listing:?}");
    for expected in [last, recent] {
        assert!(
            listing
                .rows
                .iter()
                .any(|row| row.path == expected.canonicalize().unwrap())
        );
    }
}

fn next(watcher: &Watcher) -> Snapshot {
    let started = Instant::now();
    loop {
        if let Some(snapshot) = watcher.take_changed() {
            return snapshot;
        }
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "watcher did not refresh"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_watch_delivers_additions_removals_and_source_changes() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("new.rl");
    let mut sources = watched(temp.path());
    let watcher = Watcher::start(sources.clone()).unwrap();
    assert!(next(&watcher).rows.is_empty());
    make(&path, SnapshotCodecKind::Parquet);
    assert_eq!(next(&watcher).rows.len(), 1);
    sources.served.insert(path.clone(), vec![7000]);
    assert!(watcher.update(sources));
    assert!(matches!(
        next(&watcher).rows[0].status,
        Status::Served { .. }
    ));
    fs::remove_file(path).unwrap();
    assert!(next(&watcher).rows.is_empty());
}

#[test]
fn explicit_recent_finds_label_subfolders_and_watches_find_ontology_configs() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let notes = root.join("notes");
    fs::create_dir_all(notes.join("People")).unwrap();
    fs::write(notes.join("People/Person.md"), "# Pat\n").unwrap();
    let config = root.join("config");
    fs::create_dir(&config).unwrap();
    fs::write(
        config.join("relate.yaml"),
        "version: 1\nmarkdown:\n  ontology: schema.yaml\n",
    )
    .unwrap();
    fs::write(config.join("schema.yaml"), "# ontology").unwrap();
    let other = root.join("other");
    fs::create_dir(&other).unwrap();
    fs::write(
        other.join("relate.yaml"),
        "version: 1\npreview: [ontology]\n",
    )
    .unwrap();
    let before = checksums(root);
    let source = Sources {
        recents: vec![notes.clone()],
        watched_folders: vec![config.clone(), other],
        ..Default::default()
    };
    let snapshot = Registry::default().scan(&source);
    assert_eq!(snapshot.rows.len(), 2);
    assert_eq!(snapshot.rows[0].path, config.canonicalize().unwrap());
    assert_eq!(snapshot.rows[1].path, notes.canonicalize().unwrap());
    assert!(
        snapshot
            .rows
            .iter()
            .all(|r| r.status == Status::UnbootstrappedVault)
    );
    assert_eq!(before, checksums(root));
}

#[test]
fn incomplete_store_scan_discards_the_checkpoint_and_refuses_refresh() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("notes");
    make(&path, SnapshotCodecKind::Parquet);
    let mut registry = Registry::default();
    let sources = watched(temp.path());
    let before = registry.scan(&sources).rows.remove(0);
    let invalid = path.join(".cypherlite/wal");
    fs::create_dir_all(invalid.parent().unwrap()).unwrap();
    fs::write(&invalid, "not a directory").unwrap();
    let partial = registry.scan(&sources);
    assert!(partial.rows.is_empty());
    assert_eq!(partial.issues.len(), 1);
    assert_eq!(partial.issues[0].path, before.path);
    assert!(before.refreshed(None).is_err());
    fs::remove_file(invalid).unwrap();
    let after = registry.scan(&sources).rows.remove(0);
    assert!(!after.same_observation(&before));
    assert!(!Arc::ptr_eq(
        before.metadata.as_ref().unwrap(),
        after.metadata.as_ref().unwrap()
    ));
}
