---
type: ADR
id: ADR-0050
number: 50
title: "M1 is verified on macOS, the action registry and settings store come first, and the input pass comes before popup work"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 1
  - 2
IN_AREA:
  - "[[Area/planning]]"
DEPENDS_ON:
  - "[[ADR/0042-build-order]]"
  - "[[ADR/0007-actions-map-to-relate-commands]]"
  - "[[ADR/0008-nvl-in-a-web-view]]"
  - "[[ADR/0011-popups-over-the-graph]]"
  - "[[ADR/0051-settings-in-a-relate-store]]"
---
# ADR-0050: M1 is verified on macOS, the action registry and settings store come first, and the input pass comes before popup work

## Context

ADR-0042 puts "graph surface on macOS and a first Windows build" in phase 1, which is milestone M1. After M0 only macOS hosts the graph surface; Windows and Linux build a labelled placeholder and have never been run (ADR-0008). M1 also starts many screens at once, each with actions that must map to Relate (ADR-0007), and some of them put popups over the graph or edit inside the page, which the hands-on input pass (issue #119) has not yet checked with real input (ADR-0011).

ADR-0042 says that moving an item between phases needs a new ADR. This is that ADR. It moves one item and leaves the rest of ADR-0042 as it is, so it amends ADR-0042 in part and ADR-0042 stays accepted.

The owner decided on 2026-12-11, after M0.

## Decision

- **Platforms.** M1 is verified on macOS only. Windows and Linux keep building the labelled placeholder in CI. The Windows graph host (issue #37) and the Windows half of packaging (issue #38) move to M2, which is phase 2.
- **Action registry.** The action registry lands at the start of M1 as a skeleton (issue #127). Each M1 issue registers its actions, and adds its rows to `docs/design/cli-map.md`, as it ships (ADR-0007). The command palette UI (issue #36) comes later in M1.
- **Settings store first.** The settings store (ADR-0051) is built at the start of M1, before the issues that add query history, saved queries and graph styles, so that they are written once against it.
- **Input pass first.** The hands-on input pass (issue #119) runs before work that builds on popups over the graph or on editing inside the page.

## Consequences

- ADR-0042's phase 1 no longer holds a first Windows build. It is in phase 2 with M2.
- M1 issues are checked on macOS. CI still builds and tests every platform.
- No M1 action ships without its registry entry and its `cli-map.md` row.
- 2026-12-11, issue #127 built the registry skeleton in `crates/relatitor/src/shell/registry.rs`. The shell's fifteen tab, scope and panel actions are registered there, and the shell's key bindings are built from it. Registration rejects a plain-key shortcut with no key context and a duplicate shortcut in one context, and a test fails when a registered action has no row in `docs/design/cli-map.md`. The shell's actions change only the view, so they are listed in a new app-only table at the end of that file. Quit is not registered yet.
- 2026-12-12, the owner confirmed that actions that only change the view are rows of the app-only table in `docs/design/cli-map.md`, and that the palette lists an action that cannot run from the focus greyed, with "Not available here" (issue #156).
- 2026-12-12, the owner decided for M2 (#324) that M2 builds only the Windows graph host (#37), so that the app builds with a child WebView2 host in CI, and that no person verifies Windows in M2. Keyboard scoping, popup placement, the Windows package (#135) and a Windows hands-on pass move to a `Windows` milestone, which starts when a Windows machine is available.
