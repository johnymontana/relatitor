# Architecture

A Rust workspace with the interface in GPUI and everything else in a core crate that has no UI dependency. The core talks to Relate in process. Decisions are in `docs/adr/`. This page shows how they fit together.

The "Scopes" and "Layers" tables describe the whole design. "What exists" below says which parts are built, area by area.

## What exists

### Workspace and CI

| Part | Where | State |
|---|---|---|
| Workspace, CI and fixtures | `Cargo.toml`, `.github/workflows/ci.yml`, `fixtures/`, `scripts/build-fixtures.sh` | Two crates, the app and the core (ADR-0004). CI runs format, clippy, build and tests on macOS, Windows and Linux, with the fixtures built by the embedded engine and required (`fixtures/README.md`) |
| Packaging | `scripts/package-macos.sh`, `packaging/macos/`, `relatitor/examples/app_icon.rs`, `.github/workflows/release.yml`; `relatitor/src/shell/about.rs` | The macOS app bundle (issue #38): the release binary, an icon rendered at build time from `assets/brand/relate-app-icon.svg` (only scaled, ADR-0044), and an Info.plist from a template; signed with a Developer ID and notarised when the owner's secrets are present, signed ad-hoc otherwise; zipped. The release workflow uploads the zip as an artifact on a `v*` tag, by hand, and on pull requests that change the packaging; it publishes no release. The About section at the end of Settings (and the app menu's About Relatitor) shows the app, engine and NVL versions and the credits; `build.rs` reads the NVL version from `web/package.json`. See `docs/release.md` |
| Debug modes | `relatitor/src/gallery.rs`, `graph/selftest.rs`, `graph/probe.rs`, `popup_probe.rs` | The gallery, the graph self-test, the key probe and the popup probe. Commands are in `AGENTS.md` |

### Core

| Part | Where | State |
|---|---|---|
| Engine | `relatitor-core/src/engine.rs`, `engine/` | The `Engine` and `EngineSession` traits, `RelateEngine` embedding Relate 1.6.0, and `engine::convert` from engine results to the app's |
| Sessions | `relatitor-core/src/session.rs`, `session/` | Open a store read-only (snapshot or live), run and explain parameterized statements on a session thread, with timeout, row limit, safe mode, namespace and cancel. Options built from the guardrails always carry a timeout: a zero becomes the 30 s default (`session::DEFAULT_TIMEOUT`). The app crate cannot build options with no timeout: `RunOptions::unguarded` is test-only in the core, and the app's `tests/guarded_run_options.rs` fails on `unguarded(` or `timeout: None` in its non-test sources (issue #195). Writer sessions are refused until edit mode |
| Results | `relatitor-core/src/result.rs`, `result/` | Typed values, result sets, plans and notifications, with no engine types |
| Typed values | `relatitor-core/src/result/display.rs`, `geo.rs`, `vectors.rs`; `relatitor/src/ui/value_view.rs`, `ui/value_view/` | Values drawn by type in a compact (table cell) and an expanded (inspector) variant: readable dates with the exact value on hover, durations in words, folded text, links that open only after a click and a first-time confirmation, collections with a count, and a locator dot on a 2-degree land mask for geographic points. Shown in the gallery's `values` section. Vectors (`VECTOR`, and a `LIST` of at least eight floats) are drawn as pictures: a stripe, a quilt on click, a profile, a type line and health badges, from numbers in `relatitor-core/src/vectors.rs` (`ui/value_view/vector/`; the gallery's `vectors` section) |
| Catalog | `relatitor-core/src/catalog.rs`, `catalog/`; `cypher/quote.rs` | The schema catalog (issue #133): labels and relationship types with counts and properties, indexes by kind, constraints, and the totals, sorted by name. `Catalog::load` runs `db.labels()`, `db.relationshipTypes()`, `db.schema.nodeTypeProperties()`, `db.schema.relTypeProperties()`, `SHOW INDEXES`, `SHOW CONSTRAINTS` and one `count` per label and type in one job on the session thread, under the caller's safe mode, with no row limit and a timeout always (30 s when the caller has none). A cancel or a failure gives no catalog. `Catalog::cold` reads `Engine::describe_catalog` without opening the store: totals, indexes and constraints for a Parquet store, unknown counts for JSON and Markdown codec stores (ADR-0037). Label and type names go into statements only through `cypher::quote_name`. The built-in lookup indexes are left out, as `relate info` leaves them out. `db.stats.retrieve('GRAPH COUNTS')` has no counts in Relate 1.6.0, so it is not used. For the Overview (issue #18): `CatalogState` (not read, cold, loaded, failed with the cold catalog kept), held per open database in the workspace (`OpenDatabase::catalog`), where other tabs read it; `headline` (the counts, with labels and types unknown until loaded, and indexes and constraints unknown for a cold read with no counts), `size_on_disk` (file metadata only, never opens the store) and `indexes_by_kind`; `catalog_findings`, pure and catalog-level: an index or constraint on a label with no data, and a label at or above 10,000 nodes (`UNINDEXED_LABEL_NODES`, provisional) with no index; and `vector_dimensions`, one job that reads each vector index's declared dimension from `SHOW INDEXES YIELD name, type, options` and samples the sizes stored under it, for the vector dimension finding. Each finding carries an evidence statement that passes safe mode, names quoted, values as parameters |
| Shell state | `relatitor-core/src/shell.rs`, `shell/` | The route (scope, tab, selection, panels), the workspace of open databases (`shell/workspace.rs`) and the layout (window placement, panel widths), with no UI. Each open database has an id, its state (opening, open, failed with the `SessionError`, closing), its session, mode, tab, selection, a result slot and a graph model for each graph tab (Overview, Query). The selection can be several elements (`shell/selection.rs`, `SelectedElements`: ordered, each once); `selection()` is its first, and `selected_from_page` turns a selection on the graph page into elements, a label or a relationship type on the Overview's schema graph. The route's tab, selection and mode are those of the database showing. Opening is split so the session opens off the UI thread (`begin_open`, `open_session`, `finish_open`); `close` drops the session before it returns, and `begin_close` and `finish_close` let the app drop it off the UI thread. A store already open is shown, not opened again; a database that failed to open is opened again in place, under the same id, when its path is opened again. `shell/palette.rs` ranks the command palette's candidates (issue #36). `shell/start.rs` reads the words of the debug start variable, `RELATITOR_SHELL_START`, into `StartWord`s (`parse_start`, issue #244): a statement word keeps its statement verbatim, up to the first `;` outside quotes, and a word that cannot be read is returned as a `StartError` |

### Shell

| Part | Where | State |
|---|---|---|
| Theme, fonts, icons | `relatitor/src/theme/`, `typography.rs`, `icons.rs`, `assets.rs` | Dark and light role tokens, following the system or pinned. Fonts and icons embedded in the binary |
| Components | `relatitor/src/ui/` | Buttons, pills, tab bars, text input, search field, switch, segmented control, rows, popover, context menu, tooltip, split panel, progress, empty state, virtualized list and table |
| Shell | `relatitor/src/shell/`, `window.rs` | The main window: title bar, rail, database header, tabs and panels. Each tab's content is drawn by its own module in `shell/tabs/`; Overview, Query and Schema are built, Operate is partly built (the Operate tab row, below), the Explore tab has its frame (the Explore tab row, below), and each tab not built yet (Ask, Ontology) is an empty state naming its milestone. The shell holds several open databases and shows one: `Shell::open_database` opens a store read-only off the UI thread, and while a database opens, fails or closes that state is drawn in place of its tab. The database name in the header opens the menu of open databases (`shell/database_menu.rs`, issue #166): a row shows that database through `Shell::activate_database`, and its close button closes it through `Shell::close_database`. Each open database gets one graph surface on first need (`shell/surfaces.rs`, ADR-0047), shown in Overview or Query when that tab's model has nodes, reloaded from the model when the tab changes, kept when another database shows and dropped on close. Stores open by the open dialog, a drop on the window, a command-line path and the recents (`shell/open.rs`, issue #17): `Shell::open_paths` turns away paths that are neither a folder nor a `.rl` file (`relatitor_core::shell::store_candidates`) with a status bar message, makes the rest absolute and opens each; a store that opens goes to the front of the recents in the settings store, and `Shell::load_recents` drops recents whose path is gone, checking only that the path exists. With nothing open, the database scope and fleet home show a simple home screen (`shell/home.rs`) with the Open… button and the recents. A failure is drawn from the typed `SessionError` (`tabs::failure_view`): a lock names the path and offers Retry, a newer format names both versions. The mode pill of a directory store switches it between a snapshot and following live (`Shell::toggle_live`): the new session opens off the UI thread and takes the old one's place (`Workspace::swap_session`), and the old one is dropped off the UI thread. A debug build can also put the window into a state from `RELATITOR_SHELL_START` (`shell/start.rs`, issue #244): it runs the words the core reads in order, each waiting for what it needs, and a statement goes through the Query tab's own Run, Explain or Profile. The action registry (`shell/registry.rs`) lists every action with its id, title, shortcuts, where it is enabled and what it maps to in Relate, and the shell's key bindings are built from it. The command palette (`shell/palette/`, issue #36) lists the registry's actions enabled on the route with the open databases, the recents and the active database's labels and saved queries, ranked by `relatitor_core::shell::palette::rank`; it is a popover under the title-bar search field, notes the focus and the actions available from it before it opens, and puts the focus back before it dispatches what was picked. The shell's root also handles Run, the Overview's Reload and Operate's Back up and convert and Serve, so they work from the palette wherever the focus was. The keyboard shortcuts section of Settings (`shell/shortcuts.rs`) is drawn from the registry. The engine version is a pill on the status bar along the bottom (`shell/status_bar.rs`, ADR-0049), where other issues add items through `Shell::update_status_bar`; an item's click runs a registered action |

### Query

| Part | Where | State |
|---|---|---|
| Query tab | `relatitor-core/src/query.rs`, `query/`; `relatitor/src/shell/tabs/query/` | Issue #23. The core's `query` module holds what the tab sends and keeps: `QueryRequest` (statement, `Params`, Run, Explain or Profile, `RunOptions`), `QueryResult` and `QueryFailure` (stored as the workspace's `ResultSlot`), `QueryGuardrails` (a timeout that is always set, a row limit that is a display limit, the namespace; `parse_timeout`, `parse_row_limit`, presets and labels), the Params rows read into typed values (`parameter_names` from the tokenizer, `parse_param`, `params_from_rows`), `check` for a `$name` with no value, `start`, which sends the request to a session (Profile puts `PROFILE` in front, the one change made to a statement's text), and the status line's words (`ResultSummary`, `status_line`, `truncation_note`). The app's tab (`tabs/query/`) is one `QueryTab` per open database: `toolbar.rs` (Run, which becomes Stop, Explain, Profile, Params, and the timeout, safe-mode, row-limit and namespace pills with their popovers), `params.rs`, `messages.rs` (notices from typed errors, never from engine text), `status_line.rs`, `actions.rs` (`query.explain`, `query.profile`, `query.stop`). Safe mode is the session's: the pill calls `Session::set_safe_mode`, which opens the store again and refreshes the snapshot, refused while a statement runs. The history and pins are built in `history/` (#29, its own row); `Shell::open_in_query` loads a statement and its parameters without running it, for the history and the SHOW actions. The result views are built in `views/` (`views/mod.rs` dispatches; each view has its own row: Graph result, Table result, Plan view, Raw view), completion in `editor.rs` and `editor/` (its own row, Completion) and the namespace pill in `namespace/` (its own row, Namespaces and SHOW). Headless tests in `tabs/query/tests.rs` on a copy of the `basic` fixture |
| Query runner | `relatitor/src/query_runner.rs` | A GPUI entity that takes a session's `Pending` statement and polls it with a GPUI timer, so the UI thread never waits on the engine. States: idle, running and stopping (with elapsed time), finished, failed, cancelled, timed out. One statement per runner: a second start while it runs is refused as busy; runners that share a session are queued by the session. Stop cancels through the statement's token; dropping the runner, or closing the database, cancels too. `run_statement` and `run_query` always set a timeout, 30 s when none is given (ADR-0048). No UI of its own: the Query tab (`run_query`, which sends a `relatitor_core::query::QueryRequest`) and the Overview catalog use it. Headless tests |
| Cypher editor | `relatitor-core/src/cypher.rs`, `cypher/`; `relatitor/src/ui/code_editor.rs`, `ui/code_editor/` | A GPUI multi-line editor (issue #21): highlighting from a display-only tokenizer in the core, line numbers, bracket matching, auto-indent, comment toggling, find, undo and redo (1,000 edits, typing coalesced), copy and paste, and the engine's syntax error underlined at its position. Long lines scroll sideways with the gutter fixed; the caret stays in view, and a mainly sideways wheel or trackpad scroll moves the text without moving a scroller around the editor (issue #170). Its keys are in its own key context; Tab indents, and Escape then Tab moves on. Run (Cmd-Enter) is the registry action `query.run`, which only emits an event; the Query tab runs the statement. Shown in the gallery's `editor` section, where Explain runs on a store in memory, and mounted in the Query tab (issue #23) |
| Completion | `relatitor-core/src/cypher/complete.rs`; `relatitor/src/ui/code_editor/complete.rs`; `relatitor/src/shell/tabs/query/editor.rs` | Issue #22. The core reads the context at the cursor with the display tokenizer (`context_at`: label, relationship type, property of a variable, parameter, procedure after `CALL`, or keywords and functions), finds the labels and types a variable is bound to (`bound_labels`), and lists the items for the word being typed (`complete`) from a `CompletionSource`: the catalog's labels, types and properties, the engine's functions and procedures (`load_routines`, one job running `SHOW FUNCTIONS` and `SHOW PROCEDURES` with the session's safe mode and a timeout), and the parameter names. Names that need it are quoted with `quote_name`. The editor keeps the list: it opens on typing only (after `:`, `.`, `$`, two letters, or Ctrl-Space, and Option-Escape on macOS, both registered as `editor.show_completions`), adds `completing` to its key context so Up, Down, Tab, Enter and Escape act on the list, and draws it from its element as a deferred layer placed by `ui::popover::place_panel`. It never takes the focus and never reads the shell: each Query tab loads the routines once, and before each frame `editor::sync` builds the source from the workspace's catalog and pushes it into the editor when its fingerprint changed |
| Query history and pins | `relatitor-core/src/query/history.rs`; `relatitor/src/shell/tabs/query/history/` | Issue #29. The core turns a statement that ended into a `HistoryEntry` (`entry_for`: start, duration, kept rows, outcome from the typed error; parameter names always, values only with the app setting `history_stores_values`, off by default, and a text value taken out of a failure's message when values are not kept), and gives the search (`matches`, `filter`), the row words (`entry_words`, `when_text`, `first_line`), `params_of`, `merge_loaded` and `store_identity` (the canonical path; `store_identity_with` adds an id when a store reports one, which then becomes the key, and data saved under the path alone is still found as a fallback; Relate 1.6.0 reports none, issue #224). `MAX_PINS` is 5 (provisional). The settings store keeps the history per database, capped at 500, and `SettingsStore::clear_history` queues its removal. The app keeps a `HistoryState` in each `QueryTab`: `history::load` reads the saved history off the UI thread when the tab is made, `history::record` adds each statement that ends, newest first. The sidebar section (`sidebar.rs`) has search, a two-step Clear and a virtual list; a click loads the statement and its kept values into the editor and runs nothing (`Shell::open_in_query`). Pins (`pins.rs`) move the current rows out of the result slot (`OpenDatabase::take_result`) into an `Arc<ResultSet>` and a table entity; pinned tabs sit beside the result tabs, a new statement leaves them alone, and closing one drops both. The pin's table is the Table view's `ResultTable` (#25). Settings has the switch "Keep parameter values in history". Actions `query.pin_result` and `history.clear`. Headless tests in `history/tests.rs` on a store the embedded engine writes in a temporary folder |
| Query sidebar | `relatitor-core/src/query/sample.rs`, `relatitor-core/src/query/saved.rs`; `relatitor/src/shell/tabs/query/sidebar/` | Issue #34. The core writes the bounded sample statements (`label_sample`, `relationship_type_sample`, `SAMPLE_LIMIT` 25, provisional; names through `cypher::quote_name`) and the text inserted at the cursor (`label_insert_text`, `relationship_type_insert_text`, `property_insert_text`, by the completion rule `cypher::written_name`). `query::saved` holds the rules of saved statements: `check_name` (trimmed, at most 80 characters, unique case ignored), `save`, `rename`, `delete`, `find`, `default_name`, and `new_saved_query`, `params_of`, `param_rows_of` and `saved_parameters` between `Params` and what is kept in `DatabasePreferences::saved_queries`: the typed `SavedParameter`s, or only the parameter names when the Keep parameter values switch was off (issue #273). The app keeps a `SidebarState` in each `QueryTab` (open labels and types, the name field and its Keep parameter values switch, which opens as it was at the last completed save, kept app-wide as `AppSettings::saved_query_keeps_values` (on when absent, issue #322), the delete confirmation). `sidebar::prepare` starts the catalog loading when the Query tab shows (`tabs::ensure_catalog`). `catalog.rs` draws labels (with their slot's dot) and types from `CatalogState`, with the counts the Overview's rows are given; `saved.rs` draws the saved statements. `Shell::run_label_sample` and `Shell::run_type_sample` load and run a sample (`open_in_query`, then `run_query`); Option-click calls `Shell::insert_in_editor`; `Shell::open_saved_query` loads a saved statement by name, through `Shell::open_in_query_rows`, so one kept without values lists its names empty. Saves go through `Shell::change_preferences`. Action `saved_query.save`. Headless tests in `sidebar/tests.rs` on a store the embedded engine writes in a temporary folder; `relatitor-core/tests/query_sidebar.rs` runs the samples under safe mode |
| Query library | `relatitor-core/src/query/library.rs`; `relatitor/src/shell/tabs/query/sidebar/library.rs` | Issue #54. Saved queries kept for every database. The core holds the rules: `copy_to_library`, `move_to_library`, `copy_to_database` and `move_to_database` (a name the other list has is refused, `TransferError`); the check, `check_request` (an `EXPLAIN` under the tab's run options) and `check_outcome` (`CheckOutcome`: clean, warnings, cannot check under safe mode, failed); `export_json` (`relatitor-query-library`, version 1) and `export_cypher`; and `import_json`, which reads untrusted bytes: at most `MAX_IMPORT_BYTES` (1 MiB), `MAX_LIBRARY_QUERIES` (500), bounded statements, descriptions, parameters and value depth (provisional), each query checked by the saved-name rules, names that clash renamed ` (2)`, and an `ImportReport` in words; nothing is run. The settings store keeps it as `LibraryQuery` nodes (`load_library`, `save_library`, saved whole, the last save wins). The app keeps one `LibraryState` in the shell, read off the UI thread when a Query tab first shows; `Shell::run_library_query` loads the query and runs the check on a `QueryRunner` of its own, and `on_library_check_done` runs a clean one through `run_query`, or shows the card. Actions `library.run`, `library.import`, `library.export`, `library.export_cypher`, `library.copy_to_database`, `saved_query.copy_to_library`, `saved_query.move_to_library`. Unit tests in `query/library/tests.rs`; `relatitor-core/tests/library.rs` checks the outcomes on copies of the `basic` and `typed` fixtures; headless app tests in `sidebar/library_tests.rs` |
| Namespaces and SHOW | `relatitor-core/src/query/show.rs`; `relatitor/src/shell/tabs/query/namespace/` | Issue #35. The core's `query::show` holds the `SHOW` statements as constants (`ShowCommand`), reads `SHOW DATABASES` into `NamespaceEntry` rows and `SHOW SETTINGS` into `EngineSetting` rows by column name, marks a preview feature that is on (`relate.preview.*` with the value `true`), filters settings for the search (`filter_settings`), and works out the namespace pill's list (`namespace_choices`: the namespaces the store reported, or every one in `Namespace::ALL` before then). `show::load` runs both statements in one job on the session thread, with a timeout always, the caller's safe mode, no row limit and the data namespace. The app's `NamespaceState`, one per Query tab, starts that load when the tab is made; the namespace popover draws the list and the settings viewer (`settings_viewer.rs`). The actions `show.databases`, `show.indexes`, `show.constraints`, `show.functions` and `show.procedures` load their statement with `Shell::open_in_query` and run it; `show.settings` opens the popover. `tests/show.rs` pins what Relate 1.6.0 returns for each command, with and without the ontology preview |
| Table result | `relatitor-core/src/result/table.rs`; `relatitor/src/shell/tabs/query/views/table/`, `ui/virtual_table.rs` | The Query tab's Table view (issue #25). The core sorts a column on the client (a total order: numbers together and exactly, null last), gives a cell's text as `relate query --csv` writes it, writes rows as TSV, CSV and typed JSON with `\n` line ends, says what copy and export cover when the row limit cut the result, estimates column widths and gives node chips the graph's label slots: the database's saved slots once its preferences are loaded (`ResultTable::set_slots`, issue #30), the slots by count in the result before. `ResultTable`, a GPUI entity made when a result with rows arrives, owns the scroll position, sort, widths, selection and expanded cells, and reads nothing from the shell while drawing, so a pinned result can own one. Headers show the name and the engine's type, sort on click and resize by their right edge; nodes and relationships draw chips whose click sets `db.selection()`; Cmd-C copies, and Export CSV and Export JSON write the kept rows off the UI thread |
| Graph result | `relatitor-core/src/graph/result_view.rs`; `relatitor/src/shell/tabs/query/views/graph/` | The Query tab's Graph view (issue #24). The core turns a result into the Query graph model: once the database's preferences are loaded, labels take their saved colour slots and the saved graph style is applied ("Graph styling", below); before that, labels take colour slots by node count in the result. Each label takes its own caption property (name-like keys first), cut to 24 characters on the node and kept whole for the search; it also gives the legend, the label, type and search selections, and `mirror`, which keeps the graph in step with `db.selection()`. The app sets the model when a statement ends (a result with the same elements keeps the model, so the viewport and moved nodes stay; a result with no nodes, or an Explain, empties it; a failure leaves it), draws a tools row (zoom in and out, fit, pan or select, search by caption with a count), a legend (chips per label with counts, or the groups or amounts of a label coloured by a property), and the database's graph surface. Before each frame `prepare` sends the page the selection another view or the legend set. Exploring (issue #33): `relatitor-core/src/graph/explore.rs` works out the graph in view from the last result's elements and an `Exploration` (added, removed, hidden labels, pins), and the smallest change that takes the model and the page there (`changes`), so nodes keep their places; it also gives the expand warning above 1,000 nodes, the count words and the hover tip's words. `inspect/expand.rs` reads a node's neighbours, capped at 100, as constants with parameters. The app's `views/graph/explore.rs` keeps the exploration in the Graph view, runs expansions on their own `QueryRunner` with the Query tab's timeout and safe mode, draws the notice strip and the hover tip, and sets the Query graph's layout, which the surface resets when another tab takes it. Registers `graph.zoom_in`, `graph.zoom_out`, `graph.fit`, `graph.toggle_select`, `graph.style`, `graph.expand`, `graph.remove_from_view`, `graph.reset_view`, `graph.layout_force`, `graph.layout_hierarchy` and `graph.relayout` |
| Graph styling | `relatitor-core/src/graph/style.rs`; `relatitor/src/shell/style.rs`, `relatitor/src/shell/tabs/query/views/graph/style_panel.rs` | Label colours and graph style per database (issue #30, ADR-0017, ADR-0031). The core assigns colour slots from the catalog (`assign_label_colours`: a saved slot never moves; labels without one take the free slots by node count, then name; after eight, the neutral), gives a node's slot from the saved colours (`label_slot`, for the sidebar and the schema graph too), and draws a result with the saved style: caption property per label and type, node size fixed or by a number (area grows with the value), relationship width fixed or by a number, and colour by a property for one label at a time (five groups plus Other for text, four steps of the amounts scale for numbers; the other labels keep their slots, and the groups take first the slots no other label in view uses, then the least used, `group_slots`, issue #279), with its `Legend`, which then has two parts: the groups or steps, and the other labels' chips. The app keeps the preferences in the workspace (`PreferencesState`), reads them off the UI thread from the settings store when a database shows, assigns new labels their slots once the catalog has loaded, saves the whole preferences after each change, and restyles the Query graph in place and the table's chips. The Style button opens the style panel |
| Plan view | `relatitor-core/src/result/plan.rs`, `result/notification.rs`; `relatitor/src/shell/tabs/query/views/plan/` | Issue #27. In the core: `Plan::rows` gives the operator tree as `PlanRow`s (parent before children, with depth) and their words (`est. 1,200`, `rows 980 · db hits 2,410 · 0.053 ms`; an operator's time comes from Profile); `Notification::remedy_statement` says whether a remedy is a statement, read with the highlighting tokenizer; `QueryOutput::notifications`. In the app: `mod.rs` (layout, `PlanView` with the highlighted operator, `Shell::highlight_plan_operator`, `Shell::copy_remedy_to_editor`), `tree.rs` (operator rows, warning marks) and `notifications.rs` (cards, Copy to editor and Copy). Nothing in the view runs a statement. Headless tests in `views/plan/tests.rs` on a copy of the `basic` fixture; the core's `query/explain_tests.rs` checks that Explain writes nothing, through a writer and a read-only session |
| Raw view | `relatitor-core/src/query/raw.rs`; `relatitor/src/shell/tabs/query/views/raw/` | The Raw result view (issue #28). The core's `query::raw::envelope` is the JSON of a result: `ResultSet::to_json` for rows (columns and their types, rows, truncation, timings, plan, notifications), and the plan, notifications and query kind for an Explain. `JsonDoc` indexes that JSON into lines in one pass without formatting any text; `line` formats one visible line when it is drawn (a value longer than 2,000 characters is cut there, never in a copy), folding keeps the outermost folded ranges sorted so mapping a visible line to a source line is a binary search, `find` matches keys and values ignoring case, `reveal` unfolds what hides a match, and `to_pretty_string` is the whole text, only for Copy all. The app indexes a new result on a background thread, then draws it in a fixed-height virtual list in the mono face: a chevron folds an object or array, and a bar holds the search field with `3 of 17`, previous and next, Fold all, Unfold all and Copy all (which says so on the status bar). Matches use the selection wash. Headless tests on a copy of the `basic` fixture |

### Overview and Schema

| Part | Where | State |
|---|---|---|
| Overview tab | `relatitor/src/shell/tabs/overview/` | The Overview of each open database (issue #18), kept in `OverviewTabs` by database and dropped when it closes. When it first shows, the cold read (`Catalog::cold`, `size_on_disk`) runs on a background task and `Catalog::load` on a `QueryRunner`, with the default guardrails' 30 s timeout and the session's own safe mode, so loading never reopens a snapshot. It shows "Counting…" with Stop; Stop or a timeout keeps the cold numbers with a notice saying why. Then the vector check runs on a second runner, and the schema's patterns (`db.schema.visualization()`) on a third. Headline tiles (unknown counts muted, with a tooltip), labels and relationship types with counts in virtual lists, indexes by kind, constraints, findings with "Open in Query" (Open in Query loads the evidence statement and its parameters into the Query tab without running it, through `Shell::open_in_query`), and the schema graph (issue #19, the next row). The action `overview.reload` reads it all again. The Overview is kept for one load of the store: its key is the session's snapshot time (`Session::snapshot_time`), so a safe-mode reopen and a switch between snapshot and live, which both load the store again, make it load again too. `ensure_catalog` starts the same load from any tab, for tabs that need the catalog while the Overview does not show (issue #197) |
| Schema graph | `relatitor-core/src/catalog/schema_graph.rs`, `relatitor-core/src/graph/schema_view.rs`, `relatitor/src/shell/tabs/overview/schema_graph.rs` | The Overview's graph of the schema (issue #19). `catalog::load_schema_patterns` runs `CALL db.schema.visualization()` with the catalog's options and turns Relate's virtual nodes and relationships into `(from label, type, to label)` patterns; no label name goes into the statement. `graph::schema_view::schema_model` builds the graph model from the loaded catalog and the patterns: one node per label (id `label:<name>`, the label as its only label and caption, size on a log scale of its node count between `DEFAULT_NODE_SIZE` and `MAX_SCHEMA_NODE_SIZE`, colour the label's saved slot through `graph::style::label_slot`, the slot the Query graph and the chips take, neutral without one) and one relationship per pattern, a loop when a type joins a label to itself. The app builds it when the catalog or the patterns change and puts it in the workspace as the Overview's graph, which the database's one surface draws (ADR-0047); when only the label colours (`OpenDatabase::label_colours`) change, it restyles the graph in place, so the viewport and moved nodes stay. A click on a schema node selects its label, and on an arrow its relationship type (`shell::selected_from_page`), so the inspector shows the label's or type's count, properties with types, indexes and constraints; the inspector's selection is mirrored back on the graph as on the Query graph (`result_view::mirror_all`). The graph tools show above it. The slot says "Counting…", "No labels yet" or why the patterns could not be read when there is no graph |
| Schema tab | `relatitor-core/src/catalog/profile.rs`; `relatitor/src/shell/tabs/schema/` | Issue #20. In the core, `catalog::property_rows` turns a loaded catalog into one row per property of each label and relationship type, with its types, whether it is mandatory and its marks (indexed and constrained from the catalog's indexes and constraints, mixed types when the types differ once `NOT NULL` is set aside); `filter_rows` filters by owner and searches by property name. `catalog::profile` runs a property's profile in one job on the session thread: every statement starts from at most `PROFILE_SAMPLE` (10,000) nodes or relationships, bounds its own rows (`DISTINCT_CAP` 1,000, `TEXT_SAMPLE` 200, `PROFILE_VECTOR_SAMPLE` 100; provisional), passes safe mode and carries a timeout (`RunOptions::as_background`), and the job checks the cancel token between statements. The label or type name goes in through `quote_name`, the property name as `$property`. It reads the share that has the property, the distinct count, the range of numbers or one temporal type, the length range of strings, whether the sampled strings read as dates (`reads_as_date`), and the dimension and sparsity of vectors. The app's tab is one `SchemaTab` per open database in `SchemaTabs`, dropped on close. When it shows it asks the Overview for the catalog (`ensure_catalog`), shows "Counting…" until it has loaded or why it failed, and rebuilds its rows when the catalog or the snapshot changes. The table is a `VirtualTable` (`table.rs`) with a Profile button per row, Stop while it runs, and the result in words; a second profile while one runs is refused with the busy words. The owner filter is a popover list; the search is a search field. Profiles run on the tab's own `QueryRunner` with the default guardrails' timeout and the session's own safe mode. Headless tests in `tabs/schema/tests.rs` on copies of the `typed` and `basic` fixtures |

### Inspector

| Part | Where | State |
|---|---|---|
| Find similar | `relatitor-core/src/inspect/similar.rs`; `relatitor/src/shell/inspector/similar.rs` | A node's nearest neighbours through a vector index (issue #52). The core lists the node vector indexes on the node's labels from the catalog (`vector_indexes_for`), builds the one statement, a constant that calls `db.index.vector.queryNodes` with every value a parameter and the count bounded to 100 (`similar_request`), runs it as a background read with the session's safe mode (`find_similar`), says when the node's vector is all zero or sparse by the badge rules (`vector_warning`), and gives the hits' captions by the graph's rule. The app keeps one state per open database, for one node, with its own `QueryRunner`, dropped (stopping a search) when the inspector shows another element, the session changes or the database closes. It draws the index picker, the count stepper, Run and Stop, the elapsed time while it runs, the warning, the hits with stripe and score, the scale line, Show as graph and Select all, Compare as overlaid profiles, and the statement that ran with Copy. |
| Inspector | `relatitor-core/src/inspect.rs`, `inspect/`; `relatitor/src/shell/inspector/` | What is selected, in the right panel (issue #31). The core reads a node by id with its relationships counted by type and direction, and each group's neighbours a page of 50 at a time (`SKIP $skip LIMIT $limit`), a relationship with its two ends, and a label or type's count, properties, indexes and constraints from the catalog; every statement is a constant with its values as parameters and runs under safe mode. A node's statements run in one read of one state (`EngineSession::begin_read` and `end_read`, an explicit transaction the engine rolls back), so on a live store its counts and first pages agree; the read ends on every return, and the 2 s timer and the group checks of issue #309 stay outside it (issue #308). The app keeps one state per open database, reads off the UI thread on a `QueryRunner` and drops it, cancelling, when the selection changes, the session changes (a switch to live or back) or the database closes; a node the last result holds shows at once. While the session follows its writer live, a timer reads the element shown again every `LIVE_REFRESH` (2 s), since the engine gives no change notification (issue #248). When the node is read again, a neighbour group whose rows that read does not cover (opened by hand, or paged past its first page), or whose next page was being read, keeps its rows and is marked out of date, which it says under its heading; such groups are read again one at a time, each to the end of the last page it had read, with `relatitor_core::inspect::reload_neighbours`, and a group whose read again fails stays out of date with its rows (issue #271); while followed live, a group paged past its first page or opened by hand is also read again every round, quietly, after the out-of-date ones, so rows that changed while the count stayed the same show, and it says out of date only when its count or first page changed (issue #309). A page of neighbours that fails keeps the rows read and shows why under Show more. Properties are drawn by the typed value view; the relationship list is the shared virtual list. A selection of several shows a count and a list. Copy value, Copy as JSON and Copy Cypher put text on the clipboard and say so on the status bar; Copy Cypher's text, which the app never runs, has the element's integer id written in by the core so that it runs as pasted (issue #277). Expand neighbours and each group's Expand button ask the Graph view to expand (issue #33), and what they add goes through the view's exploration |

### Graph surface

| Part | Where | State |
|---|---|---|
| Graph model and bridge | `relatitor-core/src/graph/` | The graph Rust owns, and the bridge messages (version 5: `relayout`, and the pointer's place on `hover`, for graph exploration, issue #33; version 4 added a node's `amount`, its step on the amounts scale, a relationship's `width`, and the theme's `amountFills`, for graph styling, issue #30; version 3 added `zoomBy`) |
| Graph surface | `relatitor/src/graph/`, `relatitor/web/` | NVL in a WKWebView on macOS, with the typed bridge and keyboard scoping; in a WebView2 child window on Windows, with the same bridge and drops, built and tested in CI and never run. A folder or `.rl` file dropped on the graph is caught by wry's native drop handler and opened like a drop on the window; the page also refuses drops. A labelled placeholder on Linux |

### Settings

| Part | Where | State |
|---|---|---|
| Settings | `relatitor-core/src/settings/` | One single-file Relate store, `settings.rl`, in the settings folder: app settings and layout, recents, watched folders, and per database label colours, graph styles, saved queries with typed parameters (or only their names, when saved with Keep parameter values off: the `SavedQuery` node's `keeps_values`, no schema change, issue #273), lenses, AI switches, the guardrail pills changed for that database (timeout, safe mode, row limit, each kept only once it is changed there, the others following the defaults; saved on their own by `save_guardrails`, never with the other preferences, issues #276, #321) and capped query history. A small graph with a schema version (5: issue #30 added a label's fixed size and "made neutral" and a relationship type's fixed width at 2, issue #276 the per-database guardrails at 3, issue #321 made each saved pill optional at 4, issue #54 a saved query's description and the library of saved queries kept for every database at 5) and migrations, read from a snapshot and written on its own thread under a brief writer lease (ADR-0051, below). Secrets through the `Secrets` trait to the keychain |

### Explore

| Part | Where | State |
|---|---|---|
| Explore tab | `relatitor/src/shell/tabs/explore/`; `relatitor-core/src/explore/frame.rs` | The frame is built (issue #42); the lenses' contents are not (#337 Graph and Table, #49 Map, #43 Time, #92 Vectors, #94 Reader), and each lens's body is an empty state naming its issue. The lens row (`lens_row.rs`) has a tab per lens; `frame::lens_availability` is the one rule for which are offered: Graph and Table always, Map with a point property, Time with a real date or date-time property, Vectors with a vector property, Reader with a document shape whose confidence is at least `READER_MIN_CONFIDENCE` (0.8, provisional). A lens not offered, or still being checked, is drawn disabled with its reason in a tooltip. The filter bar (`filter_bar.rs`) has the label pill, listing the catalog's labels with their colour dots, a chip per condition with an ×, Clear, and Show Cypher, a popover with the statement `frame::show_cypher` compiles for the lens showing (the filter compiler with `lens_output`, nodes up to `EXPLORE_NODE_LIMIT`, 1,000, provisional), highlighted as the Query editor highlights it, its parameters as name, kind and value, Copy, and Open in Query. The words of the chips come from `frame::chips`. The frame, `ExploreFrame` (the lens and the shared `Filter`), is kept in `ExploreState` on `OpenDatabase::explore`, so it is dropped on close. When the tab draws it asks the Overview for the catalog, reads the store's checkpoint off the UI thread (when the session changes, and at most every 5 s while the tab draws) for the `ProfileKey`, and reads the type profile once per key on the tab's own `QueryRunner`, with the default guardrails' timeout and the session's safe mode (`state.rs`). The lens picked is saved as `LensChoices::last_lens` in the settings store and shown again once it is offered. Its actions, `explore.show_cypher`, `explore.clear_filter` and one `explore.lens_<name>` per lens, are app-only and handled on the tab |
| Type profiler | `relatitor-core/src/explore/` (`profile.rs`, `document.rs`, `state.rs`) | Built in the core, no screen yet (issue #40). `profile_types` classifies every property of every label and relationship type in one job on the session thread: point (with the SRIDs in use), date, date-time (zoned or local), vector (storage and dimension), link, image link, long text, text that reads as a date (with how many sampled strings did not), integer that reads as a year, or plain. Declared types from the catalog come first; a bounded sample settles the rest: SRIDs for points, the float-list vector rule (ADR-0019), the string and integer rules (provisional constants in `profile.rs`). A property with more than one type is plain. Each property gets its sampled count, how many have it and the share, and dates their earliest and latest value; all of these are over the sample (at most 10,000 nodes or relationships, the Schema tab profile's start), not the whole label. `document.rs` finds the document shape from `db.schema.visualization()`: a label chained by a self type, checked to be a line (at most one out and one in per node over a sample), with a type to a document label and, when there is one, a label pointing at the chunks; it reports the best candidate with a provisional confidence. Every statement starts from a `LIMIT`-ed sample, takes the property name as `$property`, runs under the caller's safe mode with a timeout always, and plans as a read. `ExploreState` on `OpenDatabase::explore` caches the profile under a `ProfileKey`: the session's snapshot time and kind and the store's checkpoint (`Engine::checkpoint`, read cold). A result for an older key is dropped. Commits a live session sees before a checkpoint do not change the key. Used by the Explore frame (issue #42) |
| Filter compiler | `relatitor-core/src/explore/filter.rs` | Issue #41, core only (ADR-0020, ADR-0023). `compile` turns a `Filter` (a label; an area: a box, a centre and radius, or a polygon; a half-open date range on a property, `>= $from AND < $to`; a text match; a property equal to a value) and an `Output` (nodes up to a limit, counts per day, ISO week, month or year of a date property, or counts per value of a property, each up to a limit) into one statement and its parameters, returned as data (`CompiledFilter`) for the app to show and for "Open in Query" to load. Clauses come in a fixed order, one per line. The label goes in through `quote_name`; every property name goes in as a parameter (`n[$param]`) and every value as a parameter, coordinates as floats and dates as Date or Datetime values, so no value is ever in the text. A box uses `point.withinBBox`, a radius `point.distance`; a polygon compiles to its bounding box with `SecondStep::PointInPolygon` for the app (the test itself is M6) and works only with the nodes output. A box across the antimeridian is refused (`FilterError::CrossesAntimeridian`); the split is #50. A text match starts from a fulltext index when the catalog has one (`fulltext_index_for`, `db.index.fulltext.queryNodes`), otherwise uses a case-blind `CONTAINS`. Every statement ends in a `LIMIT`: Relate 1.6.0's safe mode refuses a grouped count without one, so the count outputs limit the number of groups; counts cover every matching node, bounded by the statement timeout. Unit tests check every statement's text and parameters; `tests/filter.rs` runs them on the `typed` and `vectors` fixtures, each explained as a read and run in safe mode. Used by the Explore frame's Show Cypher (issue #42) |

### Time

| Part | Where | State |
|---|---|---|
| Time lens | none yet | Not built (#43 year heatmap and grains, #44 date picker, #45 gaps, months and weekdays, #336 inferred dates and sparklines) |

### Map

| Part | Where | State |
|---|---|---|
| Map lens and basemap | `relatitor-core/src/basemap/`; `assets/geo/` | Not built (#49 Map lens). The tier format is decided (ADR-0055); its reader, the build pipeline with the committed tiers, the projection and map element, and the basemap renderer are built (below); the app's lenses do not use them yet. The 2-degree land mask in `assets/geo/` is only for the point locator of a typed value |
| Tier reader | `relatitor-core/src/basemap/` (`rbt.rs`, `model.rs`, `varint.rs`) | Built (#357). Reads an RBT1 tier file, layout version 1, with the standard library only: checks the magic and version, and refuses a truncated or damaged file (a count larger than the rest of the file, an arc reference or string index out of range, bad UTF-8, a coordinate out of range, an unknown layer kind or column type, trailing bytes) without panicking. `read` gives the topology, `load` resolves it into layers of features in degrees. Tested against a small hand-made sample committed as `crates/relatitor-core/tests/data/basemap/sample-v1.rbt`, written by a test-only encoder. Every committed tier is read against its manifest by `crates/relatitor-core/tests/basemap_tiers.rs` (#333) |
| Basemap pipeline | `scripts/basemap/`; `assets/basemap/` | Built (#47). Checks the 40 Natural Earth v5.1.2 files against their SHA-256, builds the three tiers with mapshaper 0.8.22 as ADR-0055 decides, converts them to RBT1 with a Node port of the spike's converter (byte for byte the same), and writes `manifest.json`. The tiers (11.07 MB) and the manifest are committed; no CI job runs the pipeline, since it needs the sources. Its own tests run with `npm test` in `scripts/basemap` |
| Projection and map element | `relatitor-core/src/basemap/projection.rs`, `viewport.rs`; `relatitor/src/ui/map.rs`, `ui/map/` | Built (#48). The core has Web Mercator, the viewport (pan with x wrapping, zoom about a point from the world to zoom 8, fit to a box the short way across the antimeridian, the visible box) and search-circle rings, unit-tested. The app's `MapView` pans by drag, zooms by scroll, pinch and its + and − buttons, fits with its Fit button, keeps its centre on resize, and draws data overlays (points, lines, areas, search boxes and circles) in label slots and the selection colour over the sea and a graticule. Draws the Natural Earth basemap under the overlays (next row). Shown in the gallery's `map` section |
| Basemap renderer | `relatitor-core/src/basemap/` (`tiers.rs`, `cull.rs`, `simplify.rs`, `outline.rs`, `geometry.rs`, `labels.rs`, `scale.rs`); `relatitor/src/ui/map/basemap.rs`, `ui/map/tiers.rs` | Built (#333). The three tiers are embedded in the binary with `include_bytes!` and decoded once per process on the background executor (tier A when a map first paints, B and C when a zoom needs them); until a tier has loaded a coarser one is drawn, or only the sea and graticule. The core picks the tier by zoom (A below 3, B to below 6, C from 6), shows each feature from its `min_zoom` with roads held to zoom 5, draws country and county borders from the topology's arcs once each, leaving out the seams Natural Earth cut along at ±180° and the south pole, projects and simplifies a tier per integer zoom off the UI thread, and at each paint culls every world copy to the view, scales and clips to it. The app builds one path per layer, bottom to top (land, lakes, rivers, admin 2, admin 1, admin 0, roads), in the `--m-*` colours read at paint, places country and city labels greedily without overlap and off the data's points, and draws a metric scale bar and the "Made with Natural Earth" credit. Unit-tested in the core and headless in the app; frame times measured in the gallery (`RELATITOR_GALLERY_MEASURE`) |

### Operate

| Part | Where | State |
|---|---|---|
| CLI runner | `relatitor-core/src/cli/`; `relatitor-core/tests/cli.rs`, `tests/cli_orphans.rs`, `tests/stub/relate_stub.rs`, `tests/stub/supervisor_helper.rs` | Issue #55. Runs the installed `relate` CLI as a subprocess (ADR-0046): `find_relate` searches `PATH`, `version::check` compares `relate --version --json` with `ENGINE_VERSION` and reports a missing CLI or another version as a `CliStatus` without refusing, `CliCommand` passes each value as its own argument with an explicit child environment (the `NEO4J_*` variables removed unless a credential sets them, ADR-0053), and `SystemCli` runs it under a timeout and gives redacted output. A `Supervisor` owns long-running children and ends them when stopped and when dropped. Issue #358: every child, the runner's and the supervisor's, also ends when the app dies, crash included (`cli/guard.rs`): on Linux by the parent-death signal (SIGTERM; children are spawned on one long-lived thread, since the signal follows the spawning thread), on macOS by a watchdog process forked from the app that sends SIGTERM when the app ends and SIGKILL two seconds later, on Windows by a Job Object that kills its processes when the app's process ends. A clean stop is SIGTERM by `kill(2)` on Unix; on Windows the child runs in its own console process group and gets Ctrl+Break when it shares the app's console, otherwise `TerminateProcess` at once. On Linux a watchdog process forked from the app holds pidfds on the app and the child, and sends SIGKILL two seconds after the parent-death SIGTERM, so a child that ignores SIGTERM still ends; on a kernel without `pidfd_open` (before 5.3) only the signal is left (#375). Tested against a stub CLI built as the `relatitor-relate-stub` binary target, and a helper parent (`relatitor-supervisor-helper`) that the test kills to see the stub end, on macOS, Windows and Linux. The Serve panel uses it (#332), through `relatitor_core::serve::ServeProcess` |
| Operate tab | `relatitor/src/shell/tabs/operate/` | Partly built. The tab lays out its panels for the database showing: Serve first (issue #332, below), then Back up and convert (issue #56, below); the engine settings viewer is #232. Its provider, `register_actions`, registers `operate.back_up`, which shows the tab with the panel's path field focused, and `operate.serve`, which shows it with the Serve panel and starts nothing; the shell's root handles both, so they work from the palette anywhere. Each open database has its panel state in `OperateTabs` and `ServePanels`, made on the first frame that shows it and dropped on close |
| Back up and convert | `relatitor-core/src/operate/clone.rs`, `Engine::clone_store` in `relatitor-core/src/engine.rs`; `relatitor/src/shell/tabs/operate/backup.rs`; `relatitor-core/tests/clone.rs` | Built (issue #56). `Engine::clone_store` is the embedded engine's clone (`relate::Database::clone`): the target's form follows its `.rl` suffix and an optional snapshot format converts it. `run_clone` checks the target first (`check_target`: free, exists, parent missing, the source itself or inside it) and refuses unless it is free, so nothing is ever overwritten; the source is only opened read-only. After the copy it opens the source and the copy as snapshots and counts nodes and relationships under the background timeout. `equivalent_command` is the `relate clone` command the panel shows; `default_target` names the copy beside the source with the time. The panel runs the copy on a background task and redraws the time passed each second; the engine's clone has no progress and no stop. This build writes Parquet, JSON and Markdown into a directory and into a `.rl` file; Markdown needs a unique `name` on every node. A `.rl` file held by a writer in another process is reported as locked; a directory beside its writer copies its last checkpoint and its log |
| Serve | `relatitor-core/src/serve.rs`, `serve/`; `relatitor/src/shell/tabs/operate/serve.rs`, `relatitor/src/services.rs`; `relatitor-core/tests/serve.rs` | Built (issue #332). The core's `ServePlan` holds the database, the surfaces with their ports, the host (loopback only) and the mode; `validate` refuses no surface, a port below 1024 or used twice, unauthenticated serving beyond loopback (ADR-0040), any host but loopback, and read-write serving of a `.rl` file. `command` builds `relate serve --database PATH --host 127.0.0.1 [--bolt P] [--http P] [--mcp P] [--read-only]`, each value its own argument, with `RELATE_AUTH=relatitor:<credential>` in the child's environment only (ADR-0053). `generate_credential` makes 32 random bytes from the operating system (`/dev/urandom`, or `BCryptGenRandom`) as base64url. Readiness is a TCP connect to every port on loopback (`probe`); `relate serve` prints no machine-readable ready line. `ServeProcess` is the small trait over the supervisor (ADR-0046) that app tests replace with a fake. `snippets` gives the connection strings with `<credential>` in place of the credential. In the app, `ServePanels` (a Shell field) holds the supervisor, the CLI status (found and checked once off the UI thread through the `CliCheck` global) and the credential once read; each database's `ServePanel` holds its switches, ports, mode, status, the last 200 log lines and its child. The credential is kept under `SecretKey::ServeCredential` through the `AppSecrets` global, the system keychain, or memory in a debug build with `RELATITOR_SECRETS=memory`; without the global, as in tests, nothing starts. A timer every 250 ms reads the child's redacted output and checks it runs; the probe runs on the background executor. Read-write asks first, then follows the store live once it answers (`Shell::follow_live`, ADR-0054), and the header shows a second pill. Stop, closing the database (`ServePanels::drop_for`) and quitting (`ServePanels::stop_all` in the quit handler) end the child |
| Engine settings in Operate | `relatitor-core/src/query/show.rs` (`load_settings`, `HEADLINE_SETTINGS`, `headline_settings`, `preview_features_on`); `relatitor/src/shell/tabs/operate/engine_settings.rs`; the viewer in `relatitor/src/shell/tabs/query/namespace/settings_viewer.rs`; `relatitor-core/tests/show.rs` | Built (issue #232). The Limits and durability panel, last in the tab, names `SHOW SETTINGS` and is read-only. It shows the headline settings as a line each with the value in a pill (how the store checkpoints, and its format: the only ones of the kind Relate 1.6.0 reports), the preview features that are on, then every setting in the same viewer the namespace popover draws (`SettingsViewer`), with its own search field and a taller list. `load_settings` reads `SHOW SETTINGS` alone on the session's thread as a background read, under the default timeout and the session's own safe mode. Each open database's panel is kept in `OperateTabs` and read on the first frame that shows it, and again when the session's snapshot time changes (a safe-mode reopen, or a switch between a snapshot and live); its search text is kept across reads |

### Windows host

| Part | Where | State |
|---|---|---|
| Windows graph host | `relatitor/src/graph/` (`child_host.rs`, `child_frame.rs`, `origin.rs`, `web_view.rs`), `relatitor/src/shell/surfaces.rs` | Built (#37), tested in CI, never run: a WebView2 child window with the web bundle embedded, placed on the graph slot after each paint and hidden when the shell draws a frame without it ("The graph surface", below). Keyboard scoping and the self-test's Windows input path (#329), popups (#330), packaging and the rest of the Windows work are in the Windows milestone |

Nothing else in the "Layers" tables is built yet.

### Settings in a Relate store (ADR-0051)

The app keeps everything about itself in one single-file store, `settings.rl`, in the settings folder, reached through the embedded engine with values as parameters (issue #137). It holds app settings (theme, window and panel layout, default guardrails, model choice, whether history keeps parameter values), recents and watched folders, and per database: label colours, label and relationship styles, saved queries with typed parameters, lens choices, AI switches, and query history capped at 500 entries. API keys stay in the keychain. No JSON settings file is read or written, and an old `settings.json` is ignored. The graph model is written down in the module documentation of `relatitor-core/src/settings/mod.rs`; every statement is a constant in `settings/model.rs`, and migrations are a chain of steps in `settings/migrate.rs`, run with the version bump in one transaction.

`SettingsStore` creates nothing until it is used. The first read, when the theme is set up before the first window, opens a read-only snapshot, loads the app settings into memory and closes it. Changes go through `update_app`, so the theme and the layout never overwrite each other. Saves are queued and written by the store's own thread: it takes everything queued, opens the store with the crate-private writer path (`Session::create_writer` or `Session::open_writer`), writes it in one transaction (`Session::run_in_transaction`) and closes the store, releasing the lease. Per-database data and history are read on demand from a short snapshot. `flush` waits for queued saves, on quit and in tests. On macOS the layout is known 72 to 78 ms after the process starts, in debug and release builds alike; most of that is the app's own start-up, not the store.

When the store cannot be used, the app runs on defaults and `SettingsStore::notice` returns a `SettingsNotice`, which the status bar shows on the left with a warning icon, ahead of any other message (issue #164). The shell reads the notice from its store when it starts, after each save of the layout has been written or given up, and after a flush fails on quit; never while drawing. Held by another process: retried for about half a second, then nothing is saved this run. Written by a newer app (a higher schema version) or a newer engine (`SessionError::FormatTooNew`): left untouched, nothing saved. Not readable as a store: moved aside as `settings.rl.corrupt-<seconds>`, and the next save starts a new store. A file this process may not open: left untouched, nothing saved.

A `--settings-dir` override and the `RELATITOR_SETTINGS_DIR` environment variable (issue #126) point tests, manual checks and agents at a temporary folder: the flag wins, both name a folder that is created if missing, and the app chooses it once at start in `relatitor/src/settings_dir.rs`, through `SettingsStore::open` in the core.

## Scopes

| Scope | What | Where |
|---|---|---|
| Fleet | Every Relate database the app knows about on this device | Home, Compare, Query across |
| Database | One store, opened read-only by default | Overview, Query, Ask, Explore, Ontology, Schema, Operate |
| Element | One node, relationship or type | The inspector |

## Layers

### Interface: `crates/relatitor` (GPUI)

| Part | Does |
|---|---|
| Shell | Window, rail, tabs, command palette, docked panels, status bar (ADR-0049) |
| Editors and tables | Cypher editor with highlighting, virtualized result table, YAML editor |
| Inspector | Property rows, vector pictures drawn natively |
| Lenses | Map, Time, Vectors and Reader, drawn natively |
| Graph surface | NVL in a web view inside the GPUI window (ADR-0008) |

### Core: `crates/relatitor-core` (no UI dependency, ADR-0004)

| Service | Does |
|---|---|
| Fleet registry | Watched folders, metadata cache, lock and serve status |
| Sessions | Read-only snapshot, live follow, writer lease, timeouts |
| Edit staging | Pending changes to parameterized Cypher, one transaction |
| Ontology service | Get, validate, save, drift against data |
| Ask service | Context builder, generate, EXPLAIN, repair loop |
| Fan-out | One query to many stores, results stacked |
| Type profiler | Finds points, dates, vectors, image links, text that reads as a date, and the document shape |
| Filter compiler | Area, time and text filters to one parameterized statement |
| Projection | Principal components over a label's vectors, cached per property |
| CLI runner | The installed `relate` CLI as a subprocess, for features with no published crate (`cli/`, ADR-0046): finds it on `PATH`, compares `relate --version --json` with `ENGINE_VERSION` and reports a missing CLI or another version, runs commands with each value its own argument and an explicit child environment, and reads only machine output. A credential reaches the child only in its environment; the shown command names the variable, and output is redacted (ADR-0053). A supervisor owns long-running children and ends them when stopped and when dropped: SIGTERM then a kill on Unix, Ctrl+Break then a kill on Windows when the console is shared, otherwise a kill. Every child also ends when the app dies, crash included: the parent-death signal and a pidfd watchdog on Linux, a watchdog process on macOS, a Job Object on Windows (#358). Used by the Serve panel (#332) |
| Settings | App settings and per-database data in a single-file Relate store in the platform config folder (ADR-0051). API keys go to the system keychain through `Secrets` (ADR-0034) |

### Engine

| Target | Engine |
|---|---|
| Desktop | The Relate Rust crate, embedded. No subprocess and no server for the app's own sessions (ADR-0005). Features with no published crate run the installed `relate` CLI as a subprocess (ADR-0046) |
| Web | Relate compiled to WebAssembly, with OPFS storage in a worker (ADR-0013) |
| Remote | Connect to a store another process is serving over HTTP or Bolt, offered when a store is locked by its writer (ADR-0038) |

#### The desktop dependency

Confirmed by the engine spike (issue #3). `crates/relatitor-core/tests/engine_spike.rs` proves each entry point below against stores it builds in a temporary directory.

| | |
|---|---|
| Crate | `relate` from crates.io, pinned `=1.6.0` in `crates/relatitor-core/Cargo.toml`. It is the engine's embedding facade. Source: github.com/relatedb/relate |
| Second crate | `relate-storage`, pinned `=1.6.0`, only for the cold metadata read. The facade does not re-export it. Both pins move together |
| Licence | Apache-2.0, both crates |
| Minimum Rust | 1.99 (`rust-version`). Builds and tests with our 1.100.1 alongside gpui 0.3.0 |
| Features | Default `parquet` (Parquet snapshots), which we use. `rkyv-codec`, `vortex-store` (experimental codecs) and `research` stay off |
| UI crates | None. `tests/no_ui_dependencies.rs` passes with the engine in the tree |
| Version in the app | `relatitor_core::engine::ENGINE_VERSION`. The crate has no public version constant, so a test keeps ours equal to what `Cargo.lock` resolves |
| Third crate | `relate-model`, pinned `=1.6.0`, only for the vector coordinate types inside `relate::Value`, which the facade does not re-export. It moves with the other two. `chrono` is read for the date and time types inside `relate::Value`; the engine already depends on it |

Results reach the rest of the app through `relatitor_core::result` (issue #6): `Value`, `ResultSet`, `Notification` and `Plan`, which do not depend on the engine crate, so the web engine can produce them too. `relatitor_core::engine::convert` is the one module that reads the engine's result types. A plain run, `EXPLAIN` and `PROFILE` all convert through `convert::result_set`, which also applies the app's row limit. Column types come from the engine, which names them from the first row, so an empty result keeps its columns with every type `ANY`.

A zoned date-time is shown on the device's clock (issue #278). The conversion is in the core, `relatitor_core::result::readable_datetime_in` and `to_zone`, which take the zone as an argument and trust the stored offset; the rules come from `chrono-tz`, which the engine already depends on. The core never reads the device's zone: the app reads it once at start (`crates/relatitor/src/device_zone.rs`, through `iana-time-zone`, already in the tree through chrono) into a GPUI global, and the typed value renderer reads that global. Without it, as in tests and the gallery, values show as stored. Copy, export, sorting and the Raw view use the stored value.

Pinning to an exact version means an engine upgrade is its own pull request, as for gpui (ADR-0003). The engine version decides which store formats the app can read.

API entry points:

| Need | Entry point |
|---|---|
| Open a directory store | `Database::open(path)` writable, `Database::open_read_only(path)` |
| Open a `.rl` file | The same calls. A path ending in `.rl` is a single-file bundle. A bundle opens read-only only while no writer holds it |
| Open in memory | `Database::open(":memory:")` |
| Read-only snapshot (ADR-0006) | `Database::open_read_only`, or `OpenOptions::with_mode(OpenMode::ReadOnly)`. Writes and checkpoints are refused. A missing store is not created |
| Live (`--read-only=live`) | `OpenOptions::with_mode(OpenMode::Follow)`: read-only, tails the writer's WAL. Directory stores only. `OpenMode::Ephemeral` loads a copy and releases the source |
| Writer lease (edit mode) | `OpenMode::Writable`, the default. `Database::promote` and `demote` move a follower to and from the lease |
| Options | `Database::open_with(uri, OpenOptions)`: preview features, safe mode, memory and traversal limits, WAL directory, snapshot codec |
| Session | `Database::connect()` or `connect_typed(Namespace)` returns a `Connection`. `Connection::set_access_mode(AccessMode::Read)` refuses writes per connection. `set_statement_timeout` bounds a statement. `begin`, `commit`, `rollback` for explicit transactions |
| Parameterized statement | `Connection::query_with_params(cypher, BTreeMap<String, Value>)`. `query_with_params_cancellable` takes a `CancelToken` |
| Result | `QueryResult`: `header.columns`, `header.column_types` (one of 18 type names per column, from the first row), `header.query_type` (read, write, read-write, schema), `rows: Vec<Vec<Value>>`, `stats`, `bookmark` |
| `EXPLAIN` with notifications | Run `EXPLAIN …` through `query`. `QueryResult::plan_root()` is the plan tree and `notifications()` the notifications, each with code, severity, title and remedy. Nothing executes, so it also plans writes on a read-only store |
| Wire envelope | `query_result_to_wire`, `plan_wire_json`, `query_stats_to_wire`: the JSON shapes the CLI's `--mode envelope` prints |
| Store metadata without opening (`relate info`) | `relate_storage::store_info_uri(path)` returns `StoreInfo`: layout (directory or `.rl` with superblock version), total bytes, WAL segments past the checkpoint, and for Parquet stores the manifest (format version, per-part row counts, indexes, constraints, checkpoint LSN). No lock, works beside a live writer |
| Ontology preview (ADR-0035) | `OpenOptions { preview: PreviewFeatures::none().with_feature(PreviewFeature::Ontology), .. }`. Without it the `system_ontologies` namespace and `db.ontology.*` are hidden |
| Copy and convert | `Database::clone(source, dest, CloneOptions)`, with `to_snapshot_format` to convert. Behind `Engine::clone_store` (issue #56). No progress and no cancel; the destination must not exist, and a failure removes what was begun |

#### Sessions

`relatitor_core::session` (issue #5) is the one way the rest of the app opens a store and runs Cypher. Nothing above it names an engine type.

| | |
|---|---|
| `Engine`, `EngineSession` | Traits in `relatitor_core::engine`. `describe` reads a store cold, `checkpoint` reads its last checkpoint's log sequence number cold (for the type profile's cache, issue #40), `open` returns an `EngineSession` that runs and plans statements, and can hold one state of the store across several statements (`begin_read`, `end_read`; the default holds none). `RelateEngine` is the desktop implementation; the web build supplies its own (ADR-0013) |
| `Store` | Location (path or memory), form (directory, `.rl`, memory, Markdown vault), snapshot format, the Parquet manifest's format version, the `.rl` superblock version and the engine version. Read with `relate_storage::store_info_uri`, without a lock |
| `SessionKind` | `Snapshot` (the default), `Live` (directory stores only) and `Writer`. `Session::open` refuses `Writer`; edit mode will open it (ADR-0006) |
| `run(statement, params, options)` | `RunOptions` carries timeout, row limit, safe mode and namespace. Values travel only as `Params` |
| `explain(statement, params, namespace)` | `Connection::classify`: plan, notifications and read or write, nothing run, writes planned on a read-only store. Planned in the namespace given, the one `run` would use with the same `RunOptions`; `Session::explain` plans in the data namespace and `Session::explain_in` names another |
| Threads | Each session has its own thread. `run` and `explain` return a `Pending` at once, to poll, wait on or cancel. Dropping the session cancels its running statement, refuses queued ones and releases the store before `drop` returns |
| Ontology preview | On for the app's sessions (ADR-0035) |

What the engine offers for each guardrail, as of Relate 1.6.0:

| Guardrail | Engine | What the session does |
|---|---|---|
| Timeout | `Connection::set_statement_timeout`, a typed `TimedOut` error | Sets it per statement. Always on; the user can change its length but not remove it (ADR-0048) |
| Cancel | `query_with_params_cancellable` with a `CancelToken`. Checked while rows are produced and in long loops; the connection stays usable | Passes `Pending::cancel` on to the engine's token. A statement still queued never starts |
| Row limit | None | The engine produces every row; `convert::result_set` keeps the limit and records the total. Memory is not bounded by the limit, so the UI calls it a display limit, "Show first N rows" (ADR-0048). `RowLimit::All` keeps every row (`RunOptions.row_limit` is `None`); memory is then bounded only by the timeout |
| Safe mode | `OpenOptions::safe_mode`, fixed at open | When a statement asks for the other setting, a read-only session on disk opens the store again (for a snapshot, a newer snapshot). `Session::set_safe_mode` does it on purpose and returns the new load time; `Session::safe_mode` and `Session::snapshot_time` say how the store is open now, refreshed after every statement. A store in memory and a writer refuse the change. The app passes the session's own setting with every statement, so only the safe-mode pill opens a store again; it tells the user the snapshot was refreshed, and refuses the change while a statement runs (ADR-0048) |
| Namespace | `Connection::set_namespace` between statements | Sets it per statement |
| Read-only | A read-only open refuses writes | Also sets `AccessMode::Read`, so a write is refused before any work. Safe mode checks a statement's shape before the access mode, and will not classify a shape it refuses, so a write such as `CREATE (n)` on a read-only session with safe mode on is reported as the read-only refusal: by the engine's classification, or else by a write keyword in the statement, read with the tokenizer |

Errors are `SessionError`: locked by a writer, store format newer than the engine (naming both versions), not found (nothing at the path), not a store (something at the path that Relate cannot read as a store, issue #282), timed out, cancelled, rejected statement (read-only, safe mode or invalid, with the engine's status code), I/O, unsupported, engine failures, and closed (the session was dropped before a queued statement ran). Locked, timed out, cancelled and I/O are typed in the engine. A store too new, a missing store or a path that is not a store, and a safe-mode refusal are known only from the engine's message (the engine words the missing and the not-a-store cases alike, so whether anything is at the path tells them apart), so `engine::embedded` matches the text and its tests pin the wording. A rejected statement carries the engine's byte span when it gives one; Relate 1.6.0 gives none for the statements tested. The position of a parse error is read from the message instead, by `cypher::error_position`: the caret excerpt (`<line>` then spaces and `^`, the line found by its text), or `at line L, col C`, or `(EOF)` for the end of the input. That is message text too, pinned by `relatitor-core/tests/cypher.rs`. Semantic errors such as an undefined variable come with no position, so the editor shows them without one.

#### Gaps between the Rust API and the CLI

The first five rows are reached through the installed `relate` CLI as a subprocess, behind a small trait in the core (ADR-0046). The app checks `relate --version` against `ENGINE_VERSION`, reads only machine output (`--json` or `--mode envelope`), passes values as arguments, never interpolated, and serves on loopback only (ADR-0040).

| Gap | Affected issues |
|---|---|
| `relate import` (CSV and Parquet) lives in `relate-import`, which is not published. The app cannot embed it, and runs the CLI (ADR-0046) | #85 |
| `relate serve` (HTTP, Bolt, MCP) lives in unpublished crates. The app runs the CLI (ADR-0046) | #55 |
| `relate pull` and `push` (Neo4j and Aura) are CLI only. The app runs the CLI (ADR-0046) | #86 |
| `relate run` and `relate extension` are CLI only. The app runs the CLI (ADR-0046) | #87 |
| `relate upgrade --check` and `relate skill check` are CLI only. The app runs the CLI (ADR-0046). The engine version itself is covered by `ENGINE_VERSION` | #88 |
| `--max-rows` is a CLI session flag, not an engine option. The app limits rows itself, as a display limit (ADR-0048). `--timeout` maps to `set_statement_timeout`, `--safe` to `OpenOptions::safe_mode`, which is fixed at open, so changing it reopens the store | #5, #23 |
| A store too new for the engine fails with a plain storage error, `unsupported snapshot version N`. There is no typed variant, and the readable version range is private. The app can name the store's format version (from the cold read) and the engine version, but must match on the message to know the cause | #5, #17 |
| The cold read has no counts or catalog for JSON and Markdown codec stores, only for Parquet. The CLI's `relate info` has the same limit. The fleet list and Overview show those counts as unknown until the store is opened (ADR-0037) | #18, #76, #84 |
| `relate-storage` is a second dependency because the facade does not re-export the cold read | #76 |
| `Database::ontology_document` and the direct ontology commit calls are `#[doc(hidden)]`. Use the `db.ontology.*` procedures through Cypher, which are public | #62 |
| The WebAssembly build (`relate-wasm`) is not published. The web target needs a git dependency or a published package | #89 |
| The CLI's table, CSV, Markdown and TOON renderers (`relate-formatter`) are not published. The app draws its own tables, so this costs nothing | none |

### Outside the app

| Service | Use |
|---|---|
| Anthropic or OpenAI | Ask, ontology drafting, search by meaning. Key in the system keychain (ADR-0034) |
| Neo4j and Aura | Pull and push over the HTTP Query API |
| Extensions | Installed `relate run` packages |

## The graph surface

The graph is drawn by NVL in a web view. Everything else is drawn by GPUI.

| Platform | Host | State |
|---|---|---|
| macOS | WKWebView created with wry, hosted in GPUI's `NativeView` | Built in the app (issue #12). Checked by the self-test with events made in the app |
| Windows | Child WebView2 positioned from GPUI layout | Built (issue #37), in `graph/child_host.rs`: wry's `build_as_child` on the GPUI window's handle, since gpui 0.3.0 has no `NativeView` on Windows. Placed on the slot after each paint in physical pixels at GPUI's scale factor, and hidden when the shell draws a frame without it (`graph/child_frame.rs`, `GraphSurfaces::end_frame`). The page is served from `https://relatitor.localhost/` (`graph/origin.rs`). Built and tested in CI, never run. No keyboard scoping or self-test there yet (#329); popups #330 |
| Linux | Child WebKitGTK view, X11 or XWayland only | Not built. The app draws a labelled placeholder. Built and tested in CI, never run. CI does not install GTK or WebKitGTK; the host (issue #75) adds them back |
| Web | NVL as a DOM element over GPUI's canvas | Not built |

Rules:

- **One surface per open database** (ADR-0047). It shows in whichever tab of that database needs a graph (the Query result, the Overview schema graph). Switching tab redraws it from Rust's model; switching database keeps each surface with its viewport and layout; closing a database drops it.
- **Rust owns the graph** (ADR-0009). The page is a view. Rust sends snapshots and commands over a typed bridge. A gesture that would change data is a proposal that Rust validates and stages.
- **Commands queue until the page is ready.** Every script is wrapped, so a failure in the page comes back to Rust as an error.
- **One message set, typed on both sides.** The graph model and the messages live in `relatitor-core` (`graph`); the page mirrors them in `web/src/bridge.ts` and reports a version at ready. Ids travel as text, because JavaScript numbers cannot hold every 64-bit id. When the page reloads, Rust sends the theme, the style and a full snapshot of the graph and its selection.
- **Keyboard** (ADR-0010). See "Keyboard scoping" below. While the page has the keyboard, no plain key reaches a GPUI binding, command shortcuts do, and the page tells Rust of the plain keys it did not use.
- **Popups** (ADR-0011). Native GPUI popups on macOS. In-page popups on Windows and Linux, where the child view draws above everything GPUI draws. A click on the graph that closes a context menu only closes the menu (issue #121).

The app's surface is `GraphSurface` in `crates/relatitor/src/graph/`, with the page in `crates/relatitor/web/`. The first prototype is in `spikes/nvl-gpui-desktop`, kept as a record; its README lists what was checked then.

Fitting a new graph (issue #266). A fit always shows every node it is given, the `fit` command and the page's own fit alike; the owner decided that the whole graph wins over captions (issue #156). NVL 2.1.2 draws a node's caption only when the node's radius times the zoom is at least about 15.6 screen pixels, so a fitted graph of many nodes shows no captions until the person zooms in. The page fits a new graph (a `setGraph` with nodes) once its first layout settles, without the person pressing Fit. If the 3 s render check runs before the layout settles, it fits then and the page fits again when the layout is done. If the graph view had no size when the layout settled, the fit waits for the first nonzero size. Nothing else refits: an update, a restyle, a selection, a result with the same nodes and relationships, or an ordinary resize keeps the person's viewport. The rule is in `web/src/fit_plan.js`, checked by `npm test`. The Overview's schema graph is on the same page, so it is fitted whole the same way.

### Keyboard scoping (ADR-0010, issue #14)

How a key travels on macOS. The web view is a GPUI `NativeView` with its own focus handle; GPUI keeps AppKit's first responder in step with GPUI focus. A click on the graph focuses that handle and the page has the keyboard. The page sees each key first. A key it does not use goes back up AppKit's responder chain and GPUI dispatches it from the web view's element, so any binding whose key context is above the graph would fire. That is how Backspace in the page fired a delete binding in the spike.

What the app does:

| Part | Where |
|---|---|
| A keystroke interceptor stops every plain key while the page's focus handle is focused, before GPUI matches it to a binding. A command shortcut holds Command, or Control, except Control with a letter on macOS; every other key is plain. Command shortcuts go on to GPUI's bindings. A modifier going down alone is stopped but not reported | `crates/relatitor/src/graph/keys.rs`, installed by `GraphSurface` |
| Plain keys are bound only inside a component's key context; a binding with no context must be a command shortcut. Tests check both | `crates/relatitor/src/ui/tests.rs`, `graph/keys.rs` |
| The graph surface has its own key context, `GraphPage`, for bindings that belong to the graph | `graph/keys.rs` (`PAGE_CONTEXT`), set in `graph/mod.rs` |
| The page sends `unhandledKey` for a key it did not use: not typed in a text field, not part of an input method composition, not stopped with `preventDefault`. Rust can act on it (for example Delete on a selection, later, in edit mode). Bridge version 2 | `relatitor-core/src/graph/bridge.rs`, `web/src/main.js` |
| WebKit's own context menu never shows; right clicks come to Rust as `contextMenu` (ADR-0011) | `web/src/main.js` |

Leaving the page by keyboard (Tab or Escape back to GPUI) is not built: those keys are plain, so they reach Rust only as `unhandledKey`.

Control (ADR-0010, built in #123). On macOS, Control with a letter (Control-A, Control-K and the rest) is a plain key, because those are text-editing keys there: while the page has the keyboard the interceptor stops it, so a GPUI binding on it does not fire. Control with anything else (Tab, a digit, an arrow) is a command shortcut. On Windows and Linux Control is the command key, so Control with a letter is a command shortcut there. `is_command` in `graph/keys.rs` is the one definition; unit tests check both platforms' rules, and the self-test checks Control-K in the page and from a GPUI element on macOS (in-process). The page does not report a modifier key going down by itself as `unhandledKey`, and the interceptor does not report one as kept from bindings.

#### Results

How each was checked: **unit**: GPUI's headless test platform with a real `NativeView` (`cargo test`, every platform). **in-process**: `relatitor --selftest` posts NSEvents to the app's own event queue, so AppKit routes them as it routes a key from the keyboard once it reaches the app, but they are not keyboard input and no input method is involved. **DOM**: a key event made inside the page, which proves nothing about AppKit. None of these three is input from outside the app. The hands-on results below record a pass with keys and pointer events sent from outside it.

| Check | Result | How |
|---|---|---|
| Page has the keyboard: Backspace fires no GPUI action, even one bound in a key context above the graph | Works. The page sees it, sends `unhandledKey`, GPUI gets it back and drops it | unit, in-process |
| GPUI element focused: the same Backspace binding fires; the page sees no key | Works | unit, in-process |
| Command shortcut (Cmd-J, bound with no context) from the page, from an in-page text field and from a GPUI element | Works: fires once from each. A bound shortcut reaches GPUI before the page; the page never sees it | unit, in-process |
| Does `preventDefault` in the page stop GPUI bindings? | Plain key: yes, a key the page cancels never comes back to GPUI. Command shortcut bound in GPUI: no, the page never sees it, so it cannot cancel it | in-process |
| Typing and Backspace in an in-page text field | Works. The text changes, no GPUI action fires, GPUI never gets the keys, no `unhandledKey` | in-process |
| Cmd-Z in an in-page text field | Does not work. The page sees the key down, nothing is undone (no `historyUndo` input event), and the key comes back to GPUI unused, which dispatches it twice (no binding, so nothing fires) | in-process |
| Cmd-C in an in-page text field | Does not work: no `beforecopy` or `copy` event. Same path as Cmd-Z. Checked with a collapsed caret so the clipboard was not touched | in-process |
| Cmd-V in an in-page text field | Does not work: no `paste` event. The self-test cancels any paste, so the clipboard is never read | in-process |
| Right click on the graph | Works: the page reports `contextMenu`; no WebKit menu | in-process |
| Input methods (dead keys, Pinyin, Japanese) in an in-page text field | A dead key works (hands-on results, row 8). Pinyin and Japanese are not checked | hands-on |
| Trackpad pinch on the graph | Not checked: neither AppKit nor the hands-on pass could make a magnify gesture. Needs a person | |
| Cmd-C, Cmd-V, Cmd-Z with keys from outside the app | Do not work, the same as in-process (hands-on results, rows 6 and 7) | hands-on |

The likely cause of the Cmd-Z, Cmd-C and Cmd-V result is that WKWebView turns these keys into editing commands through the app's Edit menu, and the app has no Edit menu yet; GPUI only offers the key to the view. ADR-0010 already says text entry in the page needs its own copy, paste and undo before the inline editor ships. That work is issue #120. GPUI dispatching an unused Command key twice is harmless while nothing is bound to it, and is noted for the gpui upgrade review.

#### Hands-on checklist

Needs the window frontmost. This pass is issue #119, which also covers the popup probe and the shell. The first pass is recorded under "Hands-on results" below. Build the web bundle first (see AGENTS.md), then run:

```sh
cargo run -p relatitor -- --key-probe
```

The left panel says which side has the keyboard and logs what GPUI received (`KEYPROBE` lines on stdout too). The page logs every key and editing event it sees at its top left. Backspace is bound to `ProbeErase` in a key context above the graph; Cmd-J to `ProbeShortcut` everywhere.

| # | Do | Expect |
|---|---|---|
| 1 | Click an empty part of the graph, press Backspace | Panel says "Keyboard: the page". Page log: `page keydown Backspace`. GPUI log: `page unhandledKey Backspace` and `gpui kept from bindings (page left it): backspace`. No `gpui action ProbeErase` |
| 2 | Press Cmd-J | `gpui action ProbeShortcut (Cmd-J)` once |
| 3 | Click "GPUI focus target", press Backspace, then Cmd-J | `gpui action ProbeErase (Backspace)` and `gpui action ProbeShortcut (Cmd-J)`, once each. The page log shows nothing new |
| 4 | Click "Page preventDefault: off" to turn it on, click the graph, press x | Page log: `page keydown x prevented`. No `gpui kept from bindings` line and no `unhandledKey`. Turn it off again |
| 5 | Click the in-page text field, type `abc`, press Backspace | Field shows `ab`. Page log shows `beforeinput`/`input` lines. No GPUI line at all |
| 6 | In the field, press Cmd-Z | Today: nothing is undone, no `historyUndo` in the page log. Record whether a real key does the same |
| 7 | In the field, select the text with the mouse, press Cmd-C, then click at the end and press Cmd-V | Today: no `copy` or `paste` in the page log, the field does not change. Record. This uses your clipboard |
| 8 | In the field, use an input method: hold e for the accent menu, press Option-E then e for é, and if installed type with Pinyin or Japanese | Record whether the text arrives, whether the page log shows `compositionstart`/`compositionend`, and whether any GPUI line appears (none should) |
| 9 | Right click a node, then empty canvas | GPUI log: `page contextMenu ... target Some(Node ...)`, then `target None`. No WebKit menu |
| 10 | Pinch on the trackpad over the graph | Record whether the graph zooms. NVL zooms on scroll; a pinch may do nothing |

Record each result below, as works, does not work, or not checked with the reason.

#### Hands-on results, 2026-12-11

Issue #119. Run on macOS 26.7 from main at `548e4e8`, in the light theme, with the window frontmost on an external display. Keys and pointer events were sent by a desktop-control tool at the system level, so they reached the app through the window server, as input from outside it. That is closer to a person than the probes' own events, but it is not a hand on a keyboard or trackpad. The tool could not send a pinch, a held key that repeats, Escape or Cmd-Q, so those are still not checked.

The key probe, by checklist row:

| # | Result |
|---|---|
| 1 | Works. The page saw Backspace and sent `unhandledKey`; GPUI kept it from bindings; `ProbeErase` did not fire |
| 2 | Works. `ProbeShortcut` fired once. The page also reported the Command key going down by itself as `unhandledKey cmd/ctrl+Meta` |
| 3 | Works. `ProbeErase` and `ProbeShortcut` fired once each; the page saw nothing |
| 4 | Works. `page keydown x prevented`, and nothing came back to GPUI |
| 5 | Works. The field showed `ab`, the page logged `beforeinput` and `input`, and GPUI logged nothing |
| 6 | Does not work, as with events made in the app. The page saw `meta+z`, nothing was undone, and GPUI logged the unused key twice |
| 7 | Does not work, as with events made in the app. No `copy` or `paste` event, and the field did not change. GPUI logged each unused key twice |
| 8 | Option-E then e works: `é` arrived, with `compositionstart` and `compositionend`. One GPUI line appeared, for the Option key going down by itself (`kept from bindings: alt`), and none for the text. Holding e was sent as one key down, so the accent menu is not checked. Pinyin and Japanese are not checked |
| 9 | Works. `contextMenu` with `target Some(Node { id: "k1" })`, then `target None`. No WebKit menu appeared |
| 10 | Not checked: the tool cannot pinch. A scroll over the graph zooms it |

Found on the way: macOS autocorrection is on in the in-page text field. It offered a correction for the typed text and applied it when the field lost focus (`insertReplacementText`). In-page fields must turn autocorrection, capitalisation and spelling checks off (issue #120).

The popup probe (`--popup-probe-manual`), on a second external display:

| Check | Result |
|---|---|
| A click on the bare page reaches the page, and keys reach it after | Works |
| A right click on the page opens the GPUI menu at that point | Works |
| Menu: Down, Down, Enter picks item 1; the page gets no keys | Works |
| Menu: a click on item 0 picks it and does not reach the page | Works |
| Menu: a click on the page outside closes it | Closes it, and the page also gets the click, with `occlude()` off and on. Still a fault (issue #121). Fixed in #121, checked in-process: the closing click no longer reaches the page |
| Popover: typing fills the input; a click into the input keeps focus there; the page gets no keys | Works |
| Popover: a click on the page outside closes it and does not reach the page | Works, with `occlude()` off and on |
| Popover covers its own trigger | Still a fault (issue #121). Fixed in #121, checked in-process: the panel opens beside its trigger |
| Tooltip shown by the app: a click on it falls through to the page | Works |
| GPUI hover tooltip on an element off the page | Works. This was unknown before: the probe's own mouse moves do not drive GPUI hover |
| GPUI hover tooltip on an element over the page | Works. Also unknown before |
| Escape closes the menu and the popover | Not checked: the tool's Escape reached neither GPUI nor the page. The popover: checked headless (issue #171), not by a person; a popover opened by a click that does not move the focus now takes the focus into its panel |
| Resizing the window by its edge with a popup open | Not checked |

The shell (`cargo run -p relatitor`, with the settings file backed up and put back afterwards):

| Check | Result |
|---|---|
| Clicking tabs | Works |
| Dragging the inspector's edge | Works; the width is saved |
| Dragging the sidebar's edge | Works; the width is saved. The grab strip lies inside the panel only: a press one or two points to the right of the line lands on the graph and does nothing (issue #123). Since #123 the strip straddles the line, half over the content and painted above it; a unit test drags it from the line, and it has not been checked by hand |
| Dragging the window by its title bar | Works; the position is saved |
| Double click on the title bar | Zooms the window, and a second one restores it. The graph is laid out again each time |
| A new launch restores position, size and both panel widths | Works. Checked by starting a second copy of the app from the saved file, not by quitting and starting again |
| Closing the last window | Ends the process |
| Cmd-Q | Not checked: the tool does not send it |
| The theme follows the system while set to Auto | Not checked: it needs the system appearance changed |

#### Hands-on results, 2026-12-12

The look-and-click checks #217, #247, #249 and #256, on macOS with the debug build of main at `0309777`, in the dark and light themes, on copies of the fixtures with a temporary `--settings-dir`. Clicks, typing and wheel scrolls were sent to the app's window in the background; a held-down drag and ⌘ keys could not be sent that way. Then the update on #119: three steps with a real pointer and keyboard, dark theme, debug build of `14b2998`.

The Table view (#217):

| Step | Result |
|---|---|
| Scroll 10,000 rows with 20 columns, row limit 10,000 | Works |
| Sort | Works |
| Resize a column by dragging | Not checked: needs a held-down drag |
| Select a cell, Copy button | Works |
| ⌘C into another app | Not checked: needs a real ⌘ key |
| Export CSV and JSON | Not checked: the save dialog opens, but saving was not confirmed |
| Both themes | Works |

Captions at the fit (#247):

| Step | Result |
|---|---|
| A 12-row KNOWS result on the basic fixture, fitted whole; captions after zooming in; Fit again | Works, both themes |
| Pan mode click selects a node and a relationship; hover tip | Works |
| The sample of 25 KNOWS relationships fitted whole | Works |
| The graph self-test on this build | Works |
| `MATCH (n) RETURN n LIMIT 150` | Not checked: the basic fixture has 50 nodes |

The inspector (#249):

| Selection | Dark | Light |
|---|---|---|
| A node | Works | Works |
| A relationship | Works | Not checked: not repeated by click |
| A type, from a legend chip | Works | Not checked: not repeated |
| Several selected | Not checked: box select needs a held-down drag | Not checked: the same |

Graph exploration (#256):

| Item | Dark | Light |
|---|---|---|
| Tools row with counts | Works | Works |
| Hide a label with the legend eye | Works | Works |
| Hover tip | Works | Works |
| Hierarchy layout | Works | Works |
| Re-run layout | Works | Works |
| Expansion | Works | Works |
| Reset view | Works | Not checked: not repeated |
| Notice strip for a large expansion | Not checked: no fixture has a node with enough neighbours | Not checked: the same |
| The menu of open databases opens and lists the store | Works | |

With a real pointer and keyboard (#119, update of 2026-12-12):

| Step | Result |
|---|---|
| Table: resize a column by dragging | Works |
| Table: ⌘C | Works |
| Graph: box select in Select mode | Works |

## From question to valid Cypher (ADR-0032)

1. **Load context.** The ontology if one is stored, otherwise the inferred schema, plus the index catalog.
2. **Generate.** The chosen model drafts one parameterized statement.
3. **Plan, do not run.** `EXPLAIN` returns errors and notifications with remedies.
4. **Repair.** Feed the engine's response back. Stop after four attempts.
5. **Classify.** Read or write. A write stops and asks the user.
6. **Run.** Read-only session, timeout, row limit.
7. **Show.** Rows, the final Cypher and the full trace.

## What Relate's design asks of the app

| Fact about Relate | What the app does |
|---|---|
| One writer per database. A `.rl` file cannot be read while its writer has it open | Edit mode takes and releases the lease cleanly and shows when another process holds it |
| Ontology procedures are a preview feature, switched on at open | The app opts in for its own sessions |
| Vector indexes are exact scans | Find similar shows progress on large labels |
| No polygon predicate, only `point.withinBBox` and `point.distance` | A polygon search sends its bounding box to the engine and tests points in Rust |
| Dates filter only when they are dates | The app spots dates kept as text and offers a conversion through edit mode |
| In the browser: JSON snapshots, one thread, OPFS only in a worker | Large Parquet stores are a desktop job |

## Not yet confirmed

Settled in M0, so no longer open here: consuming the engine from Rust (issue #3, ADR-0045), sessions and their guardrails (#5), the typed result model (#6), the macOS graph host (#12), the typed bridge (#13), keyboard scoping with events made in the app (#14), and GPUI popups drawing above the page (#15, ADR-0011).

Settled by the owner on 2026-12-11: features with no engine crate run the `relate` CLI as a subprocess (ADR-0046), one graph surface per open database (ADR-0047), the guardrails (ADR-0048), the status bar (ADR-0049), M1 scope and order (ADR-0050), settings in a Relate store (ADR-0051), a menu-closing click only closes the menu (ADR-0011), and Control-letter keys on macOS (ADR-0010).

Still open:

- **Real input on macOS.** A first pass with keys and pointer events from outside the app is done ("Hands-on results" above): plain keys, Command shortcuts, a dead key, right click, the menu, the popover, hover tooltips over the page, and the shell's edges, title bar and saved layout work. Still not checked, because they need a person: Escape on a menu and a popover, a trackpad pinch, the accent menu from a held key, Pinyin and Japanese input, Cmd-Q, a live resize by dragging the window edge with a popup open, the live theme switch, and displays of different scale factors. Issue #119.
- **Copy, paste and undo in an in-page text field.** Cmd-C, Cmd-V and Cmd-Z do nothing there, with events made in the app and with keys from outside it. macOS autocorrection is also on in such a field. Needed before the inline editor. Issue #120.
- **Popups over the graph.** Both faults found with a pointer from outside the app are fixed in issue #121, and checked only with events made in the app (`--popup-probe`) and in headless GPUI tests: a click that closes a context menu only closes it and the page does not receive it, and a popover's panel opens below its trigger, or above it when there is no room below, without covering it. In-process mouse moves over a menu item on the page reach GPUI with or without `occlude()`, so the menu does not use it. Still to check with a real pointer: the closing click and the menu items' hover highlight over the page (issue #119).
- **Self-test robustness.** Fixed for another app in front: the self-test activates the app before its stages and takes the key window back if another app takes it during the run (issue #122). Exit 5 came from a covered window: GPUI stops drawing a covered window, so the web view is never hidden, and the page's animation frames stop, so the first render can stall until the timeout. Exit 11 came from a window that was not the key window when the keyboard stages began. With the screen locked it now stops at once with exit 12; that path is unit-tested but has not been seen in a run with the screen really locked.
- **The Windows, Linux and web graph surface hosts.** The Windows host is built (issue #37) but has never been run: whether the child window stays above GPUI's DirectComposition content (gpui creates its target with `topmost` false, which should put child windows above it), how it follows a DPI change, and how focus moves between it and GPUI are unknown (#329, #330). The Linux and web hosts are not built. Windows and Linux are built and tested in CI only; the app has never been run on them.
- **The binary format for basemap tiers.** Decided in ADR-0055, and its reader is built and tested on a small sample (#357). The app reads the real tiers and draws them (#333); a scripted pan and zoom in a release build held 60 frames per second on the owner's Mac. Not yet confirmed: pan, zoom and pinch with a real pointer, watched by a person.

Facts found in M0 that later work must allow for (details in "Sessions" above):

- The engine has no row limit. It produces every row and the app cuts the result afterwards, so the limit does not bound memory. It is a display limit; the timeout, always on, and Stop are the protection (ADR-0048).
- Safe mode can only be set when a store is opened. A statement that needs the other setting makes a read-only session on disk open the store again; a snapshot session then sees a newer snapshot. A store in memory and a writer refuse the change.
- Cancellation is cooperative. The engine checks the token while it produces rows and in long loops.
- A store too new for the engine, a missing store and a safe-mode refusal are recognised by the engine's message text, and so is the position of a parse error. An engine upgrade must re-run the tests that pin that text (ADR-0045).
- The engine gives no position for semantic errors (an undefined variable, an unknown function), and no byte span on any error tested, so the editor can place only parse errors.
