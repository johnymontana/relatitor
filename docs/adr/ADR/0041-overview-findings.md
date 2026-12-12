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
- 2026-12-12, built (issue #18): the Overview's catalog-level findings: an index on a label or relationship type with no data, a constraint on one with no data, a label with no index at or above a node threshold (10,000), and a vector index whose declared dimension does not match a sample of up to 1,000 of its stored vectors. Relate 1.6.0 gives the declared dimension only in the `options` column of `SHOW INDEXES` (with `YIELD`), not in its default columns, so the check reads that. Each finding carries a statement that shows its evidence and passes safe mode. The schema graph and the value-level groups are not built.
- 2026-12-12, built (issue #20): full property profiles in the Schema tab, on demand per property, from bounded statements that pass safe mode and carry the default timeout: the share of a sample of up to 10,000 nodes or relationships that have the property, distinct values up to 1,000, the range of numbers and dates, the length range of strings, date stored as text, and the dimension and sparsity of a sample of vectors. The sample sizes are named constants.
- 2026-12-12, the owner confirmed the Overview's 10,000-node threshold for a label with no index, the sample sizes of the Schema tab's profiles, and the Overview's counts running under the default timeout from Settings, not the Query tab's pill (issue #156).
