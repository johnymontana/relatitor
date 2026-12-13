---
type: ADR
id: ADR-0006
number: 6
title: "Open read-only by default and take the writer lease only for editing"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 0
  - 1
IN_AREA:
  - "[[Area/engine]]"
DEPENDS_ON:
  - "[[ADR/0005-embed-the-relate-engine]]"
---
# ADR-0006: Open read-only by default and take the writer lease only for editing

## Context

Relate allows one writer per database. A `.rl` file cannot be read at all while its writer has it open. A tool that takes the writer lease just to browse would block the agent or pipeline that owns the data.

## Decision

Every database opens as a read-only snapshot. A directory store can follow a live writer (`--read-only=live`). Relatitor takes the writer lease only when the user switches to edit mode, and releases it when they leave. A mode pill is always visible so it is clear whether the store can change.

## Consequences

- Browsing never locks or changes a store.
- Listing databases reads metadata the way `relate info` does, without opening them.
- Edit mode has to take and release the lease cleanly and show clearly when another process holds it (ADR-0036, ADR-0038).
- 2026-12-11, the core enforces this through sessions (#5, PR #112). `relatitor_core::session::Session::open` opens a snapshot by default, opens `Live` only for a directory store, and refuses `Writer`. A read-only session also sets the engine's read access mode, so a write is refused before any work. A `.rl` held by a writer process gives `SessionError::Locked`, not a hang. A store is described with `relate_storage::store_info_uri`, which takes no lock. Gap: `Engine::open` is public and accepts a `Writer` configuration, so the refusal can be bypassed outside the session API (#123). The mode pill is in the shell's database header (#11, PR #117).
- 2026-12-11, the owner settled the mode pill tones. `Editing` uses the warning tone. `Read-only · live` gets its own accent, an accent role to be chosen in the issue, so that it is not mistaken for a frozen snapshot. `Read-only · snapshot` stays neutral. Each keeps its icon and its word (ADR-0018). `docs/design/screens.md`, "Shell".
- 2026-12-11, ADR-0051 moves the app's own settings into a single-file `.rl` store in the config folder, which the app writes outside edit mode, taking the writer lease only briefly for each save. Read-only by default applies to the user's databases; the settings store is the app's own data, is not listed among them by default, and does not change this decision.
- 2026-12-11, the gap is closed (#123). `OpenConfig` has a private grant that only the core sets, through the crate-private `Session::open_writer`, and the embedded engine refuses a `Writer` configuration without it with `SessionError::Unsupported`. Other crates can no longer build an `OpenConfig` from a struct literal; they use `OpenConfig::new` and its `with_` setters.
- 2026-12-12, the app opens stores (#17). Every store opens as a snapshot. The `Read-only · live` pill uses the accent role, with the eye icon; the snapshot pill stays neutral with the lock icon. The pill switches between snapshot and live only for a directory store; for a `.rl` file it is a label, and the engine refuses live for one. A locked `.rl` shows the lock with Retry and no Open live. A test copies every fixture, as a directory and as a `.rl`, opens it as a snapshot (and live, for directories), runs a read and closes it, and finds the same files with the same sizes and checksums before and after: opening writes nothing (`crates/relatitor-core/tests/open_database.rs`).
- 2026-12-12, the inspector reads the node or relationship it shows again every 2 s while a directory store is followed live, so a writer's change shows (#248). Relate 1.6.0 tells a live reader nothing when the writer commits, so the app asks. A snapshot is never read again.
- 2026-12-12, the owner confirmed that going between snapshot and live is a click on the mode pill (directory stores only), that a failed open offers Retry only when the store was locked or the error was unexpected, and that a second statement while one runs is refused, not queued (issue #156).
- 2026-12-12, ADR-0054 adds one case and does not supersede this decision: while a database is served read-write, the `relate serve` process the app started holds the writer lease. The app itself stays a reader outside edit mode, follows a directory store live while it is served read-write, and shows that in the mode pill. Stopping serve, closing the database or quitting the app ends the process and the lease.
- 2026-12-13, Relate 1.6.0: a read transaction on a session that follows its writer live keeps one state until it ends; a held read stalls the follower's reload across a checkpoint gap after about 5 s, so the inspector holds it only for one node read, and ends it on every path (issue #308).
