---
type: ADR
id: ADR-0005
number: 5
title: "Embed the Relate engine in process"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 0
IN_AREA:
  - "[[Area/engine]]"
DEPENDS_ON:
  - "[[ADR/0004-ui-and-core-crates]]"
---
# ADR-0005: Embed the Relate engine in process

## Context

Relate is an embedded database with no server. Shelling out to the `relate` binary would work, but it adds a process per query and a text protocol between the app and its data.

## Decision

On desktop, Relatitor embeds the Relate Rust crate. There is no subprocess and no server for the app's own sessions. When a store's format is newer than the embedded engine, the app says so plainly and names both versions. In the browser the engine is Relate compiled to WebAssembly (ADR-0013).

## Consequences

- The engine version is fixed when the app is built, so the status bar shows it.
- How the crate is consumed (crates.io or a git dependency) and which API is stable were not confirmed during design. The first engine issue confirms this, and falls back to the CLI with `--mode envelope` only if no usable Rust API exists.
- The app opts in to the ontology preview for its own sessions (ADR-0035).
- 2026-12-11, ADR-0045 records how the engine is consumed: `relate`, `relate-storage` and `relate-model` from crates.io, pinned to `=1.6.0`, with no CLI fallback. A store too new for the engine gives `SessionError::FormatTooNew`, which names the store's format and the engine version; the engine reports it only as message text (#5, PR #112). The app shows the engine version as a `Relate v1.6.0` pill in the title bar (`crates/relatitor/src/shell/chrome.rs`), not in a status bar.
