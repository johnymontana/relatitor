---
type: ADR
id: ADR-0041
number: 41
title: "Overview shows headline numbers and four groups of findings"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 1
  - 5
IN_AREA:
  - "[[Area/database]]"
DEPENDS_ON:
  - "[[ADR/0020-lenses-from-types]]"
---
# ADR-0041: Overview shows headline numbers and four groups of findings

## Context

Opening an unfamiliar graph should take a minute to understand. The sample data held problems a summary could have pointed at: placeholder embeddings, a place geocoded to the wrong continent, duplicate entity nodes.

## Decision

The Overview tab shows counts, the schema graph and the catalog with no query typed. A findings panel reports four groups: duplicates and near-duplicates, misplaced or missing data, query and index health, and structure oddities. Full property profiles live in the Schema tab.

## Consequences

- Findings come from cheap checks: catalog against data, value distributions, vector statistics.
- The first release shows catalog-level findings. The full findings engine ships last (ADR-0042).
- A finding is a pointer, not a fix. Fixes go through edit mode.
