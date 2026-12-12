---
type: ADR
id: ADR-0049
number: 49
title: "The shell has a status bar"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 1
  - 5
IN_AREA:
  - "[[Area/engine]]"
DEPENDS_ON:
  - "[[ADR/0005-embed-the-relate-engine]]"
  - "[[ADR/0007-actions-map-to-relate-commands]]"
  - "[[ADR/0046-cli-subprocess-for-features-with-no-crate]]"
---
# ADR-0049: The shell has a status bar

## Context

ADR-0005 says the status bar shows the engine version, and `docs/design/cli-map.md` puts the engine version and agent skill status in the status bar. No screen in the design described a status bar. M0 built a `Relate v1.6.0` pill in the title bar instead (issue #11). Issue #88 lists the items: the engine version, the upgrade check and skill status.

The owner decided on 2026-12-11, after M0, to add a status bar.

## Decision

- The shell has a thin status bar at the bottom of the window.
- It shows the engine version, the `relate` CLI version, the upgrade check and skill status (the items of issue #88).
- The engine version pill moves from the title bar to the status bar when the status bar is built.

Moving the pill is the recorder's reading of the owner's choice "add a status bar". The owner can correct it.

## Consequences

- This is what ADR-0005 and `docs/design/cli-map.md` already say.
- The status bar raises the minimum window height. The shell issue that builds it must restate the minimum window size.
- The CLI version, the upgrade check and skill status come from the `relate` CLI (ADR-0046). The engine version is `ENGINE_VERSION`, fixed when the app is built.
- 2026-12-11, built (issue #134): the status bar is 24 high along the bottom of the window in every scope, the engine version pill moved there from the title bar, and other issues add items through an API in `crates/relatitor/src/shell/status_bar.rs`. The minimum window size is restated as 968 × 584 (560 plus the bar).
- 2026-12-12, the settings store's notice shows on the left of the status bar with a warning icon and words (#164).
- 2026-12-12, the owner confirmed that the engine version shows in the status bar only, not also in the title bar (issue #156).
