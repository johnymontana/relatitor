# Screens

This is the written specification of every screen in the design brief (Draft 6, 11 Dec 2026). Issues cite sections of this file. Where a screen has a decision behind it, the ADR is named.

Numbers quoted here came from the sample databases used during design. They illustrate scale and are not test expectations.

## Shell

One window. Three scopes share it: the fleet, one database, one element.

- **Title bar.** Window controls, the app icon and name, and a search field ("Search this database", Cmd-K opens the command palette).
- **Rail** (far left, icons only). Fleet home, current database, Ask, and settings at the bottom. Ask opens the global Ask panel on the right, in the inspector's place, from any screen (ADR-0032).
- **Database header.** Breadcrumb `Fleet / <database name>` and the mode pill: `Read-only · snapshot`, `Read-only · live` or `Editing`. The pill is always visible (ADR-0006). `Editing` uses the warning tone. `Read-only · live` has its own accent, an accent role to be chosen in the issue, so that it is not mistaken for a frozen snapshot. `Read-only · snapshot` is neutral. Each keeps its icon and its word.
- **Status bar** (a thin bar at the bottom of the window). The engine version (for example `Relate v1.6.0`), the `relate` CLI version, the upgrade check and skill status (ADR-0049, issue #88). It raises the minimum window height.
- **Tabs** per database: Overview, Query, Ask, Explore, Ontology, Schema, Operate.
- **Explore** holds the lenses as a second row of tabs: Graph, Table, Map, Time, Vectors, Reader. A lens is offered only when the data supports it (ADR-0020).
- **Inspector** (right panel). The selected node, relationship or type: label chip, properties with typed values, vector pictures, actions, relationships.
- **Left sidebar** inside Query: labels with counts and colour dots, relationship types with counts, saved queries, history.
- Both themes everywhere (ADR-0016). Selection is the only yellow in a view (ADR-0018).

**Built in M0** (issue #11: `crates/relatitor/src/shell/`, `crates/relatitor/src/window.rs`, `relatitor_core::shell`). This records the build. It does not change the design above.

- The window opens at 1280 × 800 the first time and reopens where it was if that is still on a screen. It cannot be made smaller than 968 × 584: across, the rail (48), both panels at their narrowest (sidebar 160, inspector 220) and 540 for the content; down, 560 and the status bar (24). The panels open at 204 and 292. Window and panel sizes are saved in the app settings.
- On macOS the shell draws the title bar under the system window buttons. On Windows and Linux the system title bar stays and the shell's row sits under it.
- The database header also holds buttons that show or hide the sidebar and the inspector. Until a database is opened the breadcrumb reads `Fleet / No database open`, and the mode pill and the database tabs are not drawn (issue #270).
- Each tab not built yet (Explore, Ask, Ontology, Operate), fleet home and the Ask panel show an empty state naming the milestone that builds them. Several databases can be open, each with its own tab, selection and graph surface (issue #130); while one opens, fails to open or closes, that state shows in place of its tab, a failure with a warning icon, the error and a Close button. A database opens read-only, as a snapshot, by the open dialog (⌘O; a folder or a `.rl` file), by dropping a folder or a `.rl` file anywhere on the window, from paths on the command line, and from the recents (issue #17). With nothing open, the database scope shows a simple home screen in place of the tab: an Open… button, a line saying a folder or a `.rl` file can be dropped, and the recents, each with its name and its path in muted text; fleet home shows the same screen above its M5 placeholder. A path that is neither a folder nor a `.rl` file is turned away with a status bar message. A store locked by a writer in another process names the lock and its path and offers Retry and Close, never Open live (Retry, or opening the same path again, tries again in place); a store in a newer format names both versions and offers only Close. Recents whose path is gone are dropped when the list loads. The database name in the header opens a menu of the open databases, the one showing marked, each with a close button; choosing one shows it (issue #166). The actions `database.next`, `database.previous` and `database.close` are in the command palette, without shortcuts. Not built yet: the Explore lens row and every setting except the theme switch and the query history's "Keep parameter values in history" switch (issue #29).
- The settings page ends with an About section (issue #38): the app version, the embedded Relate engine version and the NVL version as key and value rows, then the credits (Natural Earth, NVL, Fira Code, Public Sans), each with what it is and its licence in the muted line. About Relatitor in the app menu (action `app.about`) shows the settings page.
- A status bar 24 high runs along the bottom of the window in every scope (ADR-0049, issue #134). Its left holds one message, such as a settings notice, with an icon and words when it has a status colour. Its right holds pills: the engine version, `Relate v1.6.0`, which was in the title bar in M0, and the items other issues add (the `relate` CLI items of issue #88). An item can run a registered action when clicked. Its height is fixed and is not saved with the layout.
- A path that does not exist reads 'No Relate store was found at …'; a file or folder that exists but is not a store reads '<name> is not a Relate store', with 'Relate could not read … as a store. Open a folder that holds a store, or a .rl file.' beneath, with Close only, and stays in the recents (issue #282).
- The build shows `Editing` in the warning tone with the edit icon, `Read-only · live` in the accent role with the eye icon, and `Read-only · snapshot` as neutral with the lock icon, and puts the Ask panel in the inspector's place. The owner settled both on 2026-12-11: the Ask panel stays there, and `Read-only · live` gets its own accent (see the database header above). For a directory store the mode pill is a control: a click switches between a snapshot and following the writer live (the action `database.toggle_live`). For a `.rl` file it is a label: a `.rl` file cannot follow a writer.
- The command palette (issue #36). ⌘K (Ctrl+K on Windows and Linux) opens it from anywhere, the graph page included; so does a click in the title-bar search field, or typing there. The search field becomes its input and the list opens under it as a popover drawn by GPUI over everything (ADR-0011): each row is a title with, muted, where it is from (a database's folder, the database a label belongs to), a small word for what it is (Database, Recent, Label, Saved query) and an action's keys. It lists every action the registry enables for what is showing, the open databases, the recents not open, and the labels and saved queries of the database showing; nothing is listed by hand. The core ranks them: a title that starts with what was typed, then a word that does, then the title anywhere, then only the detail (a path, a statement); with nothing typed, actions come first. Up and Down move, Enter picks, Escape or a click outside closes, and the focus goes back where it was before the action runs. An action that nothing would take from where the focus was is greyed with "Not available here" and cannot be picked. A label shows in the inspector and a saved query loads into the Query tab without running. Shortcut hints (the search field's ⌘K, the settings rail item's ⌘,, the Query empty state's Run keys) are read from the registry.
- The keyboard shortcuts are the last section of the settings page, drawn from the action registry: every shortcut of every action, grouped by where it works (Everywhere first, then each component's key context), sorted by title. Each group is headed in words, such as "Everywhere", "In the Cypher editor" or "In the result table", never by a key context's code name; a context with no words yet is headed "In other places" (issue #265). The palette's "Show the keyboard shortcuts" opens the page scrolled to it. The app's key bindings are built from the registry; a binding with no key context carries a command modifier, and plain keys are bound only in a component's key context (ADR-0010). Quit (⌘Q on macOS, no shortcut on Windows and Linux) is in the registry too.

## A. Fleet home

The first screen. Every database Relatitor knows about, with facts read from store metadata the way `relate info` does, so nothing is opened or locked to list it. ADR-0037, ADR-0038.

- A table: name, path, form (directory, `.rl`, markdown vault), snapshot format, size, node and relationship counts, last checkpoint, status, tags.
- Status per database: idle, writer active, served on a port, or a markdown vault that has not been bootstrapped.
- A database with an active writer is shown as locked. Its counts come from the last checkpoint and it is never opened.
- The cold metadata read has no counts for JSON and Markdown codec stores. Their counts show as unknown until the store is opened; listing never opens it (ADR-0037, ADR-0006).
- Databases that share a name are grouped automatically. A group can be selected as a whole and sent to Compare.
- Tags the user sets sit on top of the grouping.
- A preview panel for the selected row: counts, labels, index and constraint catalog, all from the last checkpoint.
- Actions: open, add a folder to watch, compare selected, query across selected.

## B. Database overview

The summary of one store, with no query typed. ADR-0041.

- Headline counts: nodes, relationships, labels, relationship types, indexes, constraints, size, format. For a JSON or Markdown codec store the counts show as unknown until the store is opened (ADR-0037).
- Schema graph: labels as nodes and relationship types as edges, drawn on the graph surface.
- Catalog: indexes (range, point, vector, fulltext) and constraints, with their state.
- Findings panel in four groups: duplicates and near-duplicates, misplaced or missing data, query and index health, structure oddities. Each finding names what it found, how many, and offers a query that shows the evidence.
- Full property profiles are in the Schema tab.

Built (issue #18): the headline counts, size on disk and form and format; labels and relationship types with counts; indexes by kind (range, point, vector, fulltext, then others) and constraints with their kind, label and properties; and the catalog-level findings: an index or constraint on a label with no data, a vector index whose dimension does not match a sample of its vectors, and a label with no index at or above 10,000 nodes (a provisional threshold). Each finding has its words, how many, and an "Open in Query" button. Totals, indexes and constraints of a Parquet store show at once from the cold read; label and type counts appear once the store is counted, under "Counting…" with Stop. An unknown count reads "unknown" in the muted colour, with a tooltip. Built in M1 (issue #19): the schema graph draws each label as a node, sized by its node count on a compressed scale, and each relationship type as an arrow from the label it starts at to the label it ends at, read from `db.schema.visualization()`; a type that joins a label to itself draws a loop. It is drawn on the database's graph surface with the zoom, fit and select tools, and its slot says "Counting…" while the store is counted, "No labels yet" for an empty store, and why when the schema could not be read. Each label node takes the label's saved colour slot, the same colour as on the Query graph and in the chips; a label with no slot is neutral. Clicking a label node shows the label in the inspector, with its count, its properties and their types, its indexes and constraints; clicking an arrow shows the relationship type. The state shown beside indexes and the value-level finding groups are not built.

Built in M1 (issue #20): the Schema tab lists every property of every label and relationship type, from the catalog the Overview loads ("Counting…" until it has, or why it failed), in a virtualized table: label or type, property, the types seen, mandatory or not, and marks, each an icon and a word: indexed, constrained, mixed types, and date stored as text once profiled. A pill opens a list to show one label or type, and a search field filters by property name. Each row has a Profile button; while a profile runs its row shows progress and Stop, and a second Profile is refused with "A profile is running. Stop it or wait for it to end." A profile reads the share of nodes (or relationships) that have the property, from a sample of up to 10,000 ("of a sample of 10,000" when there are more), distinct values up to 1,000 ("over 1,000 distinct"), the earliest and latest number or date, the shortest and longest string, and the dimension and share of sparse vectors. The sample sizes are provisional. A zoned date-time's earliest and latest show on the device's clock with its offset, as the table shows them (issue #294). The table fits the width between the rail and the panels: the other columns keep their widths and the Profile column takes the room left, so at a 1280-point window with the inspector open the Profile buttons are in view without scrolling sideways; in a room under 915 points (a window under about 1255 points with the inspector at its default width) Profile keeps its least and the table scrolls sideways. A finished profile's line wraps to two lines, its button showing only its icon ("Profile again"), and its tooltip holds the whole line (issues #311, #230).

## C. Query workspace

The Neo4j Browser job. ADR-0031.

- **Editor.** Cypher with highlighting (keywords, labels, relationship types, strings, parameters), line numbers, and completion drawn from the schema. Fira Code with ligatures. The design brief's example, which must highlight with distinct colours for keywords and labels in both themes (strings and parameters are checked with a second line, `WHERE e.name = 'Ada' AND m.id = $id`):

  ```cypher
  MATCH (m:Message)-[:MENTIONS]->(e:Entity)
  OPTIONAL MATCH (s:Statement)-[:ABOUT]->(e)
  RETURN m, e, s LIMIT 25
  ```

  Colours: keywords in the accent, labels and relationship types in the confirmed green (`--ok`), strings, parameters and numbers in the note colour, comments muted, the rest in the text colour.

  Built in M1 (issue #21), and in the Query tab since #23: the editor, with line numbers, bracket matching, auto-indent, `//` comment toggling, find, undo and redo, and copy and paste through GPUI. Tab indents; Escape then Tab moves the focus on. Cmd-Enter asks to run. A syntax error the engine reports is underlined where it says, with its message under the editor; the engine places parse errors only, so an error such as an undefined variable shows its message without a position. Completion (issue #22): typing `:` in a node pattern offers the labels, in a relationship pattern the relationship types, `variable.` the properties of the labels bound to that variable first and then every other property, `$` the parameter names from the Params panel and the statement, `CALL` the procedures, and two letters anywhere else the keywords and functions; the names, properties, functions and procedures come from the open database (its catalog, `SHOW FUNCTIONS`, `SHOW PROCEDURES`), and a name that needs it goes in quoted in backticks. The list opens under the word, or above it when there is no room below, on typing only, on Ctrl-Space, and on Option-Escape on macOS, where Ctrl-Space often switches input sources; Up and Down move, Tab or Enter accepts, Escape closes, and any other key goes on editing. It never takes the focus.
- **Toolbar.** Run (Cmd-Enter), Explain, Profile, Params, then guardrail pills: statement timeout (default 30 s, always on; its length can change), safe mode (refuses an unbounded `MATCH`, on by default), row limit (a display limit labelled "Show first N rows", default 1,000), and the session namespace. The timeout and Stop protect the app; the row limit does not bound memory. Changing safe mode reopens the store, says the snapshot was refreshed, and is refused while a statement runs (ADR-0048).

  Built in M1 (issue #23): the toolbar, the editor mounted in the Query tab, a notice line, the result tab bar and a status line. Run becomes Stop while a statement runs, and Stop shows "Stopping…" until the engine returns; a second Run, Explain or Profile while one runs is refused with a notice. Each pill opens a popover: the timeout has presets (10 s, 30 s, 1 min, 5 min) and a field, and refuses an empty or zero length with the reason, keeping the old one; the row limit has presets (100, 1,000, 10,000, 100,000), an All rows button with the line "All rows: nothing is dropped, and memory use is then bounded only by the statement timeout.", and a field that takes up to 1,000,000 (issue #274); with All rows the pill reads "Show all rows", every row is kept and nothing says the result was cut; safe mode is a switch with the line "Changing it opens the store again and refreshes the snapshot"; the namespace is a list. Params opens a panel of rows, name, kind (string, integer, float, boolean, null, JSON) and value, that follows the statement's `$names`; a name with no value is reported before anything runs. A write on a read-only database says "This database is open read-only. Writing needs edit mode (M4).", and a safe-mode refusal says to add a LIMIT or turn safe mode off. The status line gives rows, nodes, relationships and the time taken, then "showing the first 1,000 of 52,310" when rows were dropped, and says when the result is from an earlier snapshot than the one open now. Each of the three pills is remembered for a database once it is changed there, and comes back when the database opens again; a pill not changed there follows the defaults, also when the defaults change later (issues #276, #321).

  Built in M1 (issue #35): the namespace popover lists the namespaces the store reports (`SHOW DATABASES`), and `system_ontologies` carries a sparkle and "ontology preview on". Under the list, "Engine settings" is a read-only viewer of `SHOW SETTINGS`: a search field, then a scrolling list of each setting's name and value, with its default under it when different, and a sparkle with "preview on" for a preview feature that is on. The popover is 360 px wide. The actions `show.databases`, `show.indexes`, `show.constraints`, `show.functions` and `show.procedures` load their statement into the editor and run it; `show.settings` opens the popover with the focus in the search field.
- **Result tabs.** Graph, Table, Plan, Raw. A status line gives nodes, relationships and elapsed time.

  Built in M1 (issue #28): the Raw view. It shows the result's JSON pretty-printed: for rows, the columns with their types, the rows, truncation, timings and notifications; for an Explain, the plan and its notifications. Lines are formatted only as they scroll into view, so a 5 MB result opens and scrolls. A chevron folds an object or array to one line (`{… 12 keys}`, `[… 3 items]`). A bar above the lines has a search over keys and values with a match count (`3 of 17`), previous and next (Enter goes to the next match, unfolding what hides it), Fold all, Unfold all and Copy all, which puts the whole JSON on the clipboard and says so on the status bar. Keys are in the accent, values in the note colour; matching lines have the selection wash.
- **Graph result.** Drawn by NVL. Legend chips per label with counts. Tools: zoom, fit, select, search. Selecting a node fills the inspector and draws the selection ring. A click on the graph that closes a context menu only closes the menu; it does not also act on the graph (ADR-0011, issue #121).

  Built in M1 (issue #24): a result with nodes, relationships or paths is drawn on the database's graph surface. Labels take the eight colour slots of the database's saved assignment (ADR-0017, issue #30; by node count in the result until the saved one is read); a label's caption is the first name-like property most of its nodes have (`name`, `title`, `caption`, `label`, then any key holding "name" or "title"), cut to 24 characters on the node. Above the graph, a tools row: zoom in, zoom out, fit, Pan or Select (a drag draws a selection box), and a search field (a GPUI field, so copy, paste and undo work) that selects the nodes whose full caption holds the text and says how many it found. Under it, a chip per label in its colour with its node count; clicking a chip selects that label's nodes and shows the label in the inspector, "selected" beside its count, and a second click clears it. Clicking a node or relationship selects it, draws the ADR-0018 ring and shows it in the inspector; clicking the canvas clears both. A selection made elsewhere (the legend, the search, another view) is sent to the page before the next frame. A new graph is fitted whole once its first layout settles, without pressing Fit, and again once the layout settles after Force or Hierarchy is chosen or Re-run layout is pressed; a fit always shows every node, and captions appear when zoomed in. a result with the same nodes and relationships keeps the viewport and moved nodes. A result with no nodes opens on the Table and empties the graph, an Explain draws none, and a failed statement leaves the graph as it was. Hover over the graph is built in issue #33, below; it is not yet confirmed with a real pointer (issue #119).

  Built in M1 (issue #33): exploring the Query graph. The tools row adds Expand (the one selected node), Remove from view (the selection), Force or Hierarchy, Re-run layout (lets every pinned node go) and Reset view (the last result as it came), and says what is in view, "120 nodes · 340 relationships in view". Expanding a node, from the tools, a double click on it or the inspector, reads its relationships either way and the nodes at their other ends, at most 100 in id order, and adds those not already in view; nodes in view keep their places. While it reads, a strip under the tools says so; when it stopped at 100 it says to expand a relationship group in the inspector for others, and when nothing was new it says so. When an expansion could take the view above 1,000 nodes, the strip asks first ("This can add up to 100 nodes; the view would hold 1,050, above 1,000.") with Expand anyway and Cancel, and nothing runs until Expand anyway. Remove from view takes the selected elements, and the relationships of removed nodes, out of the view, and reads or writes nothing in the store. Each label chip in the legend has an eye, its own hit target: it hides that label's nodes and their relationships, the chip stays with "hidden" beside its count and the eye pressed, and a second click shows them again; with every label hidden the legend stays and the graph says so. The layout is the Query graph's own and is kept when the tab changes; the Overview keeps its own. What was added, removed and dropped in place is kept through a restyle and a result with the same elements, and a different result starts afresh; hidden labels stay hidden across results while the database is open, and a hidden label's chip stays, also when the new result has none of its nodes (issue #281). Reset view shows them again. A new result keeps selected only what its graph, as drawn, still shows (issue #320): a node or relationship that is in it, a label one of its nodes carries, a type one of its relationships has; the rest of the selection is cleared, and the inspector says "Nothing selected" when none is left. A result with no graph clears it, a failed statement keeps it, and expanding, hiding a label, a layout change and Reset view are not a new result. Resting the pointer on a node shows a tip beside it with its full caption and labels, and on a relationship its type and two ends; it is a GPUI element over the page (ADR-0011).
- **One graph surface per database.** The Query result and the Overview schema graph share the database's one graph surface. Switching tab redraws it from Rust's model; switching database keeps each database's viewport and layout (ADR-0047).
- **Table result.** Virtualized, with cells drawn by type. In M1 a point value shows a locator dot on a tiny built-in world outline; the full basemap arrives in M2 ([basemap.md](basemap.md)).

  Built in M1 (issue #25): every kept row, in fixed-height rows that only build what is in view; 10,000 rows by 20 columns scroll smoothly. Each header shows the column's name and, under it, the engine's type, also when the result has no rows ("No rows" is said below). A click on a header sorts by that column in the app and a second click reverses it, with a chevron on the sorted column, pointing up for ascending and down for descending, and that column's name in the text colour; nulls stay last. Each column starts wide enough for its name and type with room for the chevron, so sorting moves no header text; header text that does not fit a narrowed column is cut at its end, the type with an ellipsis (issue #313). The handle at a header's right edge resizes the column. Cells are drawn by the typed value renderer; a node shows a chip with its first label on its label colour (the same slot as in the graph) and its caption, a relationship a neutral chip with its type, and a click on a chip selects that element for the inspector. A double click shows a long value whole. A click selects a cell, Shift-click a run of rows, Cmd-click (Ctrl-click) adds or removes a row; ⌘C copies the cell, or the rows as TSV with a header. Above the table: Copy, Export CSV and Export JSON, and, when the row limit cut the result, "Show first 1,000 rows · showing the first 1,000 of 52,310. Copy and export include the 1,000 rows kept, not all 52,310." Export writes the rows in the order shown; CSV cells read as `relate query --csv` writes them. Hiding columns, editing cells and keeping widths are not built.

  Changed on 2026-12-12 (issue #278): a zoned date-time is shown on the device's clock, in table cells and the inspector, with the device's offset and no zone name (`1 Jan 2027, 13:30 +09:00`), and the stored ISO value on hover and, in the inspector, under it. When the app cannot read the device's zone it shows the value as stored. Local date-times, dates and times are as stored; the Raw view shows what the engine returned; copying a cell copies the stored value (provisional).
- **Plan.** The operator tree with each notification and its remedy beside the query.

  Built in M1 (issue #27): the plan's status words on top (`plan with 2 operators · 1 notification · 3 ms`), the operator tree on the left and the notifications in a 320 px column on the right. Each operator row is indented by depth with a guide line, and shows its name and its details in the mono face, wrapped onto more lines when they are longer than the row (issue #269), and `est. 30`; after Profile also `rows 5 · db hits 30 · 0.053 ms`, on a line of its own under the details. An operator a notification names is marked with the warning icon, the word "Warning" and the warning colour, as the engine's plan table lists it under Warnings, whatever the notification's severity. Each notification is a card with its severity (icon and word), title, description, the operator it names and its remedy. A click on a card or a row highlights the operator with the selection background and scrolls the tree to it; a new result clears it. A remedy that is a statement (for a missing index, `CREATE INDEX relate_Person__name FOR (n:Person) ON (n.name)`) is shown as code with Copy to editor, which inserts it at the cursor on a line of its own as one edit that can be undone, and Copy; it is never run. A remedy in words has no buttons. A Run result has no plan and says "Explain or Profile the statement to see its plan." With safe mode on, Relate 1.6.0 refuses even to plan an unbounded read, so Explain of such a statement says so in the notice line.
- **History and pins.** One result at a time. History lists past statements. A result can be pinned into its own tab.

  Built in M1 (issue #29): the History section of the Query sidebar lists the database's statements, newest first, each with its first line in Fira Code, when it ran (`14:02`, or `11 Dec 14:02` on another day), how long, and the rows it returned or how it ended (`Failed`, `Stopped`, `Timed out`, each with an icon and the word in its status colour). A search field above the list matches the statement and parameter names. Clear asks "Clear 12 entries?" with Clear and Cancel. A click loads the statement, and the parameter values kept with it, into the editor; nothing runs. The history is kept per database in the settings store, at most 500 entries, and is there after a restart. Parameter names are always kept; values only when Settings, Query history, "Keep parameter values in history" is on, off by default, under the line "Values can hold secrets; names are always kept." Pin, at the right of the result tab row, moves the current rows into a tab of their own and shows it. Pinned results are tabs in a row of their own under the result tabs, each with the pin icon, the time it was pinned (`14:02`) and a close button; a tab is never cut, and its tooltip names it, `Pinned · 14:02`, with the first line of its statement (issue #310). A pin shows its statement, "Pinned at 14:02 · snapshot of 13:58", a note when that is an earlier snapshot than the one open now (a change of safe mode reads the store again), the status words, and the rows as a table. A new statement shows its own result and leaves pins as they are; closing a pin frees its rows. At most five pins: a sixth closes the oldest and says so in one line (issue #280). A plan from Explain cannot be pinned yet, and a pin reads as a table only.

  Built in M1 (issue #34): above History, the Query sidebar lists the database's labels and relationship types from the catalog the Overview loads, each with the count the Overview shows ("Counting…" until it has; a failed load says why, with Retry to read the catalog again). A label has its colour slot's dot; a type is neutral and written `→ KNOWS`. A click runs a bounded sample, ``MATCH (n:`Person`) RETURN n LIMIT 25`` or ``MATCH (a)-[r:`KNOWS`]->(b) RETURN a, r, b LIMIT 25``, under the tab's guardrails, as Run does (25 is provisional). Option-click inserts `:Person` at the editor's cursor, quoted in backticks when it needs to be, and runs nothing; the click lands in the sidebar, so it never starts a text selection in the editor. The chevron lists a label's or type's properties with their types; a click inserts the name at the cursor. Saved queries: the caption has the count and a Save button, which opens a name field under it, filled with the statement's first line, a "Keep parameter values" switch, which opens as it was at the last save, on until the person first saves with it off (issues #273, #322), and, while the switch is on, the line "Parameter values are saved with it. Values can hold secrets." With the switch off the line reads "Only the parameter names are saved." Enter or Save keeps the statement for this database in the settings store, with its parameter values, each with its type, or, with the switch off, only their names; a name that is empty, over 80 characters, or another saved statement's (case ignored) is refused with the reason. Each row shows the name and the statement's first line in Fira Code; a click loads both into the editor and the Params panel and runs nothing; a statement saved without its values lists its parameters by name, empty. Rename reuses the field; Delete asks "Delete People?" with Delete and Cancel. Until the database's preferences are read the section says "Loading saved queries…". Saved statements are per database; using one on another database is M2.
- **Styling.** Colour and caption per label, size by a property, colour by a property, relationship width and caption. Saved per database.

  Built in M1 (issue #30): labels take colour slots when a database is first shown with a graph, from its catalog: by node count, then name, and the ninth label on shares the neutral. The assignment is saved per database in the settings store and never reshuffles: a saved slot never moves, and a label seen later takes a free slot. A Style button at the end of the graph's tools row opens the style panel. At its top, a chip per label in the graph and per relationship type (`→ KNOWS`). For a label: Colour, the eight slots and the neutral (choosing a slot another label has swaps the two; a label made neutral stays neutral); Caption, Auto or a property; Size, Fixed with − and + steps (20 to 60) or a number property (the node's area grows with the value); Colour by, Label or a property. For a type: Caption, Type or a property; Width, Fixed with steps (1 to 8) or a number property. Properties come from the catalog; size and width offer only number properties. Colour by a property applies to one label at a time; while it does, the other labels keep their colours (issue #279). Text values form at most five groups, most common first, plus Other in the neutral; the groups take first the slots no other label in view uses, in slot order, then the used slots with the fewest nodes in view, so they clash with the labels as little as possible; numbers take the four steps of the amounts scale (`--h1` to `--h4`), equal parts from the smallest to the largest value in the result. The legend shows the labels, or, while a label is coloured by a property, two named parts: the label and property with each group and its count and Other, or each step's range and count and Other; then Labels, a chip per other label in view with its colour, count and eye, as in the legend of labels. Other counts the label's nodes drawn in the neutral: those in no group, and those without the property, with it null, or, on the amounts scale, without a number (issue #251); it is left out when there are none. Each change is saved at once and redraws the graph in place, keeping the viewport and moved nodes; the table's chips take the same slots.
- **Inspector for a node.** Label chip and caption, properties in key and value rows, vectors as stripes with a type line (for example `VECTOR<FLOAT32>(1536) · 16 non-zero · norm 1.00`), a note when two vector properties are identical, actions (Expand neighbours, Find similar, Edit), and the relationship list with direction and type.

  Built in M1 (issue #31): the inspector shows what is selected in the database showing, from the graph, a table chip, a legend chip or its own links. A node shows its label chips in their colours, its caption, its element id, Expand neighbours (issue #33: adds the node's neighbours to the Query graph), Find similar (M2) and Edit (M4) as disabled buttons that say on hover when they arrive, Copy as JSON and Copy Cypher (a statement that matches the node or relationship by its id, written in, with `LIMIT 1`, so it runs as pasted under safe mode; issue #277), then its properties as key and value rows drawn by type (dates, points with a locator, folded long text with Show all, vectors as stripes with their type line) each with a Copy button, and a note when two vector properties hold the same vector. Under them, its relationships grouped by type and direction (`→ LINKS 500`), each group a heading that opens and closes it, with an Expand button that adds that group's neighbours to the Query graph, at most 100 (issue #33); the first three groups open with their first 50 neighbours, each a row with the direction, the neighbour's label chip and caption, and "Show more · 450 more" reads the next 50. When a page cannot be read, a line under Show more says why, with the warning icon and the engine's words in the warning colour; the rows already read stay, and Show more tries again (issue #248). A click on a neighbour selects it and adds it, with the relationship, to the Query graph if the graph does not hold it. A node the last result holds shows at once while the rest is read. A relationship shows its type, its start and end as chips that select the node, and its properties. A label or relationship type shows its count, its properties with their types and whether they are mandatory, and its indexes and constraints, "Counting…" until the catalog loads. Several selected elements (a box on the graph, a label's nodes) show "12 selected" and a list of each element's kind and caption; a click narrows the selection to one. Nothing selected says so. While a directory store is followed live, the node or relationship shown is read again every 2 s, when the inspector shows and is not already reading, and shows the writer's changes; open groups and the pages read stay while the node has the same groups, and a group opened by hand or paged past its first page says "Out of date" under its heading while its rows are read again, to the end of the last page it read; if that fails it says why and keeps its rows (issue #271). A read again that fails leaves what is shown. A snapshot is never read again (issue #248).

## D. Editing the graph

Editing is a mode. ADR-0036, ADR-0009, ADR-0011.

- Entering edit mode takes the writer lease and changes the mode pill to `Editing`.
- Drag from a node to draw a relationship. Double-click a node to edit its properties in place. Create and delete on the canvas.
- Inspector fields become editable, with typed inputs.
- Bulk edits on a selection: set or remove a property, add or remove a label, delete.
- A staged-changes panel lists every pending change as the Cypher it will run, with parameters. Each can be removed.
- Checks run before commit: constraints, and the ontology when one is stored. A failing change is marked with the reason.
- Commit runs everything in one transaction. Discard drops the stage. When anything is deleted, "checkpoint before committing" is ticked by default.

## E. Ask in plain language

ADR-0032, ADR-0033, ADR-0034.

- A question field, the target database (or several), and the model in use.
- The trace: context loaded, each draft, each engine response from EXPLAIN, the final query. Every step can be expanded.
- The answer: rows, shown as a table or graph, and the final Cypher with a button to open it in Query.
- A statement that writes stops with an approval prompt that shows the statement.
- A line stating what is sent: schema and ontology only by default, with per-database switches for sample values and result rows.
- Follow-up questions keep the conversation. "New question" starts clean.
- The same panel is available globally from the rail. It opens on the right, in the inspector's place, from any screen. The Ask tab stays the full-size view (ADR-0032).

## F. Ontology studio

ADR-0035.

- Left: the ontology as a graph. Right: the ontology document (YAML). Both are editable and stay in step. Selecting a type in one highlights it in the other.
- Validate reports problems against the Ontology Graph Spec version the engine reports.
- Save shows a diff first. Earlier versions are kept on the device and can be restored.
- "Draft from data" produces a first ontology from what the store holds.
- Drift panel: types and properties in the ontology that the data lacks, and the reverse.

## G. Compare and query across the fleet

ADR-0039.

- Compare: a column per database. Rows for counts, labels, relationship types, indexes and constraints, with differences marked in the warning colour.
- Further comparisons: entity names in common, relationships in common, property values, vectors.
- Query across: one editor, a list of target databases, and results stacked with a database column. A store that errors or is locked reports that in its own row.
- Fleet actions: back up all, checkpoint all, apply one ontology to many.

## H. Operate

The rest of the CLI as panels. Each names the command it runs. ADR-0040.

- **Serve.** Switches for Bolt, HTTP and MCP, with ports. Bound to loopback by default. A connection string to copy. Status of each process the app started.
- **Back up and convert.** Clone to a new path, move between directory and `.rl`, convert between Parquet, JSON and Markdown.
- **Sync with Neo4j.** Pull from or push to Neo4j and Aura. Push previews its plan first: merge keys come from constraints, and labels without a key are reported.
- **Import.** CSV and Parquet, with a dry run that reports counts and the resolved schema.
- **Extensions.** Installed `relate run` packages, with a runner.
- **Limits.** The engine's size and memory limits, shown and adjustable per session.

## I. Map lens

Nodes with a point property on a basemap that ships inside the app. ADR-0021 to ADR-0025. See [basemap.md](basemap.md).

- Lens bar: the point property in use, the count shown, a size legend, and basemap state (zoom, shade on or off, lines on or off).
- Dots sized by count. With a search area drawn, dots inside are at full strength and the rest fade.
- Tools: draw a box, draw a circle (radius), draw a polygon (later), fit, select.
- A time brush under the map. It is the same filter the Time lens sets.
- A side panel: the generated Cypher, the count in the area, the top places, and flags for suspicious points (for example a place whose point is far from others with related names).
- Toggle: shade regions by count. Dots hide while shading is on.
- Toggle: lines between places, for a relationship path the user picks.
- Places that match a basemap outline by name are drawn as areas (later).

## J. Time lens

Nodes with a date, counted per day. ADR-0026.

- Lens bar: year stepper, the date property in use, and the grain: Day, Week, Month, Year.
- Year heatmap: one cell per day in weekday rows and month columns, shaded with the amounts scale. A legend from fewer to more, and the busiest day.
- A callout when a period is thin compared with its neighbours, with a button to show it.
- All-months bar chart across the whole range, with the year in view at full strength.
- Counts by weekday.
- Right panel: the date picker. A month grid where each day is shaded by how much data it holds. Day, Week, Month and Range modes. Under it, what the selected day holds.
- A relationship property over time is drawn as a sparkline.
- Selecting a day or dragging across several sets the date filter `>= $from AND < $to`.

## K. Vectors lens

A label's embeddings projected to two dimensions. ADR-0027, ADR-0028.

- Lens bar: vector property, projection (PCA), colour property, an optional date filter, and "Search by meaning".
- Legend chips: at most five groups plus Other, with counts.
- Scatter plot. Selecting a point draws lines to its nearest neighbours, which are computed on the full vectors.
- Tools: lasso, fit, select. A lasso sends its points to the graph or the table.
- Right panel: the selected node with its stripe, nearest neighbours with scores, "Show as graph", "Select neighbours", and the Cypher that Find similar runs.
- A standing note with the variance the two dimensions keep, saying positions are a rough guide.

## L. Source reader

For graphs built from documents. ADR-0030.

- Appears when the graph has the document shape: a document, chunks joined in a chain, and entities linked to chunks.
- Left: the chunk list, with how many entities each chunk produced and how similar its vector is to the open chunk.
- Middle: the chunk text with entity names highlighted. Step to the previous and next chunk.
- Right: the entities and relationships extracted from this chunk. Entities with no match in the text are listed separately.
- Compare the same chunk across extraction runs in other databases.
- Corrections go through staged edits.

## Vector pictures

Used in the inspector, tables and the Vectors lens. ADR-0019.

- **Stripe.** One column per dimension, left to right, coloured on the cyan to amber scale. Fits a property row at 16 pixels tall.
- **Quilt.** The same values in a grid (24 by 16 for 384 values, 48 by 32 for 1,536). Opens when a stripe is clicked.
- **Profile.** Dimensions grouped into 96 buckets, drawn as bars above and below zero. Two vectors overlay for comparison, with the number of shared dimensions and the similarity.
- Hover reads out the dimension index and value. Copy gives the raw array.
- Badges: sparse, all zero, not normalized, wrong dimension for the index.

Built in M1 (issue #32), in `crates/relatitor/src/ui/value_view/vector/` with the numbers in `crates/relatitor-core/src/vectors.rs`. The gallery's `vectors` section shows every part.

- A `LIST` counts as a vector when it holds at least 8 items and all are floats. A shorter list stays a list.
- Colour is symmetric around zero and ends at the 99th percentile of the non-zero magnitudes (the largest, with fewer than 100), so one outlier does not wash out the rest. Zero is the canvas colour; the stripe has a hairline frame so an all-zero vector still shows.
- Sparse: at most a quarter of the values non-zero. Not normalized: length more than 0.01 from 1. All zero replaces both. Wrong dimension needs the index's dimension, which the caller passes; the inspector and catalog issues supply it.
- Sparse and not normalized are neutral badges with an info icon; all zero and wrong dimension are warnings with a warning icon.
- Quilts other than 384 and 1,536 use the nearest 3:2 grid. Hover counts dimensions from 0.
- Values that are not finite count as 0 in the pictures and badges; Copy writes them as `null`.
- Similarity is `None` (shown as "no similarity") when either vector is all zero.
