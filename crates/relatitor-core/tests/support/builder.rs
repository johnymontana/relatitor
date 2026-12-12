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

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use relate::{CloneOptions, Database, OpenMode, OpenOptions, PreviewFeature, PreviewFeatures};
use relate_storage::StoreSnapshot;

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

/// Why a build stopped. The message names the file and, for a failed
/// statement, its number in the file (counted from 1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildError(pub String);

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for BuildError {}

fn fail(message: impl Into<String>) -> BuildError {
    BuildError(message.into())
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

/// The repository root, from this crate's manifest folder. Built by taking
/// parents rather than joining `..`, so the path has no `..` in it and no
/// mixed separators on Windows.
pub fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("the core crate is two folders below the repository root")
        .to_path_buf()
}

/// The path as the engine's URI string: the path itself, as the tests pass it.
pub fn uri(path: &Path) -> Result<&str, BuildError> {
    path.to_str()
        .ok_or_else(|| fail(format!("{} is not a UTF-8 path", path.display())))
}

/// Builds every fixture from the sources in `src` into `out`. `out` is created
/// when it is missing. A fixture that already exists in `out` is an error: the
/// builder never writes into a store it did not create. Use [`rebuild`] to
/// clear `fixtures/out` first.
pub fn build_all(src: &Path, out: &Path) -> Result<Vec<Built>, BuildError> {
    std::fs::create_dir_all(out)
        .map_err(|e| fail(format!("cannot create {}: {e}", out.display())))?;
    let mut built = Vec::new();
    for name in FIXTURES {
        let dir = out.join(name);
        let rl = out.join(format!("{name}.rl"));
        for path in [&dir, &rl] {
            if path.exists() {
                return Err(fail(format!(
                    "{} already exists; the builder writes only new stores",
                    path.display()
                )));
            }
        }
        build_dir(src, name, &dir)?;
        Database::clone(uri(&dir)?, uri(&rl)?, CloneOptions::default())
            .map_err(|e| fail(format!("{name}: cloning into {name}.rl failed: {e}")))?;
        built.push(Built {
            name: name.to_owned(),
            dir,
            rl,
        });
    }
    Ok(built)
}

/// Deletes `out` and builds every fixture into it again. Refuses any `out` that
/// is not a folder named `out` inside a folder named `fixtures`, so a wrong
/// argument can never remove anything else.
pub fn rebuild(src: &Path, out: &Path) -> Result<Vec<Built>, BuildError> {
    let named = |path: &Path, name: &str| path.file_name().is_some_and(|n| n == name);
    let guarded = named(out, "out") && out.parent().is_some_and(|p| named(p, "fixtures"));
    if !guarded {
        return Err(fail(format!(
            "refusing to clear {}: the output folder must be fixtures/out",
            out.display()
        )));
    }
    if out.exists() {
        std::fs::remove_dir_all(out)
            .map_err(|e| fail(format!("cannot remove {}: {e}", out.display())))?;
    }
    build_all(src, out)
}

/// Builds one fixture as a directory store at `dir`.
fn build_dir(src: &Path, name: &str, dir: &Path) -> Result<(), BuildError> {
    let options = if name == "ontology" {
        // The ontology procedures are a preview feature: this one store opts in.
        OpenOptions {
            preview: PreviewFeatures::none().with_feature(PreviewFeature::Ontology),
            ..OpenOptions::with_mode(OpenMode::Writable)
        }
    } else {
        OpenOptions::with_mode(OpenMode::Writable)
    };
    let db = Database::open_with(uri(dir)?, options)
        .map_err(|e| fail(format!("{name}: cannot create the store: {e}")))?;
    let mut conn = db
        .connect()
        .map_err(|e| fail(format!("{name}: cannot connect: {e}")))?;
    let source = if name == "ontology" {
        "basic.cypher".to_owned()
    } else {
        format!("{name}.cypher")
    };
    run_file(&mut conn, src, &source)?;
    if name == "ontology" {
        let file = "ontology.yaml";
        let yaml = read_source(src, file)?;
        let params = BTreeMap::from([("ontology".to_owned(), relate::Value::String(yaml.into()))]);
        conn.query_with_params("CALL db.ontology.set($ontology)", params)
            .map_err(|e| fail(format!("fixtures/src/{file}: db.ontology.set failed: {e}")))?;
    }
    drop(conn);
    db.checkpoint()
        .map_err(|e| fail(format!("{name}: checkpoint failed: {e}")))?;
    Ok(())
}

fn read_source(src: &Path, file: &str) -> Result<String, BuildError> {
    // Git on Windows may check the sources out with CRLF line endings.
    std::fs::read_to_string(src.join(file))
        .map(|text| text.replace("\r\n", "\n"))
        .map_err(|e| fail(format!("cannot read fixtures/src/{file}: {e}")))
}

/// Runs every statement of a source file. The first failing statement stops
/// the build, with an error naming the file and the statement's number.
fn run_file(conn: &mut relate::Connection, src: &Path, file: &str) -> Result<(), BuildError> {
    let script = read_source(src, file)?;
    match run_script(conn, &script) {
        Ok(0) => Err(fail(format!("fixtures/src/{file}: no statements"))),
        Ok(_) => Ok(()),
        Err(e) => Err(fail(format!("fixtures/src/{file}: {e}"))),
    }
}

/// Runs a script of statements separated by `;`. Returns how many ran, or an
/// error naming the first statement that failed (counted from 1).
pub fn run_script(conn: &mut relate::Connection, script: &str) -> Result<usize, BuildError> {
    let envelopes = relate::run_script_wire(conn, script, None);
    for (index, envelope) in envelopes.iter().enumerate() {
        if let Some(error) = envelope.get("error").and_then(|e| e.as_str()) {
            return Err(fail(format!("statement {} failed: {error}", index + 1)));
        }
    }
    Ok(envelopes.len())
}

/// The counts of a store, read cold from its checkpoint manifest, the metadata
/// `relate info` reports. `indexes` and `constraints` are the catalog entries
/// the manifest records.
pub fn engine_counts(name: &str, store: &Path) -> Result<Counts, BuildError> {
    let info = relate_storage::store_info_uri(uri(store)?)
        .map_err(|e| fail(format!("cannot read {}: {e}", store.display())))?;
    let StoreSnapshot::Parquet(manifest) = info.snapshot else {
        return Err(fail(format!(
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
