# NVL in a GPUI desktop window (spike)

> **Where this lives now.** This spike is kept as the record of what was checked before M0. The app's graph surface replaced it: the host, bridge, keyboard scoping and self-test are in `crates/relatitor/src/graph/`, the page is in `crates/relatitor/web/`, and the popup checks are `relatitor --popup-probe` in `crates/relatitor/src/popup_probe.rs`. Current results and what is still unchecked are in `docs/architecture.md`, "The graph surface" and "Not yet confirmed". How to run them is in `AGENTS.md`, "Commands".

NVL 2.1.2 runs in a wry 0.58.2 web view inside a GPUI 0.3.0 window, next to a GPUI sidebar. Messaging goes both ways.

- `--host native` (macOS default): the WKWebView is handed to `gpui::NativeView`.
- `--host child`: a wry child view, positioned with `set_bounds` from `canvas()` prepaint.

**Licence:** NVL's LICENSE.txt allows use only with Neo4j Aura or Neo4j's commercial products. Neo4j has given permission to use NVL in Relatitor (recorded 11 Dec 2026).

## Prerequisites
- macOS, logged in to a GUI session. The window must be visible, so the self-test cannot run headless or over SSH.
- Rust toolchain 1.100.1, selected by `rust-toolchain.toml`. gpui 0.3.0 fails to build on 1.97.
- Node and npm, needed only to build the web bundle. The built app makes no network requests.

## Build
```sh
cd web && npm ci && npm run build && cd ..   # -> web/dist/{index.html,nvl-bundle.js}, embedded via include_bytes!
cargo build
```

## Run
```sh
cargo run                      # native host (NativeView)
cargo run -- --host child      # wry child view host
cargo run -- --demo            # scripted add/fit/widen, exits after ~11 s (used for screenshots)
```

## Self-test
```sh
cargo run -- --selftest                    # exit 0 + "SELFTEST PASS"
cargo run -- --selftest --host child       # same, child host
cargo run -- --selftest --selftest-sabotage --selftest-timeout 8; echo $?   # expect "SELFTEST FAIL timeout", exit 2
```
Exit codes: 0 pass, 2 timeout, 3 JS error (including any CSP violation), 4 blank render, 5 misalignment, 6 bad ack, 7 offline check failed, 8 the real drag handler did not fire (add `--selftest-allow-drag-fallback` to accept the `setNodePositions` fallback).

What each stage checks, and what it does not:
- `rendered`: samples NVL's live canvases in `#viz` (not `getImageDataUrl`, which redraws off-screen), requires them to be CSS-visible (`checkVisibility`) and inside the viewport, and requires `elementFromPoint` at the first node to hit an NVL canvas. It cannot prove that the OS composited the web view into the window; only the screenshots in `evidence/` show that.
- `inspector updated`: printed from a paint callback inside the inspector element, so it fires only when GPUI paints the inspector with the clicked node's JSON.
- `resize ok`: the page size must match the GPUI slot, and the web view's actual NSView frame (read back from AppKit, in window coordinates) must match the slot's position and size within 2 px. Off macOS there is no frame readback yet, and the line says `view=unchecked`. The resize comes from a GPUI layout change (sidebar width), not from dragging the window edge.
- `rx nodesMoved`: synthetic DOM mouse events must reach NVL's real `DragNodeInteraction` `onDragEnd` (`path="dom-events"`). No OS-level input is used.
- `ack mode draw/select`: attaching and removing `DrawInteraction`, with state read back from the page (layout `free`, drag and box-select removed and then restored). No stroke is drawn.
- `offline ok`: the error, CSP-violation (`connect-src 'none'`) and unhandled-rejection listeners are installed by the host's initialization script, before any markup is parsed. Rust also requires that only `/index.html` and `/nvl-bundle.js` were served, with no 404s and no blocked navigations. `perfResources` is always empty in WKWebView, so it proves nothing. No run was made with the network turned off.

Commands sent before the page posts `ready` are queued in Rust. Every script is wrapped in `try/catch`, so a failure in the page is reported back to Rust as an `error` message. If the page reloads, the graph state held in the page is lost: a second `ready` only logs a warning.

## Real-input pass (11 Dec 2026, macOS, native host)
Driven with the real pointer and keyboard, window frontmost, and checked against the app's stdout.

| Check | Result |
|---|---|
| Click a node | Works. `nodeClick id=p1 synthetic=false`, inspector updates. |
| Drag a node | Works. `nodesMoved ["p3"] synthetic=false`. |
| Pan by dragging the canvas, scroll to zoom | Work. |
| GPUI sidebar buttons | Work. Add, fit, draw mode and widen are all acknowledged by the page. |
| Draw a relationship between two existing nodes | Works after a fix: `drawEnded from=p2 to=p3 node=null`. Before the fix `PanInteraction` stayed attached in draw mode, the canvas panned under the stroke, and the drop made a new node instead. `setMode` now removes pan while drawing. |
| Live resize by dragging the window corner | Works. The web view follows the edge during the drag with no gap. The graph is not refitted. |
| Focus: GPUI to page and back | Works. A click on the graph gives the page the keyboard; `window.focus` on a GPUI handle takes it back, and the page then sees no keys. A GPUI element without a focus handle (the buttons) does not take it back. |
| Plain keys while the page has focus | The page gets the key first, then GPUI key bindings also fire. Backspace in the page triggered the GPUI `DeleteSelection` binding. |
| Command shortcuts while the page has focus | GPUI bindings fire (`cmd-z`, `cmd-q`). The page's `keydown` listener saw only the Meta key, not `z` or `q`. Cmd-Q quit the app cleanly. |

The keyboard items below were followed up in the app (issue #14); results and a hands-on checklist are in `docs/architecture.md`, "Keyboard scoping".

Not checked: growing the window by its edge, whether `preventDefault` in the page stops GPUI bindings, `reserve_action`, Cmd-C/V and IME in an in-page text field, right-click, trackpad pinch, a GPUI popover over the graph, and the child host.

The page now posts every `keydown` to Rust (`rx page key ...`), and Rust prints every keystroke and action GPUI resolves (`gpui keystroke ...`, `gpui action ...`).
