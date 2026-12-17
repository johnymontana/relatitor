//! Build a synthetic store from trusted source text. Shared with the fixture builder.
use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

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

pub fn fail(message: impl Into<String>) -> BuildError {
    BuildError(message.into())
}

/// The path as the engine's URI string: the path itself, as the tests pass it.
pub fn uri(path: &Path) -> Result<&str, BuildError> {
    path.to_str()
        .ok_or_else(|| fail(format!("{} is not a UTF-8 path", path.display())))
}

/// Build a directory or bundle from one script and an optional ontology.
pub(crate) fn build(
    path: &Path,
    source: &str,
    script: &str,
    ontology: Option<(&str, &str)>,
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
    let count =
        run_script(&mut conn, script).map_err(|e| fail(format!("fixtures/src/{source}: {e}")))?;
    if count == 0 {
        return Err(fail(format!("fixtures/src/{source}: no statements")));
    }
    if let Some((file, yaml)) = ontology {
        let params = BTreeMap::from([("ontology".to_owned(), relate::Value::String(yaml.into()))]);
        conn.query_with_params("CALL db.ontology.set($ontology)", params)
            .map_err(|e| fail(format!("fixtures/src/{file}: db.ontology.set failed: {e}")))?;
    }
    drop(conn);
    db.checkpoint()
        .map_err(|e| fail(format!("{source}: checkpoint failed: {e}")))?;
    Ok(())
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
