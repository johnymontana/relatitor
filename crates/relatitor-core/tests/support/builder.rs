//! Builds the test fixtures with the embedded engine (issue #107).
//!
//! Shared by the `build_fixtures` example, which writes `fixtures/out/`, and by
//! the integration tests, which build into a temporary folder. It needs no
//! `relate` CLI, so the fixtures can be built on every CI runner.
//!
//! Each fixture is built from its Cypher file in `fixtures/src/` as a directory
//! store, `<out>/<name>/`, then copied into a single-file bundle,
//! `<out>/<name>.rl`, with the engine's clone (`relate::Database::clone`, the
//! API behind `relate clone`). Statements are split and run by
//! `relate::run_script_wire`, the engine's own script runner. Values go in as
//! parameters: the ontology document is passed as `$ontology`, never spliced
//! into the statement.

// The example and each test file use only part of this module.
#![allow(dead_code)]

use std::path::{Path, PathBuf};

use relate::{CloneOptions, Database, SnapshotCodecKind};
use relate_storage::StoreSnapshot;

#[path = "store.rs"]
pub mod store;
pub use store::*;

/// The fixtures, in the order `fixtures/README.md` lists them.
pub const FIXTURES: [&str; 7] = [
    "basic", "typed", "vectors", "document", "ontology", "findings", "lens",
];

/// One built fixture: its directory store and its `.rl` bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Built {
    pub name: String,
    pub dir: PathBuf,
    pub rl: PathBuf,
}

/// The counts of one store: one row of the table in `fixtures/README.md`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Counts {
    pub name: String,
    pub nodes: u64,
    pub relationships: u64,
    pub indexes: u64,
    pub constraints: u64,
}

/// Builds every fixture from the sources in `src` into `out`. `out` is created
/// when it is missing. A fixture that already exists in `out` is an error: the
/// builder never writes into a store it did not create. Use [`rebuild`] to
/// clear `fixtures/out` first.
pub fn build_all(src: &Path, out: &Path) -> Result<Vec<Built>, BuildError> {
    std::fs::create_dir_all(out)
        .map_err(|e| BuildError(format!("cannot create {}: {e}", out.display())))?;
    let mut built = Vec::new();
    for name in FIXTURES {
        let dir = out.join(name);
        let rl = out.join(format!("{name}.rl"));
        for path in [&dir, &rl] {
            if path.exists() {
                return Err(BuildError(format!(
                    "{} already exists; the builder writes only new stores",
                    path.display()
                )));
            }
        }
        if name == "ontology" {
            build_store(src, "basic.cypher", Some("ontology.yaml"), &dir)?;
        } else {
            build_store(src, &format!("{name}.cypher"), None, &dir)?;
        }
        Database::clone(uri(&dir)?, uri(&rl)?, CloneOptions::default())
            .map_err(|e| BuildError(format!("{name}: cloning into {name}.rl failed: {e}")))?;
        built.push(Built {
            name: name.to_owned(),
            dir,
            rl,
        });
    }
    Ok(built)
}

/// These sources only need JSON bundles. Keep the intermediate directories
/// out of Fleet discovery and leave the desktop fixture set unchanged.
pub fn build_browser_catalogues(src: &Path, out: &Path) -> Result<(), BuildError> {
    let sources = tempfile::tempdir_in(out)
        .map_err(|e| BuildError(format!("cannot build catalogues in {}: {e}", out.display())))?;
    for name in ["browser-a", "browser-b", "browser-c"] {
        let dir = sources.path().join(name);
        let bundle = out.join(format!("{name}.rl"));
        build_store(src, &format!("{name}.cypher"), None, &dir)?;
        let options = CloneOptions {
            to_snapshot_format: Some(SnapshotCodecKind::Json),
            ..CloneOptions::default()
        };
        Database::clone(uri(&dir)?, uri(&bundle)?, options)
            .map_err(|e| BuildError(format!("{name}: cloning into {name}.rl failed: {e}")))?;
    }
    Ok(())
}

/// Deletes `out` and builds every fixture into it again. Refuses any `out` that
/// is not a folder named `out` inside a folder named `fixtures`, so a wrong
/// argument can never remove anything else.
pub fn rebuild(src: &Path, out: &Path) -> Result<Vec<Built>, BuildError> {
    let named = |path: &Path, name: &str| path.file_name().is_some_and(|n| n == name);
    let guarded = named(out, "out") && out.parent().is_some_and(|p| named(p, "fixtures"));
    if !guarded {
        return Err(BuildError(format!(
            "refusing to clear {}: the output folder must be fixtures/out",
            out.display()
        )));
    }
    if out.exists() {
        std::fs::remove_dir_all(out)
            .map_err(|e| BuildError(format!("cannot remove {}: {e}", out.display())))?;
    }
    build_all(src, out)
}

/// The counts of a store, read cold from its checkpoint manifest, the metadata
/// `relate info` reports. `indexes` and `constraints` are the catalog entries
/// the manifest records.
pub fn engine_counts(name: &str, store: &Path) -> Result<Counts, BuildError> {
    let info = relate_storage::store_info_uri(uri(store)?)
        .map_err(|e| BuildError(format!("cannot read {}: {e}", store.display())))?;
    let StoreSnapshot::Parquet(manifest) = info.snapshot else {
        return Err(BuildError(format!(
            "{} has no Parquet checkpoint: {:?}",
            store.display(),
            info.snapshot
        )));
    };
    Ok(Counts {
        name: name.to_owned(),
        nodes: manifest.node_parts.iter().map(|part| part.rows).sum(),
        relationships: manifest.rel_parts.iter().map(|part| part.rows).sum(),
        indexes: manifest.indexes.len() as u64,
        constraints: manifest.constraints.len() as u64,
    })
}
