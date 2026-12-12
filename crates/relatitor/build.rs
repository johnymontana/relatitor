//! Reads the NVL version and checks that the graph surface web bundle has been
//! built.
//!
//! On every platform it reads the NVL version pinned in `web/package.json` and
//! passes it to the app as `RELATITOR_NVL_VERSION`, for the About section
//! (`src/shell/about.rs`, issue #38). The two NVL packages must have the same
//! version.
//!
//! On macOS and Windows the app embeds `web/dist/index.html` and
//! `web/dist/nvl-bundle.js` with `include_bytes!` (see `src/graph/assets.rs`). They
//! are built by npm and are not in the repository, because the NVL packages are
//! fetched at build time (ADR-0008). Linux does not host the graph surface yet and
//! needs no bundle.

use std::path::Path;

const BUNDLE: [&str; 2] = ["web/dist/index.html", "web/dist/nvl-bundle.js"];

const PACKAGE_JSON: &str = "web/package.json";
const NVL_PACKAGES: [&str; 2] = ["@neo4j-nvl/base", "@neo4j-nvl/interaction-handlers"];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    // Before the early return: the About section compiles on every platform.
    let nvl = nvl_version();
    println!("cargo:rerun-if-changed={PACKAGE_JSON}");
    println!("cargo:rustc-env=RELATITOR_NVL_VERSION={nvl}");

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if !hosts_graph_page(&target_os) {
        return;
    }
    let missing: Vec<&str> = BUNDLE
        .into_iter()
        .inspect(|file| println!("cargo:rerun-if-changed={file}"))
        .filter(|file| !Path::new(file).is_file())
        .collect();
    if !missing.is_empty() {
        panic!(
            "\n\nThe graph surface web bundle is missing: {}.\n\
             Build it first, from the repository root:\n\n    \
             cd crates/relatitor/web && npm ci && npm run build\n\n\
             (Node and npm are needed only for this step. See AGENTS.md.)\n",
            missing.join(", ")
        );
    }
}

/// Whether the app embeds the graph page on `target_os`: the platforms with a graph
/// surface host (`src/graph/mod.rs`).
fn hosts_graph_page(target_os: &str) -> bool {
    matches!(target_os, "macos" | "windows")
}

/// The NVL version pinned in `web/package.json`. Panics if the file cannot be
/// read, or if the NVL packages are missing or pinned to different versions.
fn nvl_version() -> String {
    let text = std::fs::read_to_string(PACKAGE_JSON)
        .unwrap_or_else(|err| panic!("\n\nCannot read {PACKAGE_JSON}: {err}\n"));
    let json: serde_json::Value = serde_json::from_str(&text)
        .unwrap_or_else(|err| panic!("\n\n{PACKAGE_JSON} is not valid JSON: {err}\n"));
    let version_of = |package: &str| -> String {
        json["dependencies"][package]
            .as_str()
            .unwrap_or_else(|| {
                panic!("\n\n{PACKAGE_JSON} has no version for {package} under \"dependencies\".\n")
            })
            .to_owned()
    };
    let [base, handlers] = NVL_PACKAGES.map(version_of);
    if base != handlers {
        panic!(
            "\n\n{PACKAGE_JSON} pins {} {base} and {} {handlers}.\n\
             The NVL packages must have the same version (ADR-0003).\n",
            NVL_PACKAGES[0], NVL_PACKAGES[1]
        );
    }
    base
}
