# Start words

`RELATITOR_SHELL_START` holds start words. Debug builds only. Words that put the main window into a state, for checking screens by eye without a pointer or keyboard (issues #17, #39, #244).

Separate the words with commas. They run in order. Keywords ignore case and values keep their spelling. A wait for app state times out after 30 seconds and the next step proceeds. Work such as a large backup can still be running. An explicit `wait:` pauses for up to 60 seconds.

Standard error gets `relatitor: start: window number <N>` first on macOS (for `screencapture -l`), `relatitor: start: not run: …` for each word that cannot be read, `relatitor: start: <n>/<total> <word>: done` (or `timed out`, or `skipped, <why>`) for each step, and `relatitor: start: all done`.

From the repository root, after [building the graph bundle and fixtures](../AGENTS.md#commands), try this in a POSIX shell.

```sh
RELATITOR_SECRETS=memory \
RELATITOR_SHELL_START='open:fixtures/out/basic.rl,query,run:MATCH (p:Person) RETURN p, p.name LIMIT 5;view:table,select:node:0' \
cargo run --locked -p relatitor -- --theme dark --settings-dir "$(mktemp -d)"
```

The core parses the words (`relatitor_core::shell::parse_start`) and the desktop app runs them (`crates/relatitor/src/shell/start.rs`). Opening a store, running queries, changing preferences and saving queries can all update `settings.rl`. Use a temporary settings folder and disposable database copies. A backup creates a real store. Check the panel for its final result.

Start words and their arguments, including queries, parameter values and file paths, appear on standard error. Keep credentials and private values out of them. `ask` and `ask-panel` only navigate. Start words do not supply provider credentials or submit a model request. See the [capture instructions](tour.md#how-the-captures-were-made) for examples and the distinction between start words and actions in the window.

Each word has a line below, under its area; words the text describes together share one. A new start word adds its own line.

## Route

- Any database tab's title, in any case: `overview`, `query`, `ask`, `explore`, `ontology`, `schema`, `operate`
- `fleet` returns to Fleet home. On an empty Fleet choose [**Try the 2.4 example**](tour.md#search-agent-contexts) in the window. Use the Fleet controls to select stores, search contexts, check ontology names, mark a store reviewed or compose your own graph. These steps have no start words.
- `settings`
- `ask-panel`

## Databases

- `open:<path>` opens that store read-only, shows it and waits until it has opened or failed (the rest of the word is the path, so a path with a comma cannot be given)
- `live` makes a directory store follow its writer
- `compose-demo` opens a [temporary graph with two disputes](#compose-demo)
- `database-menu` opens the menu of open databases
- `sample` puts the sample graph into the Query tab of the database showing

### Compose demo

From the repository root, [build the graph bundle](../README.md#build-and-run-from-source) first. This debug example creates [three temporary agent stores](../crates/relatitor-core/src/fleet/compose/example.rs) and opens their composition read-only. It runs without prebuilt fixtures or a provider key.

```sh
settings="$(mktemp -d)" || exit 1
RELATITOR_SECRETS=memory \
RELATITOR_SHELL_START='compose-demo' \
cargo run --locked -p relatitor -- --theme light --settings-dir "$settings"
```

Look for `relatitor: compose-demo: A planner · B researcher · C coder · opened as Composed · 3 stores` on standard error. Choose **Conflicts · 2** and press Down to move from D-17’s status to T-42’s assignee. Follow the [conflict walkthrough](tour.md#review-conflicts) to inspect each value and assignment.

To start with both assignments on the canvas, quit the app and run this in the same shell.

```sh
RELATITOR_SECRETS=memory \
RELATITOR_SHELL_START='compose-demo,query,run:MATCH (t:Task)-[r:ASSIGNED_TO]->(p:Person) RETURN t, r, p LIMIT 5;view:graph' \
cargo run --locked -p relatitor -- --theme light --settings-dir "$settings"
```

Closing the composed database drops the temporary graph and its sources. **Save as .rl…** keeps a copy of the graph with its [saved provenance](tour.md#check-field-evidence). The separate 2.4 example on empty Fleet walks through staging and discarding a clarification.

## Statements

`run:<statement>;`, `explain:<statement>;` and `profile:<statement>;` load the statement into the Query editor of the database showing and run it as Run, Explain or Profile does, under the same guardrails, timeout and safe mode, then wait for it to end; the statement runs up to the first `;` outside quotes (`'…'`, `"…"`, `` `…` ``), or to the end, so it may hold commas, and a `,` right after the `;` is skipped. The statement is used as written and joined with nothing.

- `run:<statement>;`
- `explain:<statement>;`
- `profile:<statement>;`

## Query tab

- `view:graph`
- `view:table`
- `view:plan`
- `view:raw`
- `select:node:<n>` and `select:rel:<n>`, also written `select:relationship:<n>` (the n-th node or relationship of the Query graph, from 0)
- `select:label:<Label>`
- `select:type:<TYPE>`
- `select-many:<n>` selects the first `n` nodes of the current tab’s graph (Overview, Query or Explore’s Graph lens) as a box selection does. It skips the step if the graph has fewer nodes (issue #434)
- `style` opens the style panel
- `colour-by:<Label>:<property>` colours that label of the database showing by the property, as the style panel does, once its preferences are read
- `schema-profile:<Label>:<property>` shows the Schema tab, filters it to the label and profiles that property, waits for the result above the table and prints what the profile found as `relatitor: start: schema profile found: …`
- `expand` expands the selected node and waits
- `hide:<Label>` hides a label
- `layout:force` and `layout:hierarchy` lay the graph out as the Force and Hierarchy buttons do, and `layout:rerun` as Re-run layout does (the graph is fitted again once the layout settles)
- `pin` pins the result
- `save:<name>` saves the editor's statement
- `save-field` opens the Save name field, with its Keep parameter values switch, and saves nothing
- `popover:namespace`
- `popover:timeout`
- `popover:safe-mode`
- `popover:rows`
- `safe-mode:on` and `safe-mode:off` set safe mode as its popover does, opening the store again, and wait
- `similar` runs Find similar for the node the inspector shows, once the catalog lists its vector index, with the first index and the default count, and waits for the search to end (issue #52)
- `library-copy:<name>` copies the saved statement of that name, in the database showing, to the library, once the library and the database's saved statements are read; when it is refused it is skipped and the Library section says why (issue #54)
- `library-run:<name>` runs the library query of that name on the database showing, checked with `EXPLAIN` first, waits for the check and any run to end, and prints `relatitor: start: library check: clean`, `warnings: <codes>`, `cannot check` or `failed`; a warning or cannot check leaves the card showing and runs nothing (issue #54)
- `row-menu:saved:<n>` and `row-menu:library:<n>` open the More menu of that saved or library row (from 0) in the Query sidebar of the database showing, as its More button does, once the library and the saved statements are read; nothing in it runs (issue #385)
- `zoom:<scale>` sets the zoom of the graph surface of the database showing (1 is NVL's natural size), waits for the page to report its viewport, and prints `relatitor: start: viewport: <Tab> zoom=… pan=…,…`; `viewport` prints the same for the tab whose graph the surface holds, or `none reported` (issue #165)
- `inspector-open-query` runs Open in Query for the node or relationship the inspector shows, as its button does: the Query tab shows the matching statement with the id as `$id` in the Params panel, nothing runs, and it prints `relatitor: start: open in query: <statement> ($id = <n>)` (issue #243)
- `param:<name>:<kind>:<text>` puts a row with that name, kind (a kind's title, any case: `string`, `integer`, `float`, `boolean`, `date`, `datetime`, `time`, `duration`, `null` or `json`) and text into the Params panel of the database showing, replacing a row of that name, opens the panel and prints `relatitor: start: param: $<name> = <text> (<Kind>)`; the text is the rest of the word, so it may hold `:` but not `,`; a `run:` word whose statement is already in the editor keeps the panel's rows, so `run:RETURN $p;,param:p:time:09:30+02:00,run:RETURN $p;` runs it with the value (issue #351)

## Explore

- `lens:graph`, `lens:table`, `lens:map`, `lens:time`, `lens:vectors`, `lens:reader` show the Explore tab on that lens, once the data is checked; a lens the data does not support is skipped with the reason (issue #42)
- `filter-label:<Label>` shows the Explore tab and sets the filter's label, as the label pill does, once the catalog lists it
- `filter-text:<property>:<text>` keeps the nodes whose property contains the text, for checking the chips; it needs a label first
- `show-cypher` shows the Explore tab, opens Show Cypher and prints `relatitor: start: show cypher: ` and the statement's first line with its number of parameters, or why there is none
- `lens-select:<n>` waits until the Graph or Table lens showing has read, then selects its `n`-th node, from 0 (the sample's order, or the page's row), as a click on it does (issue #337)
- `time-property:<Label>.<property>`, `time-year:<yyyy>`, `time-grain:<day|week|month|year>` and `time-select:<yyyy-mm-dd>[:<yyyy-mm-dd>]` drive the Time lens: the date property (which sets the filter's label when it differs), the year, the grain, and the day or days selected, which set the shared date filter as a click or a drag does; each waits for the data to be checked, and `time-select` and `time-year` print `relatitor: start: time: ` with the year shown, its count and the busiest day once the counts are read (issue #43)
- `map-property:<Label>.<property>` shows the Map lens on that label's point property, as its picker does, waits for the places and prints `relatitor: start: map: ` with what the lens bar says, for example `City.location: 11 places; 1 point is not on the map: it is not a WGS-84 point` (issue #49)
- `map-select:<n>` waits for the Map lens's places, selects the node of the n-th place, heaviest first from 0, as a click on its dot does, and prints `relatitor: start: map: selected ` and its caption; skipped when the Map lens is not showing
- `time-gap` waits until the Time lens has read the months of its whole range, presses the gaps callout's Show (the gap's first year at the Month grain; the shared filter is unchanged) and prints `relatitor: start: time: gap: ` and the callout's words, or `relatitor: start: time: no gap` (issue #45)
- `date-picker` shows the Explore tab, waits for the data to be checked and opens the filter bar's date popover; skipped, printing why, when the date control is disabled (issue #44)
- `date-pick:<day|week|month|range>:<yyyy-mm-dd>[:<yyyy-mm-dd>]` chooses in the date picker as the keyboard does: that mode, the cursor on the first day and Enter, and in Range mode the cursor on the second day and Enter again; it uses the Time lens's right panel when the Time lens shows, else the filter bar's popover, which it opens, and prints `relatitor: start: dates: ` with the range in words (issue #44)
- `map-tool:<select|box|circle>` waits for the Map lens's places and sets its tool, as the tool buttons do (issue #50)
- `map-box:<west>:<south>:<east>:<north>` and `map-circle:<lon>:<lat>:<metres>` wait for the Map lens's places, set a search box or circle through the same path as a finished drag (a west edge east of the east edge crosses the antimeridian), wait for the places of the new filter and print `relatitor: start: map: area: <n> places, <ms> ms`; `map-clear-area` removes the area, as Clear area does, and prints the same. The values are separated by `:`, since `,` separates the words (issue #50)
- `map-lines:<n>` waits for the Map lens's places and its Lines picker, draws lines for the n-th path the picker offers, from 0, waits for the pairs and prints `relatitor: start: map: lines: ` with the path and the pairs, for example `City -ROAD-> City: 13 pairs`, or the cap words (issue #51)
- `explore-add` waits for the data to be checked and opens the filter bar's Add popover on its menu; `explore-add:text:<property>:<text>` and `explore-add:equals:<property>:<value>` add a text or an equals condition on the filter's label through the Add control, as its Add button does (the value read as the property's kind), and print `relatitor: start: explore-add: not added: ` and why when it refuses; each needs a label first (issue #396)

## Operate

- `backup:<path>` shows the Operate tab of the database showing, backs it up to that path as the Back up and convert panel's Back up button does, waits for the copy to end and prints `relatitor: start: backup: ` and what it found (the rest of the word is the path; an existing path is refused and nothing is written)
- `serve:<bolt|http|mcp>:<port>` shows the Operate tab and turns that surface of the Serve panel on, with that port (issue #332)
- `serve-start` starts serving the database showing read-only, as the Serve panel's Start button does, waits until every port answers or it fails, and prints `relatitor: start: serve: running on 127.0.0.1:<ports>` or why not; `serve-start:read-only` is the same as `serve-start`, and `serve-start:read-write` serves read-write, the word standing in for the confirmation. It runs only with `RELATITOR_SECRETS=memory`, so a start word never touches the keychain, and it never prints the credential
- `serve-stop` stops serving the database showing, waits and prints how it ended
- `scroll:<panel>` scrolls the tab showing until the panel is in view, for capturing panels below the fold, once the panels above it have their content; on the Operate tab the panels are `serve-panel`, `backup-panel`, `sync-panel`, `import-panel`, `extensions-panel` and `limits-panel`; any other name, or a tab with no panels to scroll to, is skipped with the list (issue #392)

## Elsewhere

- `open-palette`
- `about` (Settings, at the About section)
- `shortcuts` (Settings, at the shortcuts)
- `theme:dark`, `theme:light`, `theme:auto` (this run only)
- `wait:<seconds>` (decimals allowed, up to 60)
- `palette` checks the command palette over the graph (issue #36): five seconds after it runs it gives the graph page the keyboard, sends ⌘K in-process and prints `relatitor: palette check: page had the keyboard: …; … opened the palette: …`
- `search:<text>` opens the command palette with the text, waits for its Nodes search (issue #53) and prints `relatitor: start: search: <n> hits in <m> labels`, or `relatitor: start: search: fallback, <n> hits` for a store with no fulltext index
- `search-hit:<n>` chooses the n-th node hit, from 0 in the order the palette lists them, of the last `search:`, as Enter does, waits until it shows on the Explore tab's Graph lens and prints `relatitor: start: search hit: <Label> <caption> on the Graph lens (in sample)`, or `(added)` when the sample did not hold the node and it was added (issue #420); `, focused` follows inside the brackets when the lens asked the graph surface to bring the node into view (issue #436)
