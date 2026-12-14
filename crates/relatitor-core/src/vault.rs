//! Evidence for a Markdown vault before the first checkpoint (#84).
//! Only the engine reads the graph or resolves ontology paths. Discovery
//! inspects file names and at most the bounded store configuration.

use std::fs;
use std::io::Read;
use std::path::Path;

use saphyr::{LoadableYamlNode, MarkedYaml, SafelyIndex};

pub(crate) fn note(name: &str) -> bool {
    !name.starts_with('.')
        && name.ends_with(".md")
        && !name.eq_ignore_ascii_case("index.md")
        && !name.eq_ignore_ascii_case("log.md")
}

pub(crate) fn ontology(name: &str, path: &Path) -> bool {
    if matches!(name, "ontology.yaml" | "ontology.json") {
        return true;
    }
    if name != "relate.yaml" {
        return false;
    }
    // A relate.yaml may opt into previews without declaring a vault.
    // Use the same 64 KiB limit as Relate's store config. Never follow
    // the markdown.ontology locator during discovery.
    const LIMIT: u64 = 64 * 1024;
    let mut text = String::new();
    let Ok(file) = fs::File::open(path) else {
        return false;
    };
    file.take(LIMIT + 1).read_to_string(&mut text).is_ok()
        && text.len() as u64 <= LIMIT
        && MarkedYaml::load_from_str(&text).is_ok_and(|docs| {
            docs.first()
                .and_then(|root| root.get("markdown"))
                .and_then(|m| m.get("ontology"))
                .and_then(|p| p.data.as_str())
                .is_some_and(|p| !p.is_empty())
        })
}

/// A selected root may contain only label subfolders. Ignore hidden
/// directories and symlinks, and never cross into a native database.
/// Recents use the same depth limit as watched folders.
pub(crate) fn has_source(root: &Path, max_depth: usize) -> bool {
    let mut pending = vec![(root.to_owned(), 0)];
    while let Some((path, depth)) = pending.pop() {
        if [
            ".relate",
            ".cypherlite",
            ".relate.lock",
            ".cypherlite.lock",
            ".relate.writer",
            ".cypherlite.writer",
            ".reset-incomplete",
        ]
        .iter()
        .any(|marker| path.join(marker).symlink_metadata().is_ok())
        {
            continue;
        }
        let Ok(entries) = fs::read_dir(path) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if kind.is_file() && (note(&name) || (depth == 0 && ontology(&name, &entry.path()))) {
                return true;
            }
            if kind.is_dir() && depth < max_depth && !name.starts_with('.') {
                pending.push((entry.path(), depth + 1));
            }
        }
    }
    false
}
