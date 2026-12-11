---
type: ADR
id: ADR-0009
number: 9
title: "Rust owns the graph and the page is a view"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 0
  - 1
IN_AREA:
  - "[[Area/graph-surface]]"
DEPENDS_ON:
  - "[[ADR/0008-nvl-in-a-web-view]]"
---
# ADR-0009: Rust owns the graph and the page is a view

## Context

With the graph drawn in a web page, state could live in the page, in Rust, or in both. Two owners would disagree after an edit, a failed validation or a page reload.

## Decision

Rust holds the graph data. It sends snapshots and commands to the page over a typed bridge. The page reports gestures. A gesture that would change data, such as a drawn relationship, is a proposal: Rust validates it and stages it before the page shows it as real. Commands sent before the page reports ready are queued. Every script is wrapped so that a failure in the page comes back to Rust as an error message.

## Consequences

- The page can be reloaded or replaced without losing data. Rust re-sends the snapshot.
- All editing rules live in the core, in one language.
- The bridge message set is an internal API and is versioned with the app.
