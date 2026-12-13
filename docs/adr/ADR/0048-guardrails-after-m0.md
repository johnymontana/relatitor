---
type: ADR
id: ADR-0048
number: 48
title: "The row limit is a display limit, and a statement timeout is always on"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 1
IN_AREA:
  - "[[Area/query]]"
DEPENDS_ON:
  - "[[ADR/0031-query-workspace]]"
  - "[[ADR/0045-pin-the-engine-crates]]"
---
# ADR-0048: The row limit is a display limit, and a statement timeout is always on

## Context

ADR-0031 puts a statement timeout, safe mode and a row limit on by default, so that an exploratory query cannot hang the app. M0 found how the engine behaves (ADR-0045, `docs/architecture.md`, "Sessions"):

- The engine has no row limit. It produces every row, and the app keeps the first ones. The row limit does not bound memory.
- Safe mode can only be set when a store is opened. Changing it opens the store again.
- The design set a 30 s timeout and safe mode on, but no row limit number. M0 chose 1,000 (issue #7).

So the row limit protects nothing, and with safe mode off nothing but the timeout and Stop bounds a statement.

The owner decided on 2026-12-11, after M0. This ADR amends ADR-0031 in part: it keeps ADR-0031's guardrails and says what each one does. ADR-0031 stays accepted.

## Decision

- **Row limit.** The app's row limit only trims what is kept and shown. It does not bound memory. The UI labels it as a display limit ("Show first N rows"), never as protection.
- **Timeout.** A statement timeout is always on, also when safe mode is off. The user can change its length but cannot remove it. The timeout and Stop are the protection.
- **Defaults.** Timeout 30 s, safe mode on, row limit 1,000.
- **Safe mode.** It can only be set when a store is opened, so turning it on or off reopens the store, and the app tells the user the snapshot was refreshed. The change is refused while a statement runs.

## Consequences

- ADR-0031's "a statement timeout, safe mode and a row limit are on by default" stands. The timeout is now also never off.
- A large result still costs memory up to the end of the statement. The timeout and Stop end it.
- An upstream request for an engine option that limits rows may be filed separately. This ADR does not record that one was filed.
- 2026-12-11, the upstream request was filed as relatedb/relate issue #1844 (an engine-level row cap for embedders). Until it exists the row limit stays a display limit.
- 2026-12-11, the schema catalog (#133) keeps the timeout on: each catalog statement runs with the caller's timeout, or 30 s when the caller has none. It runs with no row limit, because a catalog cut short would be wrong, and with the caller's safe mode, so loading it never reopens a snapshot.
- 2026-12-12, built: the app's query runner (issue #131) turns a statement with no timeout into one with the 30 s default before it runs, and its Stop cancels through the engine's cancel token, showing Stopping until the engine returns.
- 2026-12-12, the core keeps the timeout on: a zero timeout in the guardrails becomes the 30 s default in RunOptions, and is read and written as 30 s by the settings store (issue #183).
- 2026-12-12, built: the Query tab (issue #23) shows the guardrails as pills. The timeout pill offers 10 s, 30 s, 1 min and 5 min and a field, and refuses an empty or zero length, so it has no off; it is labelled `Timeout 30 s`. The row-limit pill reads `Show first 1,000 rows`, and the status line says `showing the first N of M` when rows were dropped; neither word says protect, memory or safe. The safe-mode pill calls `Session::set_safe_mode`, which opens the store again, and the tab says the snapshot was refreshed; it is refused while a statement runs. Every statement carries the session's own safe mode, so no statement reopens a store by itself. The upper bounds (1 hour, 1,000,000 rows) and the presets are as built.
- 2026-12-12, built: the Table view (issue #25) copies and exports the rows kept, not the rows the row limit dropped. Above a truncated result it says "Show first 1,000 rows · showing the first 1,000 of 52,310. Copy and export include the 1,000 rows kept, not all 52,310."; the words name a display limit, never protection.
- 2026-12-12, the row-limit pill also offers All rows (owner decision, issue #156): no rows are dropped, the pill reads 'Show all rows', and a line says memory use is then bounded only by the statement timeout. The presets and the 1,000,000 cap on typed entry stay, as the owner confirmed. The timeout is unchanged and always on (#274).
- 2026-12-12, the timeout, safe mode and row limit last chosen for a database are saved per database in settings.rl as its own small write and come back when it opens, safe mode included; the timeout still cannot be removed (owner decision, issue #156; settings schema 3).
- 2026-12-12, the owner confirmed the timeout pill's presets (10 s, 30 s, 1 min, 5 min) and its range of 1 s to 1 h with zero and empty refused, so the timeout is always on (issue #156).
- 2026-12-12, only the pill changed is saved for a database; the others follow the defaults, also when the defaults change later (owner decision, issue #156; issue #321). The timeout still cannot be removed: a saved timeout that is zero or cannot be read follows the default.
- 2026-12-12, built: the app crate cannot run a statement with no timeout. `RunOptions::unguarded()` is test-only inside the core, so the app cannot call it, and a test in the app crate (`tests/guarded_run_options.rs`) fails if its non-test code writes `timeout: None` (issue #195).
- 2026-12-12, safe mode also applies to Explain in Relate 1.6.0: an unbounded read cannot be planned under it (see ADR-0031, #218).
- 2026-12-13, the Map lens (issue #49) reads at most 5,000 places, the heaviest first, and says so whenever the cap leaves places out ("1,000 of 3,965 places, the heaviest first"); the words name a display limit, never protection. Its statements run with the default guardrails' timeout and the session's safe mode, and each ends in a `LIMIT`.
- 2026-12-13, found and fixed (issue #419): a read sent while the safe-mode pill's reopen was still queued carried the old safe mode, read before the change, and opened the store again with it right after the reopen, undoing the change; every new snapshot then started more reads, which could undo it again. A statement sent while `Session::set_safe_mode` is queued or running now runs with the session's safe mode when its turn comes, so no statement reopens a store by itself.
