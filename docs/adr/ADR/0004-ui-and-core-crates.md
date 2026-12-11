---
type: ADR
id: ADR-0004
number: 4
title: "Split the workspace into a GPUI app crate and a core crate with no UI"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 0
IN_AREA:
  - "[[Area/platform]]"
DEPENDS_ON:
  - "[[ADR/0002-rust-and-gpui-one-codebase]]"
---
# ADR-0004: Split the workspace into a GPUI app crate and a core crate with no UI

## Context

Fleet discovery, sessions, edit staging, the ontology service, the Ask loop, fan-out queries, type profiling, filter compilation and vector projection are all logic that can be tested without a window. The web build needs the same logic with a different engine.

## Decision

A Cargo workspace with two main crates:

- `relatitor`: the GPUI application. Shell, editors, tables, inspector, lenses, graph surface host.
- `relatitor-core`: everything else. It has no dependency on GPUI or on any windowing crate.

The core talks to Relate in process.

## Consequences

- Core logic is covered by ordinary `cargo test` runs in CI on all platforms.
- UI code never builds Cypher strings. It asks the core, which returns parameterized statements.
- The web build swaps the engine behind a trait in the core.
