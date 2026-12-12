//! The bridge schema check, Rust's half (ADR-0009).
//!
//! `web/test/bridge-samples.json` holds one example of every bridge message, written
//! by `relatitor_core::graph::bridge::samples`. This test fails when the file differs
//! from what Rust writes now, so a change to the Rust messages must update it; the web
//! project's `npm test` then checks every sample against `web/src/bridge.ts`. A change
//! on either side that the other does not make fails one of the two.
//!
//! After changing the messages on purpose, rewrite the file and run both checks:
//!
//! ```sh
//! RELATITOR_BLESS=1 cargo test -p relatitor --test bridge_schema
//! (cd crates/relatitor/web && npm test)
//! ```

use std::path::PathBuf;

use relatitor_core::graph::bridge::{BRIDGE_VERSION, samples};

fn samples_path() -> PathBuf {
    [
        env!("CARGO_MANIFEST_DIR"),
        "web",
        "test",
        "bridge-samples.json",
    ]
    .iter()
    .collect()
}

#[test]
fn the_samples_file_matches_the_rust_messages() {
    let path = samples_path();
    let want = samples::json();
    if std::env::var_os("RELATITOR_BLESS").is_some() {
        std::fs::write(&path, &want).expect("the samples file is writable");
    }
    let have = std::fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("cannot read {}: {err}", path.display()));
    // A Windows checkout may have turned the line endings into CRLF.
    let have = have.replace("\r\n", "\n");
    assert!(
        have == want,
        "web/test/bridge-samples.json is out of date with the Rust bridge messages.\n\
         Rewrite it with `RELATITOR_BLESS=1 cargo test -p relatitor --test bridge_schema`,\n\
         update web/src/bridge.ts to match, and run `npm test` in crates/relatitor/web."
    );
}

#[test]
fn the_page_schema_has_the_same_version() {
    let source: PathBuf = [env!("CARGO_MANIFEST_DIR"), "web", "src", "bridge.ts"]
        .iter()
        .collect();
    let source = std::fs::read_to_string(&source).expect("bridge.ts is readable");
    let line = format!("export const BRIDGE_VERSION = {BRIDGE_VERSION}");
    assert!(
        source.lines().any(|l| l.trim_end() == line),
        "web/src/bridge.ts must declare `{line}`"
    );
}
