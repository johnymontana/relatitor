---
type: ADR
id: ADR-0013
number: 13
title: "The web build is a viewer first"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 5
IN_AREA:
  - "[[Area/web]]"
DEPENDS_ON:
  - "[[ADR/0005-embed-the-relate-engine]]"
  - "[[ADR/0008-nvl-in-a-web-view]]"
---
# ADR-0013: The web build is a viewer first

## Context

In the browser Relate runs as WebAssembly with JSON snapshots, a single thread, and OPFS storage that is available only inside a worker. Large Parquet stores are a desktop job.

## Decision

The web build opens a dropped `.rl` file or a database kept in browser storage, and it is a viewer first. Editing, fleet management, serve, import and sync are desktop features until there is a reason to bring them over.

## Consequences

- The engine runs in a worker and the core talks to it through the same trait as the native engine.
- The web build comes last in the build order (ADR-0042) and has not been tested.
- 2026-12-11, the core is ready for a second engine: the `Engine` and `EngineSession` traits in `relatitor_core::engine` (#5, PR #112) and the engine-free result types in `relatitor_core::result` (#6, PR #108). Relate's WebAssembly build (`relate-wasm`) is not published, so the web build needs a git dependency or a published package (`docs/architecture.md`, #89).
- 2026-12-25, proposed ADR-0058 extends the viewer to read-only Fleet and opt-in live inspection. Editing and Fleet maintenance stay on desktop.
