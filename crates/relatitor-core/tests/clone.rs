//! Back up and convert against the embedded engine (issue #56).
//!
//! Every test works on stores it makes or copies into a temporary folder;
//! nothing here opens `fixtures/out` for anything but reading its files to
//! copy them. A missing fixture skips with a message unless
//! `RELATITOR_REQUIRE_FIXTURES=1`, as in CI.

mod support;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use relatitor_core::engine::RelateEngine;
use relatitor_core::operate::clone::{
    CloneError, ClonePlan, StoreCounts, TargetCheck, TargetForm, check_target, count_store,
    is_bundle_path, offered_targets, run_clone,
};
use relatitor_core::session::{Location, Session, SessionError, SnapshotFormat};
use support::builder::FIXTURES;

/// Every file under `root` (or `root` itself, for a file) by its path inside
/// it, with its bytes; folders with `None`, so a new empty folder shows.
fn tree(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut out = BTreeMap::new();
    if root.is_file() {
        out.insert(PathBuf::new(), Some(std::fs::read(root).expect("a file")));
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
                out.insert(inside, Some(std::fs::read(&path).expect("a file")));
            }
        }
    }
    out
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

/// The counts `fixtures/README.md` gives for `name`.
fn readme_counts(name: &str) -> StoreCounts {
    let readme = std::fs::read_to_string(support::fixtures_dir().join("README.md"))
        .expect("fixtures/README.md");
    let row = support::readme_counts(&readme)
        .into_iter()
        .find(|row| row.name == name)
        .unwrap_or_else(|| panic!("{name} is in the README's table"));
    StoreCounts {
        nodes: row.nodes,
        relationships: row.relationships,
    }
}

fn target_name(form: TargetForm, format: Option<&SnapshotFormat>) -> String {
    let format = format.map_or_else(|| "keep".to_owned(), |f| f.to_string().to_lowercase());
    match form {
        TargetForm::Directory => format!("copy-{format}"),
        TargetForm::Bundle => format!("copy-{format}.rl"),
    }
}

/// Copies fixture `name`, as a directory store or as a `.rl` file, into a
/// temporary folder and clones the copy to every offered form and format and
/// to each form keeping its format. Every copy has the fixture's counts, and
/// the copied source is byte for byte as it was. Prints what the engine
/// accepted and refused. One test per fixture and form, so they run side by
/// side.
fn clones_everywhere(name: &str, bundle: bool) {
    let fixture = if bundle {
        support::fixture_rl(name)
    } else {
        support::fixture(name)
    };
    let Some(fixture) = fixture else {
        return;
    };
    let kind = if bundle { ".rl" } else { "dir" };
    let mut targets: Vec<(TargetForm, Option<SnapshotFormat>)> = offered_targets()
        .into_iter()
        .map(|(form, format)| (form, Some(format)))
        .collect();
    targets.extend(TargetForm::ALL.map(|form| (form, None)));

    let mut matrix = Vec::new();
    let expected = readme_counts(name);
    let scratch = tempfile::tempdir().expect("a temporary folder");
    let source = scratch.path().join(fixture.file_name().expect("a name"));
    copy_store(&fixture, &source);
    let before = tree(&source);
    for (form, format) in &targets {
        let target = scratch.path().join(target_name(*form, format.as_ref()));
        let plan = ClonePlan {
            source: source.clone(),
            target: target.clone(),
            format: format.clone(),
        };
        let label = format!(
            "{name} {kind} -> {} {}",
            form.label(),
            format.as_ref().map_or("keep".to_owned(), |f| f.to_string())
        );
        let started = std::time::Instant::now();
        let report = match run_clone(&RelateEngine, &plan) {
            Ok(report) => report,
            // A Markdown vault needs a unique `name` on every node
            // (or a key the vault's ontology declares): the engine
            // refuses other data, and removes what it began.
            Err(CloneError::Clone(SessionError::Io { message }))
                if format == &Some(SnapshotFormat::Markdown) =>
            {
                assert!(!target.exists(), "{label}: a refused copy is removed");
                matrix.push(format!("{label}: refused ({message})"));
                continue;
            }
            Err(err) => panic!("{label}: {err}"),
        };
        assert!(report.matches(), "{label}");
        assert_eq!(report.source, expected, "{label}");
        assert_eq!(report.target, expected, "{label}");
        assert_eq!(TargetForm::of(&target), *form);
        assert_eq!(target.is_file(), *form == TargetForm::Bundle);
        matrix.push(format!(
            "{label}: accepted, copied in {} ms, {} ms in all",
            report.elapsed.as_millis(),
            started.elapsed().as_millis()
        ));
    }
    assert!(
        before == tree(&source),
        "{name} ({kind}) changed on disk after cloning it"
    );
    eprintln!("CLONE MATRIX\n{}", matrix.join("\n"));
}

/// One test per fixture and source form, named for both.
macro_rules! clone_tests {
    ($($test:ident: $name:literal, $bundle:literal;)*) => {
        $(
            #[test]
            fn $test() {
                clones_everywhere($name, $bundle);
            }
        )*

        #[test]
        fn every_fixture_has_its_clone_tests() {
            let mut covered: Vec<(&str, bool)> = vec![$(($name, $bundle)),*];
            covered.sort();
            let mut all: Vec<(&str, bool)> = FIXTURES
                .iter()
                .flat_map(|name| [(*name, false), (*name, true)])
                .collect();
            all.sort();
            assert_eq!(covered, all);
        }
    };
}

clone_tests! {
    basic_directory_clones_everywhere: "basic", false;
    basic_bundle_clones_everywhere: "basic", true;
    typed_directory_clones_everywhere: "typed", false;
    typed_bundle_clones_everywhere: "typed", true;
    vectors_directory_clones_everywhere: "vectors", false;
    vectors_bundle_clones_everywhere: "vectors", true;
    document_directory_clones_everywhere: "document", false;
    document_bundle_clones_everywhere: "document", true;
    ontology_directory_clones_everywhere: "ontology", false;
    ontology_bundle_clones_everywhere: "ontology", true;
    findings_directory_clones_everywhere: "findings", false;
    findings_bundle_clones_everywhere: "findings", true;
    lens_directory_clones_everywhere: "lens", false;
    lens_bundle_clones_everywhere: "lens", true;
}

#[test]
fn a_copy_takes_the_format_it_was_asked_for() {
    let Some(fixture) = support::fixture("basic") else {
        return;
    };
    let scratch = tempfile::tempdir().expect("a temporary folder");
    let source = scratch.path().join("basic");
    copy_store(&fixture, &source);
    for (form, format) in offered_targets() {
        let target = scratch.path().join(target_name(form, Some(&format)));
        let plan = ClonePlan {
            source: source.clone(),
            target: target.clone(),
            format: Some(format.clone()),
        };
        run_clone(&RelateEngine, &plan).expect("the copy is made");
        let store =
            relatitor_core::engine::Engine::describe(&RelateEngine, &Location::path(&target))
                .expect("the copy describes");
        assert_eq!(store.snapshot_format, Some(format), "{}", target.display());
    }
}

#[test]
fn an_existing_target_is_refused_and_left_as_it_was() {
    let Some(fixture) = support::fixture("basic") else {
        return;
    };
    let scratch = tempfile::tempdir().expect("a temporary folder");
    let source = scratch.path().join("basic");
    copy_store(&fixture, &source);
    // A file, a folder with something in it, and an empty folder.
    let file = scratch.path().join("there.rl");
    std::fs::write(&file, b"not a store, and not to be touched").expect("a file");
    let folder = scratch.path().join("there");
    std::fs::create_dir(&folder).expect("a folder");
    std::fs::write(folder.join("keep.txt"), b"keep me").expect("a file");
    let empty = scratch.path().join("empty");
    std::fs::create_dir(&empty).expect("a folder");
    let source_before = tree(&source);
    for target in [file, folder, empty] {
        let before = tree(&target);
        let plan = ClonePlan {
            source: source.clone(),
            target: target.clone(),
            format: None,
        };
        assert_eq!(check_target(&plan), TargetCheck::Exists);
        assert_eq!(
            run_clone(&RelateEngine, &plan),
            Err(CloneError::Target(TargetCheck::Exists))
        );
        assert!(before == tree(&target), "{} changed", target.display());
    }
    assert!(source_before == tree(&source));
}

#[test]
fn the_source_itself_or_a_path_inside_it_is_refused() {
    let Some(fixture) = support::fixture("basic") else {
        return;
    };
    let scratch = tempfile::tempdir().expect("a temporary folder");
    let source = scratch.path().join("basic");
    copy_store(&fixture, &source);
    let before = tree(&source);
    for (target, check) in [
        (source.clone(), TargetCheck::SameAsSource),
        (source.join("copy.rl"), TargetCheck::InsideSource),
        (source.join("copy"), TargetCheck::InsideSource),
    ] {
        let plan = ClonePlan {
            source: source.clone(),
            target,
            format: None,
        };
        assert_eq!(
            run_clone(&RelateEngine, &plan),
            Err(CloneError::Target(check))
        );
    }
    assert!(before == tree(&source));
}

#[test]
fn a_bundle_held_by_a_writer_is_locked_and_nothing_is_written() {
    let Some(fixture) = support::fixture_rl("basic") else {
        return;
    };
    let scratch = tempfile::tempdir().expect("a temporary folder");
    let source = scratch.path().join("basic.rl");
    copy_store(&fixture, &source);
    let writer = relate::Database::open(source.to_str().expect("UTF-8"))
        .expect("the copy opens as its writer");
    let target = scratch.path().join("copy.rl");
    let plan = ClonePlan {
        source: source.clone(),
        target: target.clone(),
        format: None,
    };
    assert_eq!(
        run_clone(&RelateEngine, &plan),
        Err(CloneError::Clone(SessionError::Locked {
            path: source.clone()
        }))
    );
    assert!(!target.exists(), "nothing is written for a locked source");
    drop(writer);
    // Once the writer has gone the copy is made.
    let report = run_clone(&RelateEngine, &plan).expect("the copy is made");
    assert!(report.matches());
}

#[test]
fn a_bundle_open_as_a_snapshot_still_clones() {
    let Some(fixture) = support::fixture_rl("basic") else {
        return;
    };
    let scratch = tempfile::tempdir().expect("a temporary folder");
    let source = scratch.path().join("basic.rl");
    copy_store(&fixture, &source);
    // As the app holds the database showing.
    let session =
        Session::open_snapshot(&RelateEngine, &Location::path(&source)).expect("a snapshot");
    for (form, format) in offered_targets() {
        let target = scratch.path().join(target_name(form, Some(&format)));
        let plan = ClonePlan {
            source: source.clone(),
            target,
            format: Some(format),
        };
        let report = run_clone(&RelateEngine, &plan).expect("the copy is made");
        assert!(report.matches());
    }
    drop(session);
}

#[test]
fn a_directory_beside_its_writer_copies_the_checkpoint_and_the_log() {
    let Some(fixture) = support::fixture("basic") else {
        return;
    };
    let scratch = tempfile::tempdir().expect("a temporary folder");
    let source = scratch.path().join("basic");
    copy_store(&fixture, &source);
    let writer = relate::Database::open(source.to_str().expect("UTF-8"))
        .expect("the copy opens as its writer");
    let mut conn = writer.connect().expect("a connection");
    conn.query("CREATE (:Extra)")
        .expect("a node, in the log only");
    let target = scratch.path().join("copy.rl");
    let plan = ClonePlan {
        source: source.clone(),
        target: target.clone(),
        format: None,
    };
    let report = run_clone(&RelateEngine, &plan).expect("a directory copies beside its writer");
    assert_eq!(report.target.nodes, 51, "the committed node is in the copy");
    assert!(report.matches());
    drop(conn);
    drop(writer);
}

#[test]
fn counting_opens_each_store_read_only() {
    let Some(fixture) = support::fixture_rl("lens") else {
        return;
    };
    let scratch = tempfile::tempdir().expect("a temporary folder");
    let source = scratch.path().join("lens.rl");
    copy_store(&fixture, &source);
    let before = tree(&source);
    assert_eq!(
        count_store(&RelateEngine, &source).expect("counted"),
        readme_counts("lens")
    );
    assert!(before == tree(&source));
}

#[test]
fn the_bundle_rule_is_the_engines() {
    for name in [
        "a.rl", "a.RL", "a.cl", "a.Cl", "a.rl/", "a", "a.rlx", "a.relate", "a.cl.wal", "dir",
        "a.rl.bak", ".rl",
    ] {
        let path = Path::new(name);
        assert_eq!(
            is_bundle_path(path),
            relate_storage::is_bundle_path(path),
            "{name}"
        );
    }
}
