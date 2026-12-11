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
