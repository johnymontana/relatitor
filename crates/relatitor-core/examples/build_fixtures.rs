//! Builds the test fixtures with the embedded engine (issue #107).
//!
//! ```sh
//! cargo run -p relatitor-core --example build_fixtures --locked
//! ```
//!
//! `scripts/build-fixtures.sh` runs this. It deletes `fixtures/out/` and builds
//! every fixture again from `fixtures/src/`, as a directory store and as a `.rl`
//! bundle, then prints the counts the engine reads back from each store. It
//! needs no `relate` CLI. Nothing outside `fixtures/out/` is written.
//!
//! Exit status: 0 on success, 1 when a step fails, with a message naming the
//! source file and the statement.

#[path = "../tests/support/builder.rs"]
mod builder;

use std::process::ExitCode;

use relatitor_core::engine::{Engine, RelateEngine};
use relatitor_core::session::{Location, SnapshotFormat};

fn main() -> ExitCode {
    let root = builder::repository_root();
    let src = root.join("fixtures").join("src");
    let out = root.join("fixtures").join("out");
    println!(
        "build-fixtures: building into fixtures/out with the embedded engine, relate {}",
        relatitor_core::engine::ENGINE_VERSION
    );
    let built = match builder::rebuild(&src, &out) {
        Ok(built) => built,
        Err(error) => {
            eprintln!("build-fixtures: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "{:<10} {:<5} {:>6} {:>14} {:>8} {:>12}",
        "fixture", "form", "nodes", "relationships", "indexes", "constraints"
    );
    for fixture in &built {
        for (form, store) in [("dir", &fixture.dir), (".rl", &fixture.rl)] {
            match builder::engine_counts(&fixture.name, store) {
                Ok(counts) => println!(
                    "{:<10} {:<5} {:>6} {:>14} {:>8} {:>12}",
                    counts.name,
                    form,
                    counts.nodes,
                    counts.relationships,
                    counts.indexes,
                    counts.constraints
                ),
                Err(error) => {
                    eprintln!("build-fixtures: {error}");
                    return ExitCode::FAILURE;
                }
            }
        }
    }
    // The viewer supports JSON snapshots. Keep the normal basic.rl in
    // Parquet so the two formats can be tested side by side.
    for (graph, file) in [
        ("basic", "browser.rl"),
        ("typed", "browser-typed.rl"),
        ("vectors", "browser-vectors.rl"),
        ("document", "browser-document.rl"),
        ("lens", "browser-lens.rl"),
    ] {
        if let Err(error) = RelateEngine.clone_store(
            &Location::path(out.join(graph)),
            &out.join(file),
            Some(SnapshotFormat::Json),
        ) {
            eprintln!("build-fixtures: {file}: {error}");
            return ExitCode::FAILURE;
        }
    }
    if let Err(error) = builder::build_browser_catalogues(&src, &out) {
        eprintln!("build-fixtures: {error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
