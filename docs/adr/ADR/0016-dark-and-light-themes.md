---
type: ADR
id: ADR-0016
number: 16
title: "Ship dark and light themes from the first release"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 0
  - 1
IN_AREA:
  - "[[Area/theme]]"
DEPENDS_ON:
  - "[[ADR/0014-name-and-brand]]"
---
# ADR-0016: Ship dark and light themes from the first release

## Context

The recommendation was dark only at first, to halve the design work. The owner chose both from the start.

## Decision

Relatitor ships a dark and a light theme in the first release. It follows the system setting, with a manual switch (Auto, Dark, Light).

- Components use semantic role tokens only: canvas, panel, text, muted text, accent, confirmed, note, warning, danger, selection, lines, chrome. No component names a brand colour directly.
- Dark: Baltic Darkest surfaces, Light Gray text, Baltic Light accent, Forest Light for confirmed.
- Light: Light Gray and Cream surfaces, Black text, Baltic Mid accent, Forest for confirmed.

The token values are in `docs/design/tokens.md`.

## Consequences

- Every screen is checked in both themes before it is done.
- Anything drawn on a canvas, including the map, vector pictures and the graph page, reads its colours from the tokens and repaints when the theme changes.
- Measured text contrast against the canvas is 15.7 to 1 in dark and 16.2 to 1 in light.
- 2026-12-11, built in #8 (PR #109). `crates/relatitor/src/theme/` holds every token for both themes, and components read them through `cx.theme()`. `theme/token_tests.rs` resolves the reference CSS in `docs/design/tokens.md` and fails if a token name or value differs. `crates/relatitor/tests/colour_literals.rs` fails if a colour literal appears elsewhere in the app crate. The switch is on the settings page, and `--theme` pins one for a single run. Auto follows the system through gpui's window appearance observer; this is unit-tested but was not checked by switching the system appearance. The graph page takes its canvas, text, muted, selection and label fill colours from the tokens and repaints when the theme changes (#12, PR #111). NVL draws its node caption text itself, so the label inks are not used there (ADR-0017).
- 2026-12-11, #123. The colour literal test also rejects a whole short hex string such as `"#fff"` and calls to gpui's named colours (`black()`, `white()`, `red()`, `transparent_black()` and the rest) outside `src/theme/`. NVL's own caption colours were measured on every label fill: it picks near-black `#1A1B1D` or white, whichever contrasts more, and four dark slots (2, 5, 7, 8) and two light ones (slot 1, the neutral) fall below 4.5 to 1, none below 3 to 1. The table is in `docs/design/tokens.md`, "NVL caption contrast (issue #123)".
- 2026-12-12, every M1 screen was captured and looked at in both themes on macOS (issue #39): home, an open failure, Overview with the schema graph, Schema, Query with graph, table, plan and raw results, the inspector, the Style panel, exploration, the sidebar and history, the toolbar popovers, the palette, the shortcuts and the status bar notice. Switching the theme with a graph showing repaints the canvas, nodes, relationship lines and captions in place: the layout stays, so the page is not reloaded. Windows and Linux were not checked (ADR-0050).
