# M1 screen review (issue #39)

Captures of every M1 screen in the dark and light themes, taken on macOS on 2026-12-12 from a debug build of the pull request for issue #39, each with `--theme dark` or `--theme light`, a fresh `--settings-dir` under `/tmp`, and the screen's state set by `RELATITOR_SHELL_START` words (issue #244). Fixtures are copies of `fixtures/out` in `/tmp/relatitor-review`. Only the app's own window was captured (`screencapture -l`). The images are scaled to 1400 px wide (1200 for 06 and 07).

This branch holds only these images and this file. It is never merged.

The captures predate the merges of #248, #250, #251 and #257 (wave W7). The schema (04), pin (14) and running (20) captures were retaken after this pull request's fixes.

| file | screen | what was seen |
|---|---|---|
| 01-home-{dark,light} | Home with recents | Open… button and three recents with their paths. Contrast good in both. The header still shows a "Read-only · snapshot" pill and the database tabs with no database open (follow-up). |
| 02-open-failure-{dark,light} | Open failure | Warning icon, "Could not open damaged.rl", the engine's reason, Close. The reason for a file of junk bytes is "No Relate store was found" (upstream note). |
| 03-overview-{dark,light} | Overview with schema graph | Headline cards, the schema graph in label colours that follow the theme, catalog and indexes. Captions on the schema graph are small (#247). |
| 04-schema-{dark,light} | Schema tab | Property table with marks (icon and word). The Mandatory header was clipped; fixed here and retaken. |
| 05-query-graph-{dark,light} | Query, graph result | Canvas, nodes, relationship lines and captions follow the theme. The graph is not fitted: nodes sit past the edges (follow-up). "Search captions" is clipped and the counts are squeezed out of the tools row (follow-up). |
| 06-table-typed-{dark,light} | Table, typed fixture | Label chips with their inks, dates and zoned datetimes. The wide datetime column runs off to the right; the table scrolls. |
| 07-table-vectors-{dark,light} | Table, vectors | Vector stripes for VECTOR and LIST<FLOAT>, with the dimension. |
| 08-plan-explain-{dark,light} | Plan, Explain | Operator tree, estimates, notifications panel. The editor is scrolled to the end of the line, so the start of the statement is hidden (follow-up). |
| 09-plan-profile-{dark,light} | Plan, Profile | Rows, db hits and time per operator; the operator details are cut short in the narrow column (follow-up). |
| 10-raw-{dark,light} | Raw result | Folded JSON with syntax colours, search and Fold/Unfold/Copy. |
| 11-inspector-vector-{dark,light} | Inspector, node with vectors | Label chip, properties, vector stripes with a "Not normalized" badge (icon and words). Selection ring on the node (yellow in dark; dark ring on yellow in light, #219). |
| 12-style-panel-{dark,light} | Style panel | Open over the live graph; swatches, caption, size and colour-by choices. |
| 13-exploration-{dark,light} | Expanded node, hidden label | After `expand` the neighbours show; the City chip reads "1 · hidden". The inspector lists the relationships with label chips. |
| 14-saved-and-pin-{dark,light} | Sidebar saved query, history, pin | "People sample" saved, the history row, the pinned tab. The status line said "Nothing has run yet." after the pin; fixed here and retaken. |
| 15-namespace-popover-{dark,light} | Namespace popover with engine settings | Over the live graph; namespaces and the read-only settings list. |
| 16-palette-{dark,light} | Command palette | Over the graph, with the field focused (accent ring). Shortcut glyphs: #150. |
| 17-shortcuts-{dark,light} | Settings, shortcuts | Grouped list; group titles use the raw key context, such as "In ResultTable" (follow-up). |
| 18-settings-notice-{dark,light} | Status bar with the settings-store notice | Warning icon and words; the old file's path is long and cut at the end of the bar. |
| 19-timeout-popover-{dark,light} | Timeout popover | Presets, a field for another length; the selected preset is filled. |
| 20-stop-and-timeout-running-{dark,light} | A statement running | Stop replaces Run; the status line counts the time. The result area asked to run a statement while one ran; fixed here and retaken. |
| 20-stop-and-timeout-timeout-{dark,light} | The statement timeout notice | Clock icon and words, "Timed out" in the history. |
| 21-refused-safe-mode-{dark,light} | Safe mode refusal | Shield icon and words; the engine's text after it starts "syntax error: SafeModeViolation" (upstream note). |
| 22-refused-read-only-{dark,light} | Read-only refusal, safe mode off | Lock icon and words; the Safe mode off pill carries a warning icon and words. |
| 23-safe-mode-popover-{dark,light} | Safe mode popover | Switch with the word On, what it does, that changing it reopens the store. |
| 24-theme-switch-{before,after}-{dark,light} | Theme switch with a graph open | One run each: `theme:light` (or `theme:dark`) after the graph had settled. Canvas, nodes, relationship lines and captions repaint; every node keeps its place, so the page did not reload. |
