---
type: ADR
id: ADR-0031
number: 31
title: "Query workspace: one result at a time, guardrails on, styling from the start"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 1
IN_AREA:
  - "[[Area/query]]"
DEPENDS_ON:
  - "[[ADR/0006-read-only-by-default]]"
  - "[[ADR/0008-nvl-in-a-web-view]]"
---
# ADR-0031: Query workspace: one result at a time, guardrails on, styling from the start

## Context

The Query tab does the job Neo4j Browser does for a server. Design questions were whether results stack, which safety limits apply by default, and how much graph styling the first release carries.

## Decision

- One result at a time, with history, and the option to pin a result in its own tab.
- A result can be read as a graph, a table, a plan or raw JSON.
- A statement timeout, safe mode and a row limit are on by default and sit in the toolbar beside the session namespace.
- Explain shows the plan and the engine's notifications with their remedies, without running anything.
- Styling ships from the start: colour and caption per label, size by a property, colour by a property, relationship width and caption.

## Consequences

- An exploratory query cannot hang the app.
- Style settings are saved per database, with the label colour assignment (ADR-0017).
