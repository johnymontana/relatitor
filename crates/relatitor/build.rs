//! Checks that the graph surface web bundle has been built.
//!
//! On macOS the app embeds `web/dist/index.html` and `web/dist/nvl-bundle.js` with
//! `include_bytes!` (see `src/graph/assets.rs`). They are built by npm and are not
//! in the repository, because the NVL packages are fetched at build time (ADR-0008).
//! Other platforms do not host the graph surface yet and need no bundle.

use std::path::Path;

const BUNDLE: [&str; 2] = ["web/dist/index.html", "web/dist/nvl-bundle.js"];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "macos" {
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
