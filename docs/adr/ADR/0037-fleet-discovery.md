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
- 2026-12-11, M0 built pieces the fleet will use. The app settings keep recents (most recent first, at most 20) and watched folders (#7, PR #106). A store is described cold with `relate_storage::store_info_uri`, with no lock (#5, PR #112). That read gives counts and the catalog only for Parquet stores. For JSON and Markdown codec stores it has neither, and the CLI's `relate info` has the same limit (`docs/architecture.md`, #76, #84).
- 2026-12-11, the owner decided that for stores whose cold metadata read has no counts (JSON and Markdown codec stores), the fleet list and Overview show counts as unknown until the store is opened. Listing never opens a store (ADR-0006). An upstream request for counts in the cold read may be filed separately.
- 2026-12-11, an upstream request for counts in the cold metadata read for JSON and Markdown codec stores was filed as relatedb/relate issue #1845.
- 2026-12-11, the schema catalog built in #133 follows this. `Catalog::cold` reads a store's metadata without opening it or taking a lock: a Parquet store gives its node and relationship totals, indexes and constraints; a JSON or Markdown codec store gives counts as unknown, which become numbers once the store is opened and the catalog is loaded through its session. A test checks that the cold read leaves the store's files unchanged.
- 2026-12-12, the app records recents (#17). A store that opens goes to the front of the recents, as an absolute path without symbolic links resolved. When the list loads, recents whose path no longer exists are dropped and the shorter list is saved; the check only asks whether the path exists and never opens a store. Until fleet home (M5), a simple home screen lists the recents.
- 2026-12-23, Since review compares a saved observation with the existing Fleet metadata (#704). A changed file identity, a gap in observation or an unexplained change can make the comparison uncertain. Only Mark reviewed and Read additions request snapshots for this feature. The review stays on this device (ADR-0051).
