---
type: ADR
id: ADR-0051
number: 51
title: "User settings live in a Relate store, not in settings.json"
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
  - "[[ADR/0006-read-only-by-default]]"
  - "[[ADR/0034-model-providers]]"
  - "[[ADR/0045-pin-the-engine-crates]]"
---
# ADR-0051: User settings live in a Relate store, not in settings.json

## Context

M0 built settings as JSON files in the platform config folder: `settings.json` for the app, and one file per database (issue #7, `relatitor-core/src/settings/`). No ADR decided that form. API keys are in the system keychain (ADR-0034). M1 adds query history, saved queries and graph styles, which would all be written into those files.

The owner decided on 2026-12-11, after M0.

## Decision

- **What moves.** Everything the app persists about itself goes into a Relate store: app settings (theme, window and panel layout, default guardrails), recents and watched folders, and all per-database data (label colours, graph styles, saved queries and their parameters, query history). API keys stay in the system keychain (ADR-0034). Nothing secret goes in the store.
- **Form.** One single-file `.rl` store in the app's config folder, the folder the settings file uses today. The app is its only writer. It takes the writer lease only briefly for each save and reads from a read-only snapshot otherwise, so a second Relatitor process is not locked out for long.
- **Access.** Through the embedded engine in `relatitor-core` (ADR-0005, ADR-0045), with values always as parameters. The settings model is a small graph with a schema version. Changes to it are migrations in the core, with tests that build a store in a temporary folder.
- **No import.** An existing `settings.json` from an M0 development build is ignored. The JSON settings code is removed when the store lands.
- **Newer versions.** A settings store written by a newer app or engine version is left untouched. The app runs that session on defaults, does not save, and shows a notice.
- **Timing.** Built at the start of M1, before the issues that add history, saved queries and graph styles, so that they are written once against the store (ADR-0050).
- **Override.** A settings folder override (`--settings-dir` and an environment variable, issue #126) still exists, so that tests, manual checks and agents use a temporary folder.
- **Listing.** The settings store is not listed among the user's databases by default.

## Consequences

- One storage engine holds the app's own data and the user's. Saved queries, history and styles become a graph that Relatitor itself can query.
- This is the one store the app writes outside edit mode. Read-only by default (ADR-0006) applies to the user's databases; the settings store is the app's own data.
- Settings are no longer a hand-editable text file.
- Startup opens a store before the first window.
- The app depends on the engine's file format for its own data, hence the newer-version rule.
- Only development builds exist, so ignoring `settings.json` loses nothing a user relies on.
- 2026-12-11, the override is built (issue #126): `--settings-dir` and `RELATITOR_SETTINGS_DIR` name a folder, never a file, created if missing, and the flag wins. The app chooses the folder once at start and every settings path uses it; the store of issue #137 goes inside that folder. Today it still holds the JSON settings files.
- 2026-12-11, built (issue #137). The store is `settings.rl` in the settings folder, read once from a read-only snapshot before the first window and written on its own thread, which takes the writer lease only for each save and writes it in one transaction. The graph model, the schema version (1) and the migration chain are in `relatitor-core/src/settings/`. A store held by another process, written by a newer app or engine, or not readable as a store gives `SettingsNotice`; a newer store is left byte-for-byte unchanged and a damaged one is moved aside. No JSON settings file is read or written. Confirmed with Relate 1.6.0: a `.rl` held by a writer cannot be opened read-only, and a writer cannot take it while a reader has it open, also within one process; both are held only for moments. Measured on macOS, the layout is known 72 to 78 ms after the process starts, in debug and release builds; with no store it is the same, so the store adds little and no cache is needed.
- 2026-12-12, the query history is in use (issue #29). A database's history is keyed by its canonical path, with no store id: no store reports one the app can read yet. Clearing a history is a new queued operation, `SettingsStore::clear_history`, which deletes that database's `HistoryEntry` nodes in the next save, drops its entries still queued, and keeps those recorded after it; it adds no label, property or migration, so the schema version stays 1.
- 2026-12-12, schema version 4 (issue #321): each property of a database's `QueryGuardrails` node is optional, stored only once that pill is changed for the database, and an absent one follows the defaults. The step adds no statement. Rows written at version 3 hold all three pills and which were chosen is not known; they are read as chosen, so those databases keep what they showed. The new version keeps a version-3 build, which would read a node missing a pill as nothing saved, from writing over it.
- 2026-12-12, saves merge by field under the writer lease (issue #245). A save of the app settings or of one database's preferences carries the copy its handle started from; the writer thread reads what the store holds in the same lease and writes only the fields that handle changed, so a second handle on the same folder, a second window's or a second running copy's, no longer loses a setting it saved. A field both changed takes the last save, whole (the recents and the saved queries are each one field). A store with a migration still to run, and preferences the handle never loaded, are written whole. No schema step. A handle's copy in memory is not refreshed from the store.
- 2026-12-12, Relate 1.6.0 stores report no id in their metadata (directory or .rl), so preferences and history stay keyed by the canonical path; when an engine reports an id it becomes the key, and data saved under the path is still found (#224).
- 2026-12-13, the settings folder also holds `relatitor.log` (and `relatitor.log.1` after rotation), the run's notices and panics (issue #462). It is not a settings file and nothing reads it back.
- 2026-12-23, the 0.3.0 and 0.3.1 alphas use schema 13 for per-database Fleet preferences. Schema 14 adds accepted matches for Compose (proposed ADR-0057). Schema 15 adds a local checkpoint review (#704). Each migration changes only the version marker. Absent matches and reviews stay empty. Older builds leave newer settings stores untouched.
