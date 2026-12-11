---
type: ADR
id: ADR-0001
number: 1
title: "Record decisions as numbered ADRs in a Relate markdown vault"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 0
IN_AREA:
  - "[[Area/process]]"
---
# ADR-0001: Record decisions as numbered ADRs in a Relate markdown vault

## Context

Relatitor was designed over six drafts of a design brief. Each draft ended with decisions, and those decisions lived only in the brief. Coding agents and contributors need them beside the code, in a form they can read one at a time and also query as a set.

## Decision

Architecture decision records live in `docs/adr/`, which is a Relate markdown vault.

- One file per decision: `ADR/NNNN-short-slug.md`, numbered from 0001. A number is never reused.
- Frontmatter carries `type: ADR`, `id`, `number`, `title`, `status`, `date` and `phases`. Relationships are frontmatter keys holding wikilinks: `IN_AREA`, `DEPENDS_ON` and `SUPERSEDES`.
- The body has three headings: Context, Decision, Consequences.
- A decision that changes gets a new ADR that supersedes the old one. The old file stays and its status becomes `superseded`.
- The vault is opened read-only (`relate query ... -d docs/adr --read-only`), so Relate never writes a manifest into it.

## Consequences

- ADRs read as plain markdown on GitHub and are queryable as a graph with the Relate CLI.
- Relatitor can open its own decision log once markdown vault stores are supported.
- Wikilinks do not render on GitHub, so ADR bodies cite other records by id as text.
- `docs/adr/README.md` becomes a `Vault` node when the folder is opened. Queries should match on the `ADR` label.
