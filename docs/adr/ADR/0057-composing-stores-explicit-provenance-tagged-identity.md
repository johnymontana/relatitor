---
type: ADR
id: ADR-0057
number: 57
title: "Composing stores: an explicit, provenance-tagged identity across one ontology group"
status: proposed
date:
  __type: date
  value: 2026-12-18
phases:
  - 4
IN_AREA:
  - "[[Area/fleet]]"
DEPENDS_ON:
  - "[[ADR/0039-across-databases]]"
  - "[[ADR/0006-read-only-by-default]]"
  - "[[ADR/0033-ai-data-sharing]]"
  - "[[ADR/0047-one-graph-surface-per-open-database]]"
  - "[[ADR/0051-settings-in-a-relate-store]]"
---
# ADR-0057: Composing stores: an explicit, provenance-tagged identity across one ontology group

## Context

ADR-0039 decides that a query across databases runs once per store, that results are stacked with a database column, and that the app does no joins. Equal node ids in two stores carry no shared identity. That answers "what does each memory say?" but not "what do these memories say together?".

The graph composition design (`docs/design/graph-composition/design.md`, approved 18 Dec 2026) adds Fleet → Compose: stores that share an ontology name are combined into one temporary, read-only graph that can be viewed and queried with full Cypher. That needs an identity across stores, which ADR-0039 does not provide.

This ADR amends ADR-0039 under rule 3 of the ADR README. It changes only the part of ADR-0039 that says the app does no joins: composition is a second, explicit operation beside stacked results. Query across, Compare and Fleet-wide actions keep ADR-0039 unchanged, and ADR-0039 stays accepted.

## Decision

- **Stacked results stay the default.** Query across and Compare keep ADR-0039. Composition is a separate action, Fleet → Compose, that the user starts on stores of one ontology-name group, at most 8 at a time.
- **Identity comes from three sources only, never from node ids.** Two nodes with the same label in different stores are the same element when, in this order:
  1. their values for the ontology's `unique` keys are equal;
  2. their normalised names are equal, by the Contents normalisation rule and field mapping;
  3. the user accepted a suggested semantic match between them. Key and name matches apply automatically; semantic matches are suggestions with their score and compared text until the user accepts them, one by one or above a threshold the user picks.
  An engine node id or element id never identifies anything across stores.
- **Sources are only read.** Composition reads one snapshot per store and records each store's checkpoint (ADR-0006). Nothing is written back to a source store. A source whose checkpoint has moved marks the composed graph stale and offers Recompose, which keeps the accepted matches.
- **Provenance is in reserved properties.** Every node and relationship of the composed graph carries `rt_sources`, the stores that hold it, and `rt_status`, one of `agreed`, `added` or `contradicted`. Conflicting property values are kept, each with its store, in the per-property map `rt_conflicts`. The ontology's labels and relationship types are unchanged, so plain Cypher filters on provenance, for example `WHERE n.rt_status = 'agreed'`.
- **The `rt_` prefix is reserved.** If a source store already uses `rt_sources`, `rt_status` or `rt_conflicts`, composing stops for that store and names the clash; the source's data is never renamed.
- **Contradictions are kept, not resolved.** Different values for one property of a matched node, and a `max_count: 1` relationship pointing to different targets in different stores, both mark the element `contradicted` and keep every value or target.
- **Agreement uses a quorum.** "Agreed" means held by at least the quorum the user sets, by default every selected store. A label's quorum counts only the stores that hold at least one node with that label.
- **The composed graph is one open database.** It opens with its own tab and a `Composed · N stores` mode pill, read-only, with one graph surface (ADR-0047). Ask treats it as one database under ADR-0033, and semantic matching sends text only after the user has seen what leaves the device.
- **Accepted matches are kept in settings** (ADR-0051), keyed by the ontology name and the canonical paths of the stores, so Recompose and a later Compose of the same stores find them again.

## Consequences

- Composition logic, matching and the Cypher that loads and reads the composed graph live in `relatitor-core` (ADR-0004). The UI asks the core.
- The settings schema gains a version for accepted matches. A store without them reads as having none.
- A match whose source has moved or been rewritten is not applied silently: it is shown as no longer found and the user can accept it again or forget it.
- Saving a composed graph as a new `.rl` file is optional and goes through the existing clone path. The saved file keeps the `rt_` properties as ordinary data.
- Resolving contradictions, or writing a resolution back to a source, is out of scope here and would need its own ADR.
- 2026-12-23, PR #739 implemented Compose. This ADR remains proposed. The implementation checks file identity as well as path for accepted matches. It stores `rt_conflicts` as JSON text because Relate 1.6.0 cannot store a map as a property.
- 2026-12-23, agreement counts the stores holding the element. A label or relationship type limits the participating stores, and agreement requires at least two. The temporary graph also records which stores supplied each field. Saved copies keep the provenance properties and omit the extra field evidence. Ask explains the distinction (PRs #743 and #745).
- 2026-12-23, the Conflicts list counts each disputed property and each constrained relationship end once across the composed snapshot. Canvas filters leave the list intact. Recompose rebuilds it (PR #744).
