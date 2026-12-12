---
type: ADR
id: ADR-0046
number: 46
title: "Features with no published crate run through the relate CLI as a subprocess"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 2
  - 5
IN_AREA:
  - "[[Area/engine]]"
  - "[[Area/operate]]"
DEPENDS_ON:
  - "[[ADR/0005-embed-the-relate-engine]]"
  - "[[ADR/0007-actions-map-to-relate-commands]]"
  - "[[ADR/0040-operate-and-serve]]"
  - "[[ADR/0045-pin-the-engine-crates]]"
---
# ADR-0046: Features with no published crate run through the relate CLI as a subprocess

## Context

The app embeds the Relate engine crates (ADR-0005, ADR-0045). Relate 1.6.0 publishes no crate for serve, CSV and Parquet import, Neo4j pull and push, extensions (`relate run`, `relate extension`), or `relate upgrade --check` and `relate skill check`. Only the `relate` CLI offers them. ADR-0045 left open how the app reaches them, and asked for a decision before the M2 serve work (issue #55).

The owner decided on 2026-12-11, after M0.

## Decision

- The app reaches these features by running the installed `relate` CLI as a subprocess: serve, CSV and Parquet import, Neo4j pull and push, extensions, and `relate upgrade --check` and skill status.
- The core hides the subprocess behind a small trait, so that a published crate can replace it later without changing the screens that use it.
- The app finds the installed CLI, checks `relate --version` against the engine version (`ENGINE_VERSION`) and reports a mismatch to the user.
- The app reads only machine output (`--json` or `--mode envelope`), never text meant for the screen.
- Values go in as separate arguments or parameters, never interpolated into a command line or a Cypher string.
- Serve still binds to loopback only, and unauthenticated Bolt is never exposed beyond loopback (ADR-0040).

Alternatives rejected:

- Wait for upstream to publish crates. It would block the M2 serve work.
- Take a git dependency on the unpublished crates. It breaks the exact pin of ADR-0045.

## Consequences

- The app's own sessions stay embedded (ADR-0005). Only the features above use a subprocess.
- These features need the `relate` CLI installed. When it is missing, or its version differs from the engine's, the app reports it.
- Each panel names the command it runs (ADR-0007, ADR-0040), and the command is the one the subprocess runs.
- CI has no `relate` CLI, so a test that needs the real CLI skips with a clear message when it is missing, as fixture tests do.
- An upstream request for published crates may be filed separately. This ADR does not record that one was filed.
- 2026-12-11, the upstream request was filed as relatedb/relate issue #1846 (serve, import, Neo4j pull and push, and extensions in the published crates). The subprocess stays until crates exist.
- 2026-12-12, ADR-0053 adds a rule for credentials: the runner gives them to the `relate` child only in its environment, never in an argument or a file the app writes, and never in a command shown to the user.
- 2026-12-12, the owner decided that Back up and convert (#56) uses the embedded engine's clone, not the CLI, so it is not among the features above. It shows the elapsed time, offers no Stop, and shows the equivalent `relate clone` command (ADR-0007) (#324).
- 2026-12-12, built in `relatitor_core::cli` (#55): the `CliRunner` trait and `SystemCli`, which finds `relate` on `PATH`, compares `relate --version --json` with `ENGINE_VERSION` and reports a missing CLI or another version without refusing, passes each value as its own argument and reads machine output; and a `Supervisor` that ends its children when stopped and when dropped (SIGTERM then a kill on Unix, a kill at once on Windows). Children of an app that crashes are not ended. The stub-CLI test runs on macOS, Windows and Linux.
