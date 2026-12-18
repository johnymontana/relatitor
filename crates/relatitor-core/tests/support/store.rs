//! Shared by the core fixture builder and headless app tests. Only the
//! embedded `relate` crate is needed to create a store.

#![allow(dead_code)]

use std::path::{Path, PathBuf};

#[path = "../../src/engine/seed.rs"]
mod seed;
pub use seed::*;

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

/// Build a directory or bundle from one script and an optional ontology.
pub(super) fn build_store(
    src: &Path,
    source: &str,
    ontology: Option<&str>,
    path: &Path,
) -> Result<(), BuildError> {
    let script = read_source(src, source)?;
    let yaml = ontology.map(|file| read_source(src, file)).transpose()?;
    let source = format!("fixtures/src/{source}");
    let ontology = ontology.map(|file| format!("fixtures/src/{file}"));
    seed::build(
        path,
        &source,
        &script,
        ontology.as_deref().zip(yaml.as_deref()),
    )
}

fn read_source(src: &Path, file: &str) -> Result<String, BuildError> {
    // Git on Windows may check the sources out with CRLF line endings.
    std::fs::read_to_string(src.join(file))
        .map(|text| text.replace("\r\n", "\n"))
        .map_err(|e| BuildError(format!("cannot read fixtures/src/{file}: {e}")))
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
    std::fs::create_dir(out)
        .map_err(|e| BuildError(format!("cannot create {}: {e}", out.display())))?;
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
