---
type: ADR
id: ADR-0037
number: 37
title: "Find databases through watched folders and recents"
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
---
# ADR-0037: Find databases through watched folders and recents

## Context

Relate databases are cheap to create, so they pile up across a disk. A full disk scan is slow and intrusive.

## Decision

Databases are found through folders the user chooses to watch, plus recently opened paths. There is no disk scan. The fleet home is a table. Databases that share a name are grouped automatically, and tags the user sets sit on top of the grouping. Size, counts and format are read from store metadata without opening the store.

## Consequences

- A database outside every watched folder appears only after it has been opened once.
- Counts for a database with an active writer come from its last checkpoint.
