//! Shared by the core fixture builder and headless app tests. Only the
//! embedded `relate` crate is needed to create a store.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use relate::{Database, OpenMode, OpenOptions, PreviewFeature, PreviewFeatures};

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

pub(super) fn fail(message: impl Into<String>) -> BuildError {
    BuildError(message.into())
}

/// The repository root, from this crate's manifest folder. Built by taking
/// parents rather than joining `..`, so the path has no `..` in it and no
/// mixed separators on Windows.
pub fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("the crate is two folders below the repository root")
        .to_path_buf()
}

/// The path as the engine's URI string: the path itself, as the tests pass it.
pub fn uri(path: &Path) -> Result<&str, BuildError> {
    path.to_str()
        .ok_or_else(|| fail(format!("{} is not a UTF-8 path", path.display())))
}

/// Build a directory or bundle from one script and an optional ontology.
pub(super) fn build_store(
    src: &Path,
    source: &str,
    ontology: Option<&str>,
    path: &Path,
) -> Result<(), BuildError> {
    let options = if ontology.is_some() {
        OpenOptions {
            preview: PreviewFeatures::none().with_feature(PreviewFeature::Ontology),
            ..OpenOptions::with_mode(OpenMode::Writable)
        }
    } else {
        OpenOptions::with_mode(OpenMode::Writable)
    };
    let db = Database::open_with(uri(path)?, options)
        .map_err(|e| fail(format!("{source}: cannot create the store: {e}")))?;
    let mut conn = db
        .connect()
        .map_err(|e| fail(format!("{source}: cannot connect: {e}")))?;
    run_file(&mut conn, src, source)?;
    if let Some(file) = ontology {
        let yaml = read_source(src, file)?;
        let params = BTreeMap::from([("ontology".to_owned(), relate::Value::String(yaml.into()))]);
        conn.query_with_params("CALL db.ontology.set($ontology)", params)
            .map_err(|e| fail(format!("fixtures/src/{file}: db.ontology.set failed: {e}")))?;
    }
    drop(conn);
    db.checkpoint()
        .map_err(|e| fail(format!("{source}: checkpoint failed: {e}")))?;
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

/// Databases from the release 2.4 example, under one watched folder.
pub struct AgentStores {
    pub docs: PathBuf,
    pub coding: PathBuf,
    pub compatibility: PathBuf,
}

pub const AGENT_QUERY: &str = "export API";
pub const AGENT_VECTOR: [f32; 4] = [0.5, 1., 0.5, -0.5];

/// Create a new folder under the test's temporary root. Refuse to reuse
/// any existing folder so tests never share stores or change a fixture.
pub fn agent_context(out: &Path) -> Result<AgentStores, BuildError> {
    std::fs::create_dir(out).map_err(|e| fail(format!("cannot create {}: {e}", out.display())))?;
    let src = repository_root().join("fixtures/src");
    let build = |name: &str, file: &str| -> Result<PathBuf, BuildError> {
        let path = out.join(file);
        build_store(
            &src,
            &format!("agent-context/{name}.cypher"),
            Some(&format!("agent-context/{name}.yaml")),
            &path,
        )?;
        Ok(path)
    };
    Ok(AgentStores {
        docs: build("docs", "docs.rl")?,
        coding: build("coding", "exporter.rl")?,
        compatibility: build("compatibility", "run-81.rl")?,
    })
}
