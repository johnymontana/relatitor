---
type: ADR
id: ADR-0038
number: 38
title: "Show busy databases as locked and offer the served connection"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 4
IN_AREA:
  - "[[Area/fleet]]"
DEPENDS_ON:
  - "[[ADR/0006-read-only-by-default]]"
  - "[[ADR/0037-fleet-discovery]]"
---
# ADR-0038: Show busy databases as locked and offer the served connection

## Context

A `.rl` file cannot be read while its writer has it open. The writer may also be serving the store over HTTP or Bolt.

## Decision

A database with an active writer is shown as locked, with the counts from its last checkpoint. If the writer is serving HTTP or Bolt, the app offers to connect through that.

## Consequences

- The core needs a remote session type beside the embedded one.
- A locked database never blocks the fleet list or a query across other databases.
- 2026-12-11, opening a `.rl` held by a writer process returns `SessionError::Locked`, not a hang (`crates/relatitor-core/tests/sessions.rs`, #5, PR #112). The cold metadata read beside a live writer is tested for a directory store only. Reading a `.rl` file's metadata while its writer holds it has not been tested.
