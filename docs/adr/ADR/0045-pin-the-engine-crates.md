---
type: ADR
id: ADR-0045
number: 45
title: "Pin the Relate engine crates exactly, and upgrade them in their own pull request"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 0
IN_AREA:
  - "[[Area/engine]]"
DEPENDS_ON:
  - "[[ADR/0003-pin-the-toolchain]]"
  - "[[ADR/0005-embed-the-relate-engine]]"
---
# ADR-0045: Pin the Relate engine crates exactly, and upgrade them in their own pull request

## Context

ADR-0005 embeds the Relate engine and left open how the crate is consumed and which API is stable. The engine spike (issue #3, PR #104) settled it. The crates are published on crates.io and are usable, so ADR-0005 stands and needs no CLI fallback.

`crates/relatitor-core/Cargo.toml` pins three engine crates, each as `=1.6.0`:

- `relate`, the engine's embedding facade.
- `relate-storage`, for the cold metadata read the facade does not re-export.
- `relate-model`, for the vector coordinate types inside `relate::Value`.

`chrono` is also a dependency, with a loose version (`0.4`), for the date and time types inside `relate::Value`. It is not an engine crate and is not pinned here.

Some of the app's behaviour depends on engine message text and on engine behaviour that is not typed in the API. `ENGINE_VERSION` in `crates/relatitor-core/src/engine.rs` is kept by hand, because the crate has no public version constant. A test compares it with the version in `Cargo.lock`.

## Decision

- The app depends on the engine as ordinary Rust crates from crates.io: `relate`, `relate-storage` and `relate-model`, all pinned exactly to `=1.6.0`. The three move together.
- An engine upgrade is its own pull request, never done in passing, as for gpui (ADR-0003).
- An engine upgrade must re-run the tests that depend on engine message text and behaviour. These include the sessions tests, which match some engine errors by message text, and the check that `ENGINE_VERSION` equals what `Cargo.lock` resolves. The pull request updates `ENGINE_VERSION` by hand.

## Consequences

Facts found in M0 that shape later work (`docs/architecture.md`, "The desktop dependency" and "Sessions"):

- The engine has no row limit. It produces every row, and the app cuts the result afterwards. The limit does not bound memory.
- Safe mode can only be set when a store is opened. A session that needs the other setting opens the store again.
- Cancellation is cooperative. The engine checks the token while it produces rows and in long loops.
- A store that is too new, a missing store and a safe-mode refusal reach the app only as message text, so the app matches the wording and its tests pin it. This is why an upgrade must re-run those tests.
- 2026-12-11, "Not decided here" below is now decided by ADR-0046: these features run through the installed `relate` CLI as a subprocess, behind a small trait in the core. Issues for them may start.
- 2026-12-12, the embedded engine gives the same messages for a path with nothing at it and for one that exists but is not a store (Relate 1.6.0: 'database not found', 'requires an existing database' for a missing path and for an empty folder, 'is not a database directory' for a file without the `.rl` suffix, 'not a Relate .rl bundle (missing magic …)' for a `.rl` file of other bytes). They are listed in one place, `engine/embedded.rs`, and map to `SessionError::NotFound` when nothing is at the path and to `SessionError::NotAStore` when something is; the test in `tests/sessions.rs` that matches this text is re-run on an engine upgrade (issue #282).

## Not decided here

Relate 1.6.0 publishes no crate for these features: serve, import (CSV and Parquet), Neo4j pull and push, and extensions. Only the `relate` CLI offers them.

How the app reaches them is open. The options are to run the `relate` CLI as a subprocess, to ask upstream to publish crates, or to take a git dependency. This is the owner's decision. It is due before the M2 serve work starts. Until then, no issue for these features should start.
