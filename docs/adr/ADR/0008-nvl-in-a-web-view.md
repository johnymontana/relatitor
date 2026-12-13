---
type: ADR
id: ADR-0008
number: 8
title: "Draw the graph with NVL in a web view inside the GPUI window"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 0
  - 1
IN_AREA:
  - "[[Area/graph-surface]]"
DEPENDS_ON:
  - "[[ADR/0002-rust-and-gpui-one-codebase]]"
  - "[[ADR/0003-pin-the-toolchain]]"
---
# ADR-0008: Draw the graph with NVL in a web view inside the GPUI window

## Context

The brief asked for NVL for graph visualization, with editing. NVL is a browser library and GPUI is not a browser. A spike on 11 Dec 2026 put a GPUI sidebar and inspector beside an NVL graph in one native window, and it was rebuilt and re-run independently. A pass with the real pointer and keyboard confirmed click, node drag, pan, scroll-zoom, drawing a relationship, live resize and focus moving both ways. Round trips between Rust and NVL took 0.4 to 36 ms. NVL's licence allows use only with Neo4j products. Neo4j has given permission to use NVL in Relatitor.

## Decision

The graph surface is NVL running in a web view inside the GPUI window:

- macOS: a WKWebView created with wry and hosted in GPUI's `NativeView`. Validated.
- Windows: a child WebView2 positioned from GPUI layout. Designed, not yet run.
- Linux: a child WebKitGTK view (ADR-0012). Not built.
- Web: NVL as a DOM element positioned over GPUI's canvas, with the same message protocol. Not tested.

Every other lens is drawn natively.

## Consequences

- On Windows and Linux the child view draws above everything GPUI draws (ADR-0011).
- The permission covers Relatitor. The NVL bundle is fetched by npm at build time and is not committed to the repository.
- The prototype is in `spikes/nvl-gpui-desktop`.
- 2026-12-11, the macOS host moved from the spike into the app (#12, PR #111). `crates/relatitor/src/graph/host.rs` hosts a wry WKWebView in `NativeView`. The page and the NVL bundle are embedded in the binary and served over `relatitor://`; other requests are refused, and the self-test checks that no network request is made. Windows and Linux build a labelled placeholder. The Windows host is #37 (M1) and the Linux host #75 (M4).
- 2026-12-11, ADR-0050 moves the Windows graph host (#37) and the Windows half of packaging (#38) from M1 to M2. M1 is verified on macOS only.
- 2026-12-11, CI no longer installs `libgtk-3-dev` and `libwebkit2gtk-4.1-dev` on Linux, since nothing built uses them yet. The Linux host issue (#75) must add them back to the Linux step of `.github/workflows/ci.yml`.
- 2026-12-11, found on macOS (#122): while the window is fully covered by another app, GPUI stops drawing it, so the web view is not hidden when its surface leaves the tree until the window is drawn again, and the page's animation frames stall. Anything that checks the surface, such as the self-test, needs the window in front; the self-test now activates the app and takes the key window back.
- 2026-12-12, a file dropped on the web view is caught by wry's native drag and drop handler, which blocks WebKit's default and hands the paths to Rust; the page also prevents the default on dragover and drop (issue #181).
- 2026-12-12, issue #24 draws query results on the macOS host. Checked by hand on macOS in both themes: a 2,000-node, 3,998-relationship result drew on the surface, and zoom, fit, the select mode and a selection sent from Rust took effect on it afterwards. NVL draws node captions only once zoomed in far enough; at the fitted zoom of a 20-node result they are not shown.
- 2026-12-12, NVL 2.1.2 draws a node caption only when its radius times the zoom is at least about 15.6 px; the page raises the zoom after a fit to that floor for graphs of up to 100 nodes (issue #215).
- 2026-12-12, the owner decided that a fit always shows the whole graph (issue #156): the caption floor of issue #215 is removed, the page fits a new graph once its first layout settles, and captions appear when the person zooms in (#266).
- 2026-12-12, the Windows host is built (#37): a wry WebView2 built as a child window of the GPUI window (gpui 0.3.0 has no `NativeView` on Windows, but its `Window` gives wry the raw handle). It is placed on the surface's slot after each paint in physical pixels at GPUI's scale factor, and hidden when the shell draws a frame without it. The page is served from `https://relatitor.localhost/` there, where wry serves the custom scheme, and the allow-list is per platform. Built and tested in CI, never run. gpui creates its DirectComposition target with `topmost` false, so the child window should draw above GPUI content; that, DPI changes and focus are unconfirmed. Keyboard scoping and the self-test's input path are #329, popups #330.
- 2026-12-13, a fit zooms in on a small graph as far as the whole graph still fits, 24 CSS px inside the view, up to zoom 1, and never below NVL's own fit (issue #315). NVL 2.1.2 draws a node's centre at `(position - pan) * zoom / devicePixelRatio` but its radius at `size * zoom` CSS px, and its fit pads by about `2 * size * zoom * (1 + 1 / devicePixelRatio)` CSS px a side, so at a pixel ratio of 2 its fit already fills the view's short side at small zooms. Checked on macOS in both themes: the Overview schema graph of the basic fixture now fits at about 0.46 instead of 0.31 and shows its captions; 13-node Query results stayed height-bound near 0.4 with captions hidden, and the 1,000 nodes shown of the lens fixture stayed at 0.073.
