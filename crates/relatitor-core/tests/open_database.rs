//! Issue #17: every fixture opens read-only, as a directory store and as a `.rl`
//! file, and opening never creates or changes a file in the store.
//!
//! The fixtures are built by `scripts/build-fixtures.sh` (`fixtures/README.md`);
//! a missing fixture skips with a message unless `RELATITOR_REQUIRE_FIXTURES=1`.
//! The write check works on copies in a temporary folder, so it never touches
//! `fixtures/out`.

mod support;

use std::collections::BTreeMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use relatitor_core::engine::RelateEngine;
use relatitor_core::result::Value;
use relatitor_core::session::{Params, RunOptions, Session, SessionError, SessionKind, StoreForm};
use relatitor_core::shell::{DatabaseRef, Mode, open_session, open_session_as};
use support::builder::FIXTURES;

/// Runs `RETURN 1` on `session` and checks the answer.
fn reads(session: &Session) {
    let result = session
        .run("RETURN 1 AS one", Params::new(), RunOptions::default())
        .wait()
        .expect("RETURN 1 runs");
    assert_eq!(result.rows, [[Value::Integer(1)]]);
}

/// Every file under `root`, by its path inside `root`, with its size and a
/// digest of its bytes. Folders are listed too, with no size, so an empty
/// folder that appears is caught.
fn listing(root: &Path) -> BTreeMap<PathBuf, Option<(u64, u64)>> {
    let mut out = BTreeMap::new();
    if root.is_file() {
        out.insert(PathBuf::new(), Some(digest(root)));
        return out;
    }
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).expect("a readable folder") {
            let path = entry.expect("a folder entry").path();
            let inside = path.strip_prefix(root).expect("under root").to_path_buf();
            if path.is_dir() {
                out.insert(inside, None);
                stack.push(path);
            } else {
                out.insert(inside, Some(digest(&path)));
            }
        }
    }
    out
}

fn digest(file: &Path) -> (u64, u64) {
    let bytes = std::fs::read(file).expect("a readable file");
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    (bytes.len() as u64, hasher.finish())
}

/// Copies the store at `from` (a folder or a file) to `to`.
fn copy_store(from: &Path, to: &Path) {
    if from.is_file() {
        std::fs::copy(from, to).expect("the file copies");
        return;
    }
    std::fs::create_dir_all(to).expect("the folder is made");
    for entry in std::fs::read_dir(from).expect("a readable folder") {
        let entry = entry.expect("a folder entry");
        copy_store(&entry.path(), &to.join(entry.file_name()));
    }
}

/// The directory store and the `.rl` file of every fixture, or None when one
/// has not been built (the support module says why).
fn every_fixture() -> Option<Vec<(String, PathBuf, PathBuf)>> {
    let mut all = Vec::new();
    for name in FIXTURES {
        let dir = support::fixture(name)?;
        let rl = support::fixture_rl(name)?;
        all.push((name.to_owned(), dir, rl));
    }
    Some(all)
}

#[test]
fn every_fixture_opens_as_a_directory_and_as_a_file() {
    let Some(fixtures) = every_fixture() else {
        return;
    };
    for (name, dir, rl) in fixtures {
        for (path, form) in [(&dir, StoreForm::Directory), (&rl, StoreForm::Bundle)] {
            let session = open_session(&RelateEngine, &DatabaseRef::from_path(path))
                .unwrap_or_else(|err| panic!("{name} at {}: {err}", path.display()));
            assert_eq!(session.kind(), SessionKind::Snapshot, "{name}");
            assert_eq!(session.store().form, form, "{name}");
            reads(&session);
        }
    }
}

#[test]
fn opening_never_creates_or_changes_a_file() {
    let Some(fixtures) = every_fixture() else {
        return;
    };
    let scratch = tempfile::tempdir().expect("a temporary folder");
    for (name, dir, rl) in fixtures {
        let copies = [
            (scratch.path().join(&name), true),
            (scratch.path().join(format!("{name}.rl")), false),
        ];
        copy_store(&dir, &copies[0].0);
        copy_store(&rl, &copies[1].0);
        for (path, is_dir) in copies {
            let modes: &[Mode] = if is_dir {
                &[Mode::ReadOnlySnapshot, Mode::ReadOnlyLive]
            } else {
                &[Mode::ReadOnlySnapshot]
            };
            for &mode in modes {
                let before = listing(&path);
                let session = open_session_as(&RelateEngine, &DatabaseRef::from_path(&path), mode)
                    .unwrap_or_else(|err| panic!("{name} {mode:?}: {err}"));
                reads(&session);
                drop(session);
                let after = listing(&path);
                assert_eq!(
                    before,
                    after,
                    "{name} ({}) changed on disk after opening {mode:?}",
                    path.display()
                );
            }
        }
    }
}

#[test]
fn live_is_refused_for_a_file_and_works_for_a_directory() {
    let (Some(dir), Some(rl)) = (support::fixture("basic"), support::fixture_rl("basic")) else {
        return;
    };
    let err = open_session_as(
        &RelateEngine,
        &DatabaseRef::from_path(&rl),
        Mode::ReadOnlyLive,
    )
    .expect_err("a .rl file cannot follow a writer live");
    assert!(matches!(err, SessionError::Unsupported { .. }), "{err:?}");

    let live = open_session_as(
        &RelateEngine,
        &DatabaseRef::from_path(&dir),
        Mode::ReadOnlyLive,
    )
    .expect("a directory store follows its writer live");
    assert_eq!(live.kind(), SessionKind::Live);
    assert_eq!(live.store().form, StoreForm::Directory);
    reads(&live);
}

#[test]
fn repository_adr_vault_reads_nodes_and_relationships_without_disk_changes() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/adr");
    let before = listing(&path);
    let session = open_session(&RelateEngine, &DatabaseRef::from_path(&path)).unwrap();
    assert_eq!(session.kind(), SessionKind::Snapshot);
    assert!(
        session.store().unbootstrapped_vault(),
        "{:?}",
        session.store()
    );
    let result = session
        .run(
            "MATCH (a:ADR)-[r]->() RETURN count(DISTINCT a), count(r)",
            Params::new(),
            RunOptions::default(),
        )
        .wait()
        .unwrap();
    assert!(
        matches!(&result.rows[0][..], [Value::Integer(n), Value::Integer(r)] if *n >= 42 && *r >= 42)
    );
    let bodies = session
        .run(
            "MATCH (a:ADR) RETURN a.body LIMIT 1",
            Params::new(),
            RunOptions::default(),
        )
        .wait()
        .unwrap();
    assert!(matches!(&bodies.rows[0][0], Value::String(text) if !text.is_empty()));
    drop(session);
    assert_eq!(before, listing(&path));
}

#[test]
fn an_unbootstrapped_note_folder_refuses_edit_and_live_and_keeps_the_reader() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    std::fs::create_dir(path.join("Notes")).unwrap();
    std::fs::write(path.join("Notes/First.md"), "# A note\n").unwrap();
    let before = listing(path);
    let db = DatabaseRef::from_path(path);
    let session = open_session(&RelateEngine, &db).unwrap();
    assert!(session.store().unbootstrapped_vault());
    let refused = session.enter_edit().unwrap_err();
    assert!(refused.reason.to_string().contains("unbootstrapped"));
    let session = refused.reader.unwrap();
    reads(&session);
    assert_eq!(session.kind(), SessionKind::Snapshot);
    drop(session);
    let err = open_session_as(&RelateEngine, &db, Mode::ReadOnlyLive).unwrap_err();
    assert!(err.to_string().contains("read-only in memory"));
    assert_eq!(before, listing(path));
}

#[test]
fn vault_capability_copy_is_editable_and_leaves_the_notes_untouched() {
    use relatitor_core::operate::clone::{ClonePlan, run_clone};
    use relatitor_core::session::SnapshotFormat;

    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("notes");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("First.md"), "# First\n").unwrap();
    std::fs::write(source.join("Second.md"), "# Second\n").unwrap();
    let before = listing(&source);
    let reader = open_session(&RelateEngine, &DatabaseRef::from_path(&source)).unwrap();
    assert!(reader.store().unbootstrapped_vault());

    let plan = ClonePlan {
        source: source.clone(),
        target: temp.path().join("editable.rl"),
        format: Some(SnapshotFormat::Parquet),
    };
    let copy = run_clone(&RelateEngine, &plan).unwrap();
    assert!(copy.matches());
    assert_eq!(copy.target.nodes, 2);
    let session = open_session(&RelateEngine, &DatabaseRef::from_path(&plan.target)).unwrap();
    drop(
        session
            .enter_edit()
            .expect("the separate copy can be edited"),
    );
    drop(reader);
    assert_eq!(before, listing(&source));
}

#[test]
fn a_committed_ontology_alone_is_sufficient_vault_evidence() {
    for name in ["ontology.yaml", "schema.yaml"] {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path();
        std::fs::write(
            path.join(name),
            include_str!("../../../fixtures/src/ontology.yaml"),
        )
        .unwrap();
        if name == "schema.yaml" {
            std::fs::write(
                path.join("relate.yaml"),
                "version: 1\nmarkdown:\n  ontology: schema.yaml\n",
            )
            .unwrap();
        }
        let before = listing(path);
        let session = open_session(&RelateEngine, &DatabaseRef::from_path(path)).unwrap();
        assert!(session.store().unbootstrapped_vault());
        reads(&session);
        drop(session);
        assert_eq!(before, listing(path));
    }
}
