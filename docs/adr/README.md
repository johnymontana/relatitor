# Decision records

Every decision made about Relatitor is an architecture decision record (ADR) in this folder. The folder is a [Relate](https://relatedb.ai) markdown vault: each ADR is a markdown file, and the set can be queried as a graph. The format is itself ADR-0001.

## Layout

```
docs/adr/
  ADR/NNNN-short-slug.md   one decision
  Area/<area>.md           the areas decisions belong to
```

An ADR file:

```markdown
---
type: ADR
id: ADR-NNNN
number: N
title: "A short statement of the decision"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 2
IN_AREA:
  - "[[Area/map]]"
DEPENDS_ON:
  - "[[ADR/0021-natural-earth-basemap]]"
---
# ADR-NNNN: A short statement of the decision

## Context

## Decision

## Consequences
```

- `status` is `proposed`, `accepted` or `superseded`.
- `phases` lists the build phases the decision shapes: 0 is foundations, 1 to 5 are the phases in ADR-0042.
- Relationships are frontmatter keys holding wikilinks: `IN_AREA` to an area, `DEPENDS_ON` and `SUPERSEDES` to other ADRs.
- `DEPENDS_ON` is optional. A root decision that rests on no other ADR leaves it out.

## Rules

1. Take the next free number. Never reuse or renumber.
2. Do not change the decision of an accepted ADR. Write a new one with `SUPERSEDES`, and set the old one's status to `superseded`.
3. A new ADR that changes only part of an earlier one amends it. It lists the earlier ADR under `DEPENDS_ON` and says in its Context which part it changes. The earlier ADR stays `accepted` and gets a dated line naming the new one. ADR-0044 does this for ADR-0043, and ADR-0048 and ADR-0050 for ADR-0031 and ADR-0042.
4. Later facts and refinements go under Consequences as a dated line, in one format: `- YYYY-MM-DD, ...`. For example `- 2026-12-11, built in #8 (PR #109).` The Decision text is never rewritten.
5. Write the body under Context, Decision and Consequences. Cite other ADRs by id in the text, since wikilinks do not render on GitHub.
6. Add the new ADR to the index below.
7. Never open this folder with Relate for writing. Always pass `--read-only`, so that no manifest is written here.

## Querying

Needs the `relate` CLI. Checked with Relate v1.6.0.

```sh
# Every decision, in order
relate query "MATCH (a:ADR) RETURN a.id, a.title, a.status ORDER BY a.number" -d docs/adr --read-only

# Decisions in one area
relate query "MATCH (a:ADR)-[:IN_AREA]->(:Area {name: 'graph-surface'}) RETURN a.id, a.title ORDER BY a.number" -d docs/adr --read-only

# What a decision rests on
relate query "MATCH (a:ADR {id: 'ADR-0011'})-[:DEPENDS_ON*1..3]->(b:ADR) RETURN DISTINCT b.id, b.title" -d docs/adr --read-only

# Decisions that shape a phase
relate query "MATCH (a:ADR) WHERE 2 IN a.phases RETURN a.id, a.title ORDER BY a.number" -d docs/adr --read-only

# The full text of one decision
relate query "MATCH (a:ADR {id: 'ADR-0017'}) RETURN a.body" -d docs/adr --read-only
```

This README is loaded as a `Vault` node. Match on the `ADR` label to leave it out.

## Index

For the current behavior behind the Fleet records, see [discovery](../architecture.md#reading-fleet-rows-without-opening-databases), [Compose](../architecture.md#composition-in-fleet), [checkpoint reviews](../architecture.md#local-fleet-review-history) and [agent contexts](../architecture.md#agent-contexts-in-fleet). Implementation notes under Consequences leave the recorded status unchanged.

| ADR | Decision | Area |
|---|---|---|
| [ADR-0001](ADR/0001-adrs-in-a-relate-markdown-vault.md) | Record decisions as numbered ADRs in a Relate markdown vault | process |
| [ADR-0002](ADR/0002-rust-and-gpui-one-codebase.md) | Build in Rust on GPUI, one codebase for four targets | platform |
| [ADR-0003](ADR/0003-pin-the-toolchain.md) | Pin Rust 1.100.1, gpui 0.3.0, wry 0.58.2 and NVL 2.1.2 | platform |
| [ADR-0004](ADR/0004-ui-and-core-crates.md) | Split the workspace into a GPUI app crate and a core crate with no UI | platform |
| [ADR-0005](ADR/0005-embed-the-relate-engine.md) | Embed the Relate engine in process | engine |
| [ADR-0006](ADR/0006-read-only-by-default.md) | Open read-only by default and take the writer lease only for editing | engine |
| [ADR-0007](ADR/0007-actions-map-to-relate-commands.md) | Every action maps to something Relate already does | engine |
| [ADR-0008](ADR/0008-nvl-in-a-web-view.md) | Draw the graph with NVL in a web view inside the GPUI window | graph-surface |
| [ADR-0009](ADR/0009-rust-owns-the-graph.md) | Rust owns the graph and the page is a view | graph-surface |
| [ADR-0010](ADR/0010-keyboard-scoping.md) | Scope plain-key bindings to GPUI focus | graph-surface |
| [ADR-0011](ADR/0011-popups-over-the-graph.md) | Native popups over the graph on macOS, in-page popups on Windows and Linux | graph-surface |
| [ADR-0012](ADR/0012-linux-on-xwayland.md) | Linux runs on X11 or XWayland for now | platform |
| [ADR-0013](ADR/0013-web-viewer-first.md) | The web build is a viewer first | web |
| [ADR-0014](ADR/0014-name-and-brand.md) | The name is Relatitor and it wears the Relate brand | brand |
| [ADR-0015](ADR/0015-fira-code.md) | Fira Code for code and data, with ligatures on | brand |
| [ADR-0016](ADR/0016-dark-and-light-themes.md) | Ship dark and light themes from the first release | theme |
| [ADR-0017](ADR/0017-label-palette.md) | Eight label colours in a fixed order, then neutral | colour |
| [ADR-0018](ADR/0018-scales-status-and-selection.md) | One-hue scale for amounts, cyan to amber for vectors, and status colours | colour |
| [ADR-0019](ADR/0019-vectors-as-pictures.md) | Draw vector properties as pictures | vectors |
| [ADR-0020](ADR/0020-lenses-from-types.md) | Lenses and typed cells come from the types in the data | lenses |
| [ADR-0021](ADR/0021-natural-earth-basemap.md) | Bundle a Natural Earth basemap and draw it natively | map |
| [ADR-0022](ADR/0022-basemap-defaults.md) | Basemap defaults: Web Mercator, three tiers, world to metro | map |
| [ADR-0023](ADR/0023-area-search.md) | Search by box and radius in the engine, by polygon in the app | map |
| [ADR-0024](ADR/0024-dots-shading-and-lines.md) | Dots first, region shading as a toggle, lines between places | map |
| [ADR-0025](ADR/0025-places-that-are-areas.md) | Treat a place that matches a basemap outline as an area | map |
| [ADR-0026](ADR/0026-time-lens-dates.md) | Time lens: parse text dates for viewing, week start follows the system | time |
| [ADR-0027](ADR/0027-vectors-lens.md) | Vectors lens: principal components first, sampling above 20,000 points | vectors |
| [ADR-0028](ADR/0028-search-by-meaning.md) | Search by meaning reads the embedding model's name from the data | vectors |
| [ADR-0029](ADR/0029-remote-images.md) | Remote images are off by default | lenses |
| [ADR-0030](ADR/0030-source-reader.md) | Source reader: match names in the text and detect the document shape | lenses |
| [ADR-0031](ADR/0031-query-workspace.md) | Query workspace: one result at a time, guardrails on, styling from the start | query |
| [ADR-0032](ADR/0032-ask-loop.md) | Ask: draft, plan with EXPLAIN, repair, then run read-only | ask |
| [ADR-0033](ADR/0033-ai-data-sharing.md) | Send only schema and ontology to the model by default | ask |
| [ADR-0034](ADR/0034-model-providers.md) | Anthropic or OpenAI, with the user's own key in the system keychain | ask |
| [ADR-0035](ADR/0035-ontology-studio.md) | Ontology studio: graph and document in step, diff before save | ontology |
| [ADR-0036](ADR/0036-staged-editing.md) | Editing is staged and commits as one transaction | editing |
| [ADR-0037](ADR/0037-fleet-discovery.md) | Find databases through watched folders and recents | fleet |
| [ADR-0038](ADR/0038-busy-databases.md) | Show busy databases as locked and offer the served connection | fleet |
| [ADR-0039](ADR/0039-across-databases.md) | Across databases: stacked results and no joins | fleet |
| [ADR-0040](ADR/0040-operate-and-serve.md) | Operate panels, and serve processes the app starts and stops | operate |
| [ADR-0041](ADR/0041-overview-findings.md) | Overview shows headline numbers and four groups of findings | database |
| [ADR-0042](ADR/0042-build-order.md) | Build in five phases, with phase 2 split into two milestones | planning |
| [ADR-0043](ADR/0043-apache-licence-and-published-brief.md) | Apache 2.0 licence, and the illustrated design brief is published | process |
| [ADR-0044](ADR/0044-commit-the-brand-files-the-app-needs.md) | Commit only the Relate brand files the app needs, in assets/brand | brand |
| [ADR-0045](ADR/0045-pin-the-engine-crates.md) | Pin the Relate engine crates exactly, and upgrade them in their own pull request | engine |
| [ADR-0046](ADR/0046-cli-subprocess-for-features-with-no-crate.md) | Features with no published crate run through the relate CLI as a subprocess | engine, operate |
| [ADR-0047](ADR/0047-one-graph-surface-per-open-database.md) | One graph surface per open database | graph-surface |
| [ADR-0048](ADR/0048-guardrails-after-m0.md) | The row limit is a display limit, and a statement timeout is always on | query |
| [ADR-0049](ADR/0049-status-bar.md) | The shell has a status bar | engine |
| [ADR-0050](ADR/0050-m1-scope-and-order.md) | M1 is verified on macOS, the action registry and settings store come first, and the input pass comes before popup work | planning |
| [ADR-0051](ADR/0051-settings-in-a-relate-store.md) | User settings live in a Relate store, not in settings.json | engine |
| [ADR-0052](ADR/0052-neo4j-connections-in-settings-passwords-in-keychain.md) | Neo4j and Aura connections live in the settings store, and their passwords only in the system keychain | operate |
| [ADR-0053](ADR/0053-credentials-reach-the-cli-in-the-child-environment.md) | Credentials reach the relate CLI only in the child process's environment | operate, engine |
| [ADR-0054](ADR/0054-read-write-serving-lets-the-serve-child-hold-the-lease.md) | Read-write serving lets the serve process hold the writer lease, while the app stays a reader | operate, engine |
| [ADR-0055](ADR/0055-basemap-tier-format.md) | Basemap tiers ship as a topological binary format with shared arcs, read by a small Rust reader | map |
| [ADR-0056](ADR/0056-map-detail.md) | Keep the Map lens offline at world to metropolitan scale (proposed) | map |
| [ADR-0057](ADR/0057-composing-stores-explicit-provenance-tagged-identity.md) | Composing stores: an explicit, provenance-tagged identity across one ontology group (proposed amendment to ADR-0039) | fleet |
| [ADR-0058](ADR/0058-browser-fleet.md) | Read-only browser Fleet and temporary comparison surfaces (proposed amendment to ADR-0013 and ADR-0047) | web, fleet, graph-surface |
