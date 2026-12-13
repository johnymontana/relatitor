---
type: ADR
id: ADR-0011
number: 11
title: "Native popups over the graph on macOS, in-page popups on Windows and Linux"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 0
  - 3
IN_AREA:
  - "[[Area/graph-surface]]"
DEPENDS_ON:
  - "[[ADR/0008-nvl-in-a-web-view]]"
  - "[[ADR/0010-keyboard-scoping]]"
---
# ADR-0011: Native popups over the graph on macOS, in-page popups on Windows and Linux

## Context

On Windows and Linux the graph is a child web view that draws above everything GPUI draws, so no GPUI menu, popover or tooltip can overlap it. On macOS the web view is hosted in `NativeView` and GPUI controls its position and clipping. The recommendation was in-page popups everywhere, for one implementation. The owner chose native popups where they are possible.

## Decision

Context menus, tooltips and the inline property editor over the graph are native GPUI elements on macOS and in-page elements on Windows and Linux.

## Consequences

- Each menu and the inline editor is built twice and must be kept in step.
- The prototype has not drawn a GPUI popover over the web view. A short spike must confirm that before the inline editor is built on macOS. If it fails, a new ADR supersedes this one with in-page popups everywhere.
- 2026-12-11, spike #15 (`relatitor --popup-probe`), partly confirmed on macOS. Confirmed with captures of the app window, in both themes: the shared context menu, a popover holding a text input, and a tooltip draw above the NVL page, also after resizing the window in steps and after moving it to a second display. Confirmed with mouse and key events made in the app and handed to its own window, which take AppKit's and GPUI's routing but not the window server's: each popup gets its clicks and keys and the page gets none of them, a click on the page or Escape closes the menu and the popover, a right click on the page can open the menu where it landed, and a click on a tooltip reaches the page. Not confirmed: the same with a real pointer and keyboard, a live resize by dragging the window edge, GPUI hover tooltips over the page, and displays of different scale factors. Until a person runs `relatitor --popup-probe-manual` for those, the inline editor may be started on macOS but this line is not a full confirmation.
- 2026-12-11, two findings from spike #15 for the real menus, tracked in #121. A click on the page that closes the shared context menu also reaches the page (NVL reports `canvasClick`), while the popover stops that click. The popover panel draws over its own trigger. Wrapping popups in `occlude()` changed nothing in the automated checks. The hands-on pass is #119.
- 2026-12-11, the owner decided that a click on the graph that closes a context menu only closes the menu. It does not also act on the graph. Issue #121 implements it.
- 2026-12-11, a first hands-on pass (issue #119) drove the probe window with a pointer and keys from outside the app, through the window server. Confirmed: a right click on the page opens the menu there, arrow keys and Enter pick an item, a click on an item does not reach the page, the popover's input takes typing and clicks, and a click outside the popover closes it without reaching the page. GPUI hover tooltips appear over the page and beside it, which the spike could not tell. The two faults in #121 are confirmed. Escape on the menu and the popover, and a resize by the window edge with a popup open, are still not checked by a person.
- 2026-12-11, issue #121 built the owner's decision and the popover fix, checked with events made in the app (`relatitor --popup-probe`) and in headless GPUI tests, not yet with a real pointer. A click outside a context menu closes it and stops there: GPUI's routing over a native view then keeps the press from the page, so the page gets no mousedown, `canvasClick` or `nodeClick`. The popover's panel is placed beside its trigger, below it or flipped above when there is no room below, and covers it only when it fits on neither side. In-process mouse moves over a menu item drawn over the page reach GPUI with `occlude()` off and on, so the shared menu does not use `occlude()`.
- 2026-12-12, a popover opened by a click that does not move the focus now takes the focus into its panel, so Escape closes it (#171); checked with GPUI's test platform only.
- 2026-12-12, the Cypher editor's completion list (#22) is a GPUI element that the editor's element draws in a deferred layer, placed by `place_panel` under the word being completed, or above it when there is no room below. It takes no focus and closes when the editor loses the focus. Its look was checked in both themes in the gallery, where it is drawn in place. Headless tests confirm it is drawn and closes with the focus. Not checked by eye: where it lands under the caret, the flip above near the window's bottom edge, and drawing over the graph page in the Query tab. It is drawn the same way as the popover, which the lines above confirm over the page, but a person should still check it with real keys.
- 2026-12-12, the tip over a node or relationship of the Query graph (issue #33) is a GPUI element in a deferred layer, placed where the page's `hover` message says the pointer is, offset so it is not under the pointer. It takes no focus and no clicks are meant for it. Headless tests check that the hover message sets and clears it for the Query graph only.
- 2026-12-12, the command palette (#36) is a popover whose trigger is the title-bar search field and whose panel is its result list; it keeps the focus in the field (`Popover::focus_on_open(false)`). A debug run on macOS drew it over the graph page in both themes, opened by an in-process ⌘K while the page had the keyboard. A click outside closes it, checked by headless tests; a click on the graph page with a real pointer is not yet checked.
- 2026-12-12, the menu of open databases on the header's database name (issue #166) is a popover. A debug run on macOS drew it in both themes on the Query tab with the sample graph on the page; at the default window size the two-row panel ends above the graph page, over the toolbar and the editor, so drawing over the page itself was not seen. Headless tests check the click, Escape and a click outside.
- 2026-12-12, the owner confirmed that a scroll over a list or table is never passed to the panel behind it, and that a click that closes a menu or popup is consumed everywhere, not only over the graph (issue #156).
- 2026-12-12, the owner decided that on Windows, until in-page popups exist, popups are kept off the graph and the tip over a node is not shown (#324).
- 2026-12-13, a popover whose panel took the focus gives it back on Escape or a click outside (issue #185); checked in headless GPUI tests only.
