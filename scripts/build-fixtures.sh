#!/usr/bin/env bash
# Build the test fixture databases with the embedded Relate engine (issue #107).
#
#   scripts/build-fixtures.sh
#
# A thin wrapper around the Rust builder:
#
#   cargo run -p relatitor-core --example build_fixtures --locked
#
# It reads the Cypher files in fixtures/src/ and writes every fixture to
# fixtures/out/, twice: as a directory store (fixtures/out/<name>/) and as a
# single-file bundle (fixtures/out/<name>.rl). fixtures/out/ is deleted and
# rebuilt on every run, so running the script again gives the same result.
# Nothing outside fixtures/out/ is opened for writing. The counts the engine
# reads back from each store are printed at the end.
#
# The relate CLI is no longer needed: the engine is the one the app embeds
# (relate =1.6.0, ADR-0045). The builder's code is
# crates/relatitor-core/tests/support/builder.rs.
#
# Exit status: 0 on success, 1 when a build step fails (the message names the
# source file and the statement), or cargo's status when the build of the
# builder itself fails.

set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"
exec cargo run -p relatitor-core --example build_fixtures --locked
