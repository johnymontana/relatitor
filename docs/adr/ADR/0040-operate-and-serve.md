---
type: ADR
id: ADR-0040
number: 40
title: "Operate panels, and serve processes the app starts and stops"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 2
  - 5
IN_AREA:
  - "[[Area/operate]]"
DEPENDS_ON:
  - "[[ADR/0007-actions-map-to-relate-commands]]"
---
# ADR-0040: Operate panels, and serve processes the app starts and stops

## Context

The rest of the Relate CLI is serve, clone, import, pull, push and extensions. Serving a database lets Neo4j Browser, drivers and MCP hosts use it.

## Decision

- Operate has six panels: serve, back up and convert, sync with Neo4j, import, extensions and limits. Each names the command it runs.
- Relatitor starts and stops serve processes and shows their status. It does not restart them on failure and does not start them at login.
- Serve binds to loopback by default. Unauthenticated Bolt is never exposed beyond loopback.
- Push and import show a dry run before anything is sent or written.

## Consequences

- Serve and "back up and convert" ship early. Import, sync, extensions and limits ship last (ADR-0042).
- A serve process the app started is stopped when the app quits.
- 2026-12-11, ADR-0045 records that Relate 1.6.0 publishes no crate for serve, import, Neo4j pull and push, or extensions; only the CLI offers them. How the app reaches them is an open decision for the owner, due before the M2 serve work (#55).
- 2026-12-11, ADR-0046 settles the open decision above. Serve, import, Neo4j pull and push, and extensions run through the installed `relate` CLI as a subprocess, behind a small trait in the core, reading only machine output. Serve still binds to loopback only, as decided here.
- 2026-12-12, ADR-0054 lets a serve process the app started hold the writer lease for read-write serving, after the person confirms, with a credential the app generates, keeps in the keychain and passes only in the child's environment. Serve stays bound to loopback.
- 2026-12-12, back up and convert is built (issue #56) on the embedded engine's clone, `relate::Database::clone`, not the CLI, by the owner's decision on the issue; the panel names the equivalent `relate clone` command. Relate 1.6.0 as linked offers Parquet, JSON and Markdown snapshots into a directory and into a `.rl` file alike; a Markdown copy is refused unless every node has a unique `name`. The clone has no progress and no stop, so the panel shows the time passed. An existing target is never overwritten and the source is only read.
- 2026-12-12, the Serve panel is built (issue #332): it runs `relate serve --host 127.0.0.1` through the installed CLI and the core's supervisor, offers no other host, and refuses unauthenticated serving beyond loopback in its plan check before anything is bound. It starts and stops the child and shows its status and log; it never restarts it and starts nothing at login. Quitting the app stops every serve child through the supervisor.
- 2026-12-12, the limits panel is built read-only (issue #232) as "Limits and durability", naming `SHOW SETTINGS`; changing a limit still ships last. Relate 1.6.0 reports checkpoint and format settings in `SHOW SETTINGS` but no graph size limit, traversal depth or memory limit, so the panel shows only what the engine reports.
