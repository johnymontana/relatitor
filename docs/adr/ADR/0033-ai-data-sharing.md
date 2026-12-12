---
type: ADR
id: ADR-0033
number: 33
title: "Send only schema and ontology to the model by default"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 2
IN_AREA:
  - "[[Area/ask]]"
DEPENDS_ON:
  - "[[ADR/0032-ask-loop]]"
---
# ADR-0033: Send only schema and ontology to the model by default

## Context

Ask needs context to write good Cypher. Sample values and result rows help, and they are also the user's data leaving the device.

## Decision

By default only the schema and ontology are sent to the model provider. Sample values and result rows are switched on per database.

## Consequences

- With the defaults, answers are shown as rows and are not summarized by the model.
- The setting is visible on the Ask screen, so it is clear what a question will send.
- 2026-12-11, the per-database switches for sample values and result rows exist in `relatitor_core::settings` and are off by default (#7, PR #106). Nothing is sent to a model yet.
