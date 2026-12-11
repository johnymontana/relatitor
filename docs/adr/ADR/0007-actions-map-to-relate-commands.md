---
type: ADR
id: ADR-0007
number: 7
title: "Every action maps to something Relate already does"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 1
IN_AREA:
  - "[[Area/engine]]"
DEPENDS_ON:
  - "[[ADR/0005-embed-the-relate-engine]]"
---
# ADR-0007: Every action maps to something Relate already does

## Context

A GUI that invents its own operations drifts from the CLI and becomes hard to trust or reproduce.

## Decision

Each action in the app corresponds to a Relate CLI command, a Cypher statement or a procedure. Panels name the command they run. The mapping is kept in `docs/design/cli-map.md`.

## Consequences

- The app and the terminal never disagree about what happened.
- A feature Relate cannot do becomes an explicit in-app step, stated as such. Polygon search is the first example (ADR-0023).
