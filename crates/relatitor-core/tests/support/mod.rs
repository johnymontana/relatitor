//! Shared helpers for integration tests that use the fixture databases.
//!
//! The fixtures are built by `scripts/build-fixtures.sh`, which runs this
//! crate's `build_fixtures` example, into `fixtures/out/` (see
//! `fixtures/README.md`). They are not in the repository, so a test that needs
//! one asks for it here:
//!
//! ```ignore
//! mod support;
//!
//! let Some(store) = support::fixture("basic") else { return };
//! ```
//!
//! When the fixture is missing the helper prints why the test is skipped and
//! returns `None`. With `RELATITOR_REQUIRE_FIXTURES=1` it panics instead, so a
//! CI run that built the fixtures cannot pass a broken build off as a skip.
//!
//! The builder is in `builder.rs`, shared by the example and the tests. A few
//! checks compare the fixtures with the `relate` CLI. Those skip when the CLI
//! is missing, unless `RELATITOR_REQUIRE_RELATE_CLI=1`.

// Each test file compiles its own copy of this module and uses only part of it.
#![allow(dead_code)]

pub mod builder;

use std::path::PathBuf;
use std::process::Command;

pub use builder::Counts;

/// Set to `1` to fail, rather than skip, when a fixture is missing. CI sets it.
pub const REQUIRE_ENV: &str = "RELATITOR_REQUIRE_FIXTURES";

/// Set to `1` to fail, rather than skip, when the `relate` CLI is missing. CI
/// does not install the CLI, so it does not set this.
pub const REQUIRE_CLI_ENV: &str = "RELATITOR_REQUIRE_RELATE_CLI";

/// The repository's `fixtures/` folder.
pub fn fixtures_dir() -> PathBuf {
    builder::repository_root().join("fixtures")
}

/// The directory store of a fixture, or `None` (with a message) when it has
/// not been built.
pub fn fixture(name: &str) -> Option<PathBuf> {
    present(fixtures_dir().join("out").join(name), name)
}

/// The `.rl` file of a fixture, or `None` (with a message) when it has not
/// been built.
pub fn fixture_rl(name: &str) -> Option<PathBuf> {
    present(
        fixtures_dir().join("out").join(format!("{name}.rl")),
        &format!("{name}.rl"),
    )
}

/// The `relate` command, or `None` (with a message) when it is not on `PATH`.
pub fn relate_cli() -> Option<Command> {
    let found = Command::new("relate")
        .arg("--version")
        .output()
        .is_ok_and(|out| out.status.success());
    if found {
        Some(Command::new("relate"))
    } else {
        skip_unless(REQUIRE_CLI_ENV, "the relate CLI is not on PATH");
        None
    }
}

fn present(path: PathBuf, label: &str) -> Option<PathBuf> {
    if path.exists() {
        Some(path)
    } else {
        skip_unless(
            REQUIRE_ENV,
            &format!(
                "fixture `{label}` has not been built; run scripts/build-fixtures.sh \
                 (or cargo run -p relatitor-core --example build_fixtures)"
            ),
        );
        None
    }
}

/// Prints why a test is skipped, or panics when `env` is set to `1`.
fn skip_unless(env: &str, reason: &str) {
    if std::env::var(env).is_ok_and(|v| v == "1") {
        panic!("{reason} ({env}=1)");
    }
    eprintln!("SKIPPED: {reason}");
}

/// The header cells of the counts table in `fixtures/README.md`.
const TABLE_HEADER: [&str; 5] = [
    "fixture",
    "nodes",
    "relationships",
    "indexes",
    "constraints",
];

/// Reads the counts table from `fixtures/README.md`: the rows of the table whose
/// header is `| fixture | nodes | relationships | indexes | constraints |`.
pub fn readme_counts(readme: &str) -> Vec<Counts> {
    let mut rows = Vec::new();
    let mut in_table = false;
    for line in readme.lines() {
        let cells: Vec<&str> = line
            .trim()
            .trim_matches('|')
            .split('|')
            .map(str::trim)
            .collect();
        if !line.trim_start().starts_with('|') {
            in_table = false;
            continue;
        }
        if cells == TABLE_HEADER {
            in_table = true;
            continue;
        }
        if !in_table || cells.iter().all(|c| c.chars().all(|ch| ch == '-')) {
            continue;
        }
        let number = |i: usize| -> u64 {
            cells
                .get(i)
                .and_then(|c| c.parse().ok())
                .unwrap_or_else(|| panic!("bad count in fixtures/README.md row: {line}"))
        };
        rows.push(Counts {
            name: cells[0].to_owned(),
            nodes: number(1),
            relationships: number(2),
            indexes: number(3),
            constraints: number(4),
        });
    }
    rows
}

/// Reads counts from `relate info --json` output. Only the fields the README
/// lists are read, so the core needs no JSON dependency for this.
pub fn info_counts(name: &str, json: &str) -> Counts {
    let number = |key: &str| -> u64 {
        let needle = format!("\"{key}\":");
        let start = json
            .find(&needle)
            .unwrap_or_else(|| panic!("`{key}` missing from relate info output: {json}"))
            + needle.len();
        json[start..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
            .parse()
            .unwrap_or_else(|_| panic!("`{key}` is not a number in relate info output: {json}"))
    };
    let section = |key: &str| -> &str {
        let needle = format!("\"{key}\":[");
        let start = json
            .find(&needle)
            .unwrap_or_else(|| panic!("`{key}` missing from relate info output: {json}"))
            + needle.len();
        &json[start..]
    };
    // Every entry of the index and constraint lists starts with its name.
    let entries = |text: &str| text.matches("{\"name\":").count() as u64;
    let indexes = section("indexes");
    let indexes = &indexes[..indexes.find("\"constraints\":").unwrap_or(indexes.len())];
    Counts {
        name: name.to_owned(),
        nodes: number("node_count"),
        relationships: number("rel_count"),
        indexes: entries(indexes),
        constraints: entries(section("constraints")),
    }
}
