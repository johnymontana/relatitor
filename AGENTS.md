# AGENTS.md

Guidance for coding agents, and for people, working in this repository.

## What this is

Relatitor is a Rust and GPUI workbench for [Relate](https://relatedb.ai), an embedded openCypher graph database. The desktop app opens several databases, lets you explore, query and edit one at a time, and manages recent and watched databases as a fleet. The browser viewer opens multiple local JSON snapshots read-only.

## Where things stand

**The latest published macOS alpha is 0.3.1** for Apple silicon, build [`d115d1f`](https://github.com/johnymontana/relatitor/commit/d115d1fa6f0d22013d384288d07c69ad0d65ff5a). [Download the ZIP](https://github.com/johnymontana/relatitor/releases/download/v0.3.1/Relatitor-0.3.1-macos-arm64.zip) or read the [release notes and checksum](https://github.com/johnymontana/relatitor/releases/tag/v0.3.1). The [roadmap](ROADMAP.md) separates that release from changes on `main` and open proposals.

**Check Settings → About → Build when reproducing a report.** The workspace still reports 0.3.1. The published 0.3.0 and 0.3.1 apps use settings schema 13. The [migration chain](crates/relatitor-core/src/settings/migrate.rs) adds accepted Compose matches at 14 and local Fleet review history at 15. Use the [isolated settings and secrets setup](#commands) for agent runs. See [backup and rollback](docs/release.md#testing-an-alpha-on-another-mac) before switching builds.

The feature inventory describes the desktop source build unless it names another platform. See the [released walkthrough](docs/tour.md#search-agent-contexts), [source build workflows](docs/tour.md#fleet-in-the-source-build), [evidence example](docs/agent-evidence.md) and [capture instructions](docs/tour.md#how-the-captures-were-made).

The approved design is Draft 6 (11 Dec 2026). Use the [milestones](https://github.com/johnymontana/relatitor/milestones) for individual issues and [What exists](docs/architecture.md#what-exists) for implementation details. M3–M6 work in this checkout includes Ask and ontology, staged edits, Fleet, data transfer, all six Explore lenses, Linux and the browser viewer. Check [outstanding verification](docs/architecture.md#not-yet-confirmed) before claiming platform support. The Mac still needs the rest of the hands-on input pass (#119) and a real locked-screen check (#154). Windows packaging is tracked separately in the Windows milestone.

### What the app does today

One short entry per feature, by area, with its issue. `docs/design/screens.md` has the details of each screen. "Decided" marks a choice the owner settled on 13 Dec 2026 (the "Owner decisions, 2026-12-13" comment on #324).

**Fleet**

- On empty Fleet, **Try the 2.4 example** builds three temporary databases and searches for “export API” locally. Cite D-17 on T-42, stage and discard the note and link, then reset the demo. The example uses no keys and saves no preferences or recent paths (#682).
- Fleet home lists recent paths and scans watched folders to depth four. The list reads checkpoint metadata without opening databases. A plus sign on a total means at least one count is unknown. Open sessions can supply separate label counts in the preview (#76, #77).
- [Mark reviewed](docs/tour.md#since-review) saves the previewed store’s verified checkpoint. For stores with up to 1,024 nodes it also saves all local node IDs without their properties. Larger stores get checkpoint tracking only. Since review hides unchanged checkpoints. Read additions shows up to 20 previously absent node IDs with evidence. IDs can be reused. Clear reviews also forgets missing paths (#704). Wait for the watched checkpoint in UI tests to avoid racing an independent scan (#750).
- Sort by a column or filter by name, path, status or tag. Click a row to preview a store. Checkboxes select stores or groups, Shift-click extends the selection and filtering removes hidden targets. Tags apply to checked stores or, with none checked, to the preview. Long recent and group names fit their rows and totals wrap as whole cards (#544, #545, #546).
- Tab to the Fleet table. Up and Down move the preview, Space toggles a target and Enter previews a store or folds or unfolds a group. Screen readers can identify each checkbox by context, filename and path and hear the selection count (#667).
- Compare aligns counts, properties, indexes and constraints for two to eight stores. The first readable schema is the reference. Letters identify the same stores in the schema and content views. Hover over a name for its full path (#79, #547).
- Compare marks a verified local writer as Editing in this window. Switch to database returns to that session with its staged changes intact (#672).
- Contents compares normalised names, directed relationships, typed values or vectors across at least two readable stores. Unavailable stores keep their letter and reason. Retry reads one schema for review and keeps the other mappings. Select a pair to inspect matches, differences and why a score is missing. The matrix names empty sets and ineligible vectors. Show queries includes parameters (#80, #668, #709).
- Contents suggests fields by label and mode. Each row flags missing fields and lets you accept an unobserved key. Values shows non-null and NULL counts and flags pairs that share only NULL (#710).
- Query across takes one statement and a JSON parameter object. It stacks rows by column name. Each run keeps the same letter and context name in the checklist, rows and group headings. Focus or hover over a source for its full path. Group by database shows one heading per completed read. Fold successful rows with Enter or Space. A failed read keeps one status line in either view (#674). Last run counts data rows separately from database outcomes and shows when a display limit hides rows. Error details include Copy and a bounded example for safe-mode refusals. Compare and Query across each use at most three simultaneous readers (#81, #665, #669, #673, ADR-0039).
- Query across → Copy and export reviews the completed run. Copy checked rows or all shown as TSV. Export CSV and JSON include every shown data row and separate source coverage. Paths are opt-in (#675).
- The Actions menu previews timestamped backups, checkpoints or a YAML ontology diff for each target. Confirmation rechecks each target and processes them one at a time. Close a database before a checkpoint or ontology replacement. Backups can use an open reader (#82).
- Copy ontology keeps the source, selected destination and counts visible above grouped changes or the YAML line diff. Switch targets with the arrow keys, jump to the next removal and confirm only the destinations marked Save (#711).
- Fleet supports [agent contexts](docs/design/agent-context-fleet/design.md) from 0.3.0 (PR #625). Context names can be corrected locally. Group by filename or cached, case-sensitive ontology name. Rows show each version or “No version” and flag stale checks separately (#681). Checking ontology names requires an explicit read. Compare and Query across preview the selected paths before continuing.
- Compare, Contents, Query across and Compose verify reviewed sources. File replacement can invalidate a read even if the bytes are identical. Keep failed sources visible and preserve the results from other stores (#624, #740).
- [Compose](docs/design/graph-composition/design.md) combines two to eight stores with one ontology name into a temporary read-only graph (#739, [proposed ADR-0057](docs/adr/ADR/0057-composing-stores-explicit-provenance-tagged-identity.md)). Key and unambiguous name matches are local. Review the candidate text and model before sending it for semantic suggestions, then approve matches. Agreement counts participating stores per label or relationship type. An undisputed record from a single source is an addition. A contradiction survives every threshold.
- The temporary inspector groups property values by source. Distinguish a missing field, a missing record and an excluded store. Saved copies retain `rt_sources`, `rt_status`, `rt_conflicts` and the competing edges. The full field breakdown and match explanations belong to the temporary graph (#743).
- **Conflicts** lists disputed properties and competing single-target relationships across the whole snapshot. Filtering the canvas leaves the list intact. Use the arrow keys to inspect each dispute. A changed source can make the graph stale. Recompose takes fresh snapshots (#744).
- Search contexts reads text and graph evidence locally. Review mappings per database, compare records or open a verified hit in Explore. [Search by meaning](docs/model-client.md#setting-up-fleet-context-search) requires review and sends the search text once per distinct approved OpenAI model.
- [Recorded retrievals](docs/design/screens.md#recorded-retrievals) checks up to 100 explicit event links to a record with a unique stored ID. Mappings last for that store and search. Keep missing instrumentation, a complete read with zero matches and incomplete coverage distinct. Preserve run ID types. Verify the event, edge and target before opening Explore. A citation cannot establish retrieval or compliance (#705).
- Compare records groups selected routes to the same node in one snapshot. Inspect each occurrence and choose one for citation. Separate records can share a reference (#666). Compare aligns six fields and keeps the chosen citation and task IDs with their context names beside Add clarification (#680).
- [Cited handoffs](docs/design/screens.md#copy-a-cited-handoff) belong to one context search. Add records with stored IDs, choose exact passages and fields, then review the plain text. Copy rechecks every source. Drafts stay in memory (#706).
- [Find references](docs/design/screens.md#find-references-to-a-decision) checks task citations across selected contexts. Only a verified `SUPERSEDES` link in the original decision’s store establishes replacement scope. Count each active task once and keep all paths. **Open source in graph** rechecks the original decision and **Back to search** restores the list (#749). The review is read-only. Starting a clarification directly here remains open (#707).
- Search contexts shows passages alongside a summary for every database. **Jump to match** focuses the first hit. **Show coverage** reveals field limits, indexes and setup. **Back to search** restores the focused record and scroll position (#671).
- **Text not covered** lets you filter and search omitted fields such as `Task.id` locally for one database. Earlier matches stay available (#670).
- [Add clarification](docs/design/screens.md#add-a-linked-clarification) stages a cited note and a link to a task in a different database. Select an exact passage of up to 512 characters or restore the starting excerpt (#678). For an existing link, search the destination’s string properties and assign each to one role. Proposing new types opens a separate ontology review and save (#679). Review shows both statements. Remove note and link, Undo and Commit each apply to the pair (#676).

**Shell and windows**

- One main window: title bar, rail, database header with the mode pill, tabs, a sidebar and the inspector, and a status bar along the bottom that shows the engine version (#11, ADR-0049). Window position and panel sizes are kept between runs.
- Several databases can be open at once, each with its own tab, selection and graph surface (#130). The database name in the header opens a menu to switch between them or close one (#166).
- Quit and closing the main window check all open databases, including from Fleet. After pending commits finish, review any staged changes by database, cancel or explicitly discard them all and quit (#683).
- Edit and mode-switch notices appear only on the database that issued them. Switching back restores the latest applicable message. Closing the database drops its notices (#716).
- Each graph tab of a database keeps its own zoom and pan when the user moves to another tab and back, in memory only (#165).
- A fit zooms in on a small graph as far as the whole graph still fits, up to NVL's natural size, so its captions show when there is room (#315). A layout switch or Re-run layout fits again (#314).
- Dark and light themes, following the system or pinned in Settings; `--theme` pins one for a run.
- A popover that took the focus gives it back when it closes (#185).
- Buttons, tabs, switches and text and code inputs expose accessibility information. The macOS window forwards accessibility focus to the content view (#577).

**Opening databases**

- A folder of Markdown notes or a committed vault ontology opens as a graph. An unbootstrapped vault stays read-only in memory. On every tab, Why read-only? explains the restriction and opens Back up and convert for a separate editable copy (#715). Fleet shows whether the vault is bootstrapped, and the inspector displays each note’s full body (#84).
- A Relate database opens read-only, as a snapshot: by the open dialog (⌘O, or the Open… button on the home screen), by dropping a folder or a `.rl` file on the window, from a path on the command line, and from the recents on the home screen (#17).
- The macOS bundle built from source also opens `.rl` files [from Finder](docs/design/finder-open-rl/design.md) by double-click or **Open With**. Reopening a file activates its existing session and keeps staged edits. The published 0.3.0 and 0.3.1 alphas predate this support.
- Opening a snapshot shows elapsed time. Cancel closes the pending tab and discards a late result. A long name leaves the mode visible (#565, #578).
- Recents are kept in the settings store; those whose path is gone are dropped when the list loads.
- Edit in the header takes the writer lease for one open database, with an offer to release it after 15 idle minutes. Leave edit mode returns to the previous reader. Ordinary queries remain read-only (#66).
- Staged changes are checked against constraints and the stored ontology. Constraints block commit. Previous issue, Next issue and Show in Review reveal the affected statement and mark the typed value or missing key. Overriding ontology warnings applies only to the reviewed revision (#73, #684, #687).
- Review shows the original and final typed values for each edited property. Show values expands long text locally (#688). Enter reveals a statement and its typed parameters. Page Down scrolls and Expand review gives the list more room (#677). Remove one or a group, undo or redo, copy as a script, discard after confirmation, or commit in one transaction. A delete selects the checkpoint by default (#72).
- Review can back up a directory to a new `.rl` file before a delete. Check the destination, create the copy and verify its counts before committing separately. Open backup on the receipt reads the original graph. A locked bundle offers Copy as script instead (#721).
- The latest commit receipt stays with the open database after leaving Edit. Search the affected elements, inspect a surviving target, or load its verification query after confirming any replacement of editor text and parameters (#713).
- In Edit mode, Bulk edit defaults to the selected graph or table elements, including a single search hit. Choose All filtered explicitly to edit every Explore match. The panel previews the count and sample before staging. More than 25 changes or deleting incident relationships requires confirmation (#71, #686). Confirmation and Review separate direct relationship deletes from additional incident relationships and show counts and examples by type. An incomplete count shows as unknown (#685).
- A directory store can switch to following its writer live from the mode pill (`Read-only · snapshot`, `Read-only · live`).
- A store locked by a writer offers Retry and a read-only connection to a served Relate HTTP port on 127.0.0.1, with optional keychain credentials (#78). A store in a newer format names both versions; a path with no store, or a file that is not a store, says so (#282).

**Overview**

- Headline counts, size on disk, labels and relationship types with counts, indexes by kind, constraints, and findings, each finding with Open in Query for its evidence (#18). Reload reads it all again.
- Four groups of findings cover duplicates, misplaced or missing data, index health and structure. The two-second check names skipped work, samples up to 256 nodes per label and shows example ids. Findings appear four per page. Show skipped expands the reasons for incomplete checks. Dismiss hides a finding for the current database until Restore dismissed (#98, #571).
- The schema graph draws labels as nodes and relationship types as arrows, in the labels' colours; a click shows the label or type in the inspector (#19).
- Drag the grip below the schema graph or focus it and use the arrow keys to change its height. Double-click or press Enter to reset. Each open database keeps its own height across tab switches and Reload (#541).

**Schema**

- The Schema tab lists every property of each label and relationship type, with its types and marks, and profiles one on request. Property names and observed types wrap in their columns as the inspector resizes (#697). A successful profile opens above the table. Use the row chevron to collapse or reopen it (#20, #548, #549).
- After a profile, Open in Query loads its statement and parameters into the Query tab and runs nothing (#231). Zoned date-times in a profile show on the device's clock (#294). Profiles use the timeout of the default guardrails (#350, decided).

**Query**

- Query wraps long statements by default. Use Wrap to switch to horizontal scrolling, or Expand editor to show more rows. Both controls have keyboard shortcuts (#698).
- The Cypher editor: highlighting, line numbers, bracket matching, find, undo, and the engine's syntax error underlined (#21), with completion from the schema, the functions, the procedures and the parameters (#22).
- Run, Explain and Profile under visible guardrails: a statement timeout that is always on, safe mode, a row limit that is a display limit, and the namespace (#23, ADR-0048). A guardrail pill changed for a database is kept for that database, each pill on its own (#276, #321).
- The Params panel takes String, Integer, Float, Boolean, Date, Datetime, Time, Duration, Null and JSON values (#23, #193). A Datetime with neither a zone nor an offset is local (#346, decided). With a zone name alone it uses the first occurrence of a repeated time and moves a skipped time forward by the gap, showing the adjusted value (#352, decided). Time takes a time of day, zoned with an offset or local without, in one kind (#351, decided).
- The namespace pill lists the store's namespaces and holds a read-only viewer of the engine settings (#35). The `SHOW` actions load their statement and run it.
- Results show in the Graph, Table, Plan and Raw views (#24, #25, #27, #28). Raw supports searching, folding and copying the JSON. Its actions stay within reach in narrow windows (#550). A zoned date-time shows on the device's clock, with the stored value on hover (#278).
- Right-click a node or relationship to inspect it, or in Query to expand a node, remove from view or edit a selected group in edit mode. The canvas menu fits or resets the view. One Rust description drives GPUI on macOS and the child page on Windows and Linux (#69).
- In edit mode the Query graph stages node creation, relationships to existing or new nodes, property changes and deletion (#70). Draw an edge or use Connect nodes by caption or ID. Review both ends and reverse the direction before staging (#691). On macOS, Create node offers typed rows with schema hints and required marks, or Advanced JSON. A syntax error selects the offending character and disables Stage (#689). JSON errors show the line and column in the form. The status bar confirms the staged node or relationship (#690). Edit property highlights the clicked node or relationship and opens its typed fields in the inspector. Cancel restores the prior selection (#712). The core validates a candidate stage before projecting pending changes over the original result. Discard removes that projection. The legend includes staged nodes and shows pending changes by label and relationship type. The toolbar counts visible elements and Original result keeps the query counts (#692).
- The Graph view has a legend and tools: zoom, fit, pan or select, search by caption, Expand, Remove from view, Force or Hierarchy, Re-run layout and Reset view (#24, #33). Hidden labels stay hidden across results (#281).
- Label colours come from eight slots saved per database, and the Style panel sets captions, sizes, widths and colour by a property (#30, ADR-0017).
- The Table view sorts, resizes columns, copies, and exports CSV and JSON (#25).
- The selection is cleared when a different result arrives, unless the element is in the new result; a failed statement keeps it (#320, #327, decided).
- After an edit or failed attempt, Last successful result identifies the retained rows by count, time and reason. Show Cypher reveals the original statement. Changing just a typed parameter can also show the label (#714).
- History is per database, with search and Clear. Pin moves the current rows to a separate table and clears the active Query graph. Open in Query clears stale diagnostics and keeps the inspection until another result arrives (#29, #551, #557, #559). Parameter values are kept in the history only with the Settings switch "Keep parameter values in history", off by default.
- The Query sidebar lists the labels and relationship types with counts (a click runs a bounded sample, Option-click inserts the name) and the saved queries (#34). Save has a Keep parameter values switch, which opens as it was at the last save (#273, #322).
- The Library keeps saved queries for every database: a saved statement is copied or moved into it, a library query is copied into a database, imported from or exported to versioned JSON, or exported as Cypher, and it runs on the database showing only after an `EXPLAIN` check, whose warnings, or safe mode's refusal, wait for Run anyway (#54; the check and the import limits decided, #387). A row's other actions are in its More menu (#385).

**Ask**

- Ask explains the limits of record agreement on composed graphs. The schema prompt describes field omissions without sending the inspector’s source data (#745). Generating one query from a question and running it against a group of original stores remains a proposal (#735).
- Explain in Ask opens a masked, editable copy of the failed Query attempt. Review context shows the request locally. Suggest fix sends it once. EXPLAIN checks the suggestion without running it. Replace in editor is undoable. Writes still need staged review and Commit (#723).
- Before the first question, the Ask tab offers up to three starter questions from the cached schema. Show relevant schema reveals the labels and links. Choosing a question adds it to the editable draft without sending (#722).
- The Ask tab and rail check for a saved key locally. Add API key or Choose model focuses the missing field in Settings. Back to Ask returns to the unsent question (#699).
- Review context in the Ask tab or rail shows the next request locally. Expand the question, permitted thread, schema or ontology, indexes and opted-in values. Closing keeps the draft. Only Ask or Follow up sends the request (#701).
- The Ask tab and rail panel share a conversation per open database (#61). The panel selects the target database. The question wraps and grows to six lines, then scrolls. Enter adds a line and ⌘Enter (Ctrl+Enter elsewhere) sends. Expand to tab keeps the selection and sharing switches (#700). Ask shows what leaves the device and checks up to four drafts with the engine (#59, #60). A named category such as “Mystery books” favors an exact category filter. A conflicting direct title search can trigger repair before planning (#538). Both views count displayed rows and separate earlier attempts, rejection details and repair instructions from the checked Cypher. The tab also shows a graph (#542, #543, #558, #560, #572, #573). Open in Query loads the final statement and parameters. Review in edit mode converts a supported write proposal into staged changes. Only Commit applies them (#72).

**Ontology**

- The Ontology tab shows the stored document as a graph of types and as YAML (#63). Edits in either update the other. Selecting a type reveals its YAML definition in a valid draft (#561). Validate underlines problems and lists them beside the last valid graph. The draft stays in memory until the database closes.
- Save shows changes to types, properties and YAML before confirmation. History keeps the latest 20 previous documents per database on this device. Each row shows the local date and time, name, version and changes from the stored model. Compare with current shows the full review before Confirm restore (#64, #702).
- Drift compares a validated draft with the current data. The Overview summary uses the stored ontology. Open in Query loads evidence and parameters without running it (#83).
- When no ontology is stored, Start from the schema builds a local draft. Draft from data names the model and what it will receive before sending. Both use the local schema for property types and relationship endpoints. The provider supplies descriptions. Drift distinguishes inferences in a fresh draft from discrepancies in a stored document (#574). Both produce unsaved drafts and use the same Validate and Save steps (#65, #537).

**Inspector**

- In edit mode the inspector stages typed property edits on nodes and relationships, and label changes on nodes. Revert clears one field's staged changes. Vectors stay read-only (#68).
- Remote images are off by default for each database. Settings lets the user allow previews for the active database and clear the image cache. Table cells and inspector properties show thumbnails that open a larger preview on click (#99, ADR-0029).
- The inspector shows what is selected: a node with its properties as typed values, vector pictures, and its relationships by type and direction, neighbours 50 at a time; a relationship with its two ends; a label or type with its count, properties, indexes and constraints; several elements as a list (#31, #32, #409).
- Copy value, Copy as JSON and Copy Cypher (#277, #242). Open in Query, beside Copy Cypher, loads a statement that matches the selected node or relationship into the Query tab with its id as the `$id` parameter in the Params panel (#243).
- Expand neighbours, and each group's Expand, add to the Query graph (#33).
- With a label or relationship type selected, Show on schema graph shows the Overview with it selected on the schema graph, and Open in Schema shows the Schema tab filtered to it (#252).
- On a store followed live, the inspector reads the element shown again every 2 s, as one consistent state, and marks the neighbour groups that changed (#248, #271, #308, #309).
- Find similar lists a node's nearest neighbours through a vector index on its label, with Stop, a warning for an all-zero or sparse vector, Show as graph, Select all, Compare and the statement that ran (#52).

**Explore**

- Graph and Table are always available. Map, Time, Vectors and Reader depend on the type profile (#40, #42). Hover over a disabled lens for the reason. The shared filter bar has a label picker, a date control, Add, removable chips, Clear and Show Cypher. The lens choice is remembered per database.
- The Explore actions work from the command palette wherever the focus is (#395).
- The Add control adds a text, an equals, a date or an area condition, each a removable chip: Text and Equals pick a property of the label and take a value, Equals lists the 20 commonest values, Date opens the date picker and Area the Map lens's Box, Circle and Polygon tools; a text match uses a fulltext index when one covers the property, else contains, ignoring case (#396, decided).
- The Graph lens draws a bounded sample of the chosen label's nodes, at most 1,000 (decided), on the database's graph surface, and the Table lens pages through them in the result table; both honour the shared filter and share one selection with the inspector (#337).
- The Time lens counts a label's nodes per day of a date property and draws a year heatmap with weekday rows, or bars per week, month or year; clicking a day or dragging across several sets the shared date filter (#43). The picker shows the selected day or the day where the drag ended, leaving keyboard focus in place (#694). The heatmap and date picker follow the system's first weekday on macOS, Windows and glibc Linux, falling back to Monday when unavailable (#412). On zoned date-times the shared filter uses each value's own calendar day, as the heatmap does (#411).
- The Time lens says when a period is thin compared with its neighbours, with a button to show it, and draws every month of the whole range and the counts by weekday of the year in view (#45). Show Cypher shows the statement the lens runs, the day or year counts, and Open in Query runs it (#410).
- In narrow windows the Time heatmap wraps by month and the legend and busiest day wrap below it. The Year chart spaces its labels while retaining every bar. The date picker and relationship series scroll together (#553, #564, #568, #569).
- Convert to dates in the Time lens or a profiled Schema row previews every value on a label or relationship type, then stages the dates as one group in edit mode. Invalid values stay untouched (#74, #570).
- The Time lens marks dates inferred from ISO text or integer years as “Inferred” and lists values it could not read (#336). Day selection and shared date filtering require typed dates. Under its right panel a sparkline draws a relationship property over time for the selected node. Choose series lists every date and number pair on each relationship type, with the first pair as the default (#457).
- The date picker in the filter bar, Time panel and `date-picker` gallery supports Day, Week, Month and Range by keyboard. The grid shows daily counts by shade, with a count and top values below (#44). The picker, chip and Map brush show the days included. The date popover and Show Cypher disclose the exclusive upper bound (#718).
- The Map lens draws the filter's label's WGS-84 points on the basemap as dots in the label's colour, sized by degree or a numeric property, at most 5,000 with the cap stated in words; it fades the dots outside a filter with conditions, names the points it cannot place (a Cartesian point is not on the map), shows a size legend, a tooltip on hover and a side panel with the statement, the count in view and the top places, and a click on a dot selects its node (#49). Show Cypher shows the side panel’s places statement with its parameters. Long statements wrap on screen and Copy keeps the original text (#554, #556). Open in Query runs it (#417).
- The map draws the Natural Earth basemap from tiers embedded in the app, up to zoom 8. It shows land, lakes, rivers, borders, roads and labels by zoom, with the credit and a scale bar in the system's units. The gallery's `map` section shows it too (#333, #394, #393). The [proposed ADR-0056](docs/adr/ADR/0056-map-detail.md) discusses street-level detail (#100).
- The Map lens searches by area (#50): its Box and Circle tools draw a box or a circle, moved and resized by handles, that becomes the shared filter's area, compiled to `point.withinBBox` or `point.distance` (a box across the antimeridian is split in two), and the side panel shows the count in the area, the time and which predicate ran.
- Polygon search narrows candidates by bounding box, then checks the outline locally (#95). Shade counts points by country or state and lets a region become the shared filter (#96). A name match uses an outline only when it contains the stored point. Review matches lets you preview a conflicting region on the map. Filters still use stored coordinates (#97, #693).
- Map announces the selected tool and identifies each match switch by caption, node id and candidate region. Choose Box, Circle or Polygon, then Coordinates, to set the area by keyboard (#719).
- The Map lens's time brush counts by month on a real date property of the place or of a node one relationship away. Dragging a range sets the same date chip as the calendar and Time lens, keeping the place label and other conditions (#415).
- The Map lens's Lines pill draws relationships between places as curved lines for a path the user picks from the schema (direct, or through up to two other labels), one line per pair of places, each bending to the right of its direction, its width following how many paths join the pair, at most 500 pairs with the cap stated; hover names both places and the count, and a click lists the paths behind a line (#51). Dots in the label's own colour, and lines and their ends in the first and second colours, are decided (ADR-0024).
- The Vectors lens plots a label’s vectors using cached PCA, with pan, zoom, lasso, colour groups and counts. Selecting one point searches the full vector index for its neighbours. The lens favours useful categories for colour and distinguishes visible points from the projected sample and eligible population. It reports how much variance the projection keeps (#575, #576). A selection opens in Query as a graph or table (#91, #92). Select neighbours preserves rank and numeric score in the table and exports (#695).
- Search by meaning uses the stored embedding model or asks once per database. It states that the typed text goes to OpenAI, checks the returned dimension and ranks matches through the local vector index (#93).
- The Reader lens follows document chunks in chain order and highlights extracted names in the original text. It shows the document total and keeps comparisons with other open databases active across chunk navigation. Each run separates located and unlocated entities, highlighted mentions and relationships. Tab through the details or expand unmatched stores (#717). Reader supports a saved mapping and stages link removals, name changes and merges in Edit mode (#94, #579, #580).
- Reader marks each affected chunk as Pending. Every occurrence of a renamed entity shows the change and a Review button. Source text and comparison runs use the stored extraction (#696).

**Search and the command palette**

- ⌘K (Ctrl+K on Windows and Linux) opens the command palette under the title-bar search field: every registered action, the open databases, the recents, and the labels and saved queries of the database showing (#36).
- Typing two or more characters also searches the nodes of the database showing (#53): a Nodes group lists hits by label with a snippet, and a score when they come from a fulltext index; a store with no fulltext index says so and falls back to a bounded, slower `CONTAINS` search on name-like properties. A row under each label pins the search as the Explore tab's text filter.
- Choosing a node hit opens it on the Explore tab's Graph lens, selected and in the inspector: the filter's label becomes the hit's label, the node is added to the sample when the sample does not hold it, and it is centred at zoom 1 (#420, #436, decided). Choosing another label drops it again (#437).

**Operate**

- Jump between six sections using the fixed row or its compact picker. ⇧⌘O (Ctrl+Shift+O on Windows and Linux) searches sections. Each open database keeps its position, drafts and reviews, and the row marks jobs in progress (#720).
- Serve runs the installed `relate serve` over Bolt, HTTP and MCP on 127.0.0.1 only. It shows the command, status, log and connection snippets. The app stores a generated credential in the system keychain and passes it to the child only through its environment. Stop, closing the database, quitting the app or a crash ends the child (#332, #358, #375).
- Serve defaults to read-only. Read-write requires a directory store, matching CLI version and confirmation. The child takes the writer lease and the app follows the store live with “Served read-write” in the header (ADR-0054).
- The app finds the installed `relate` CLI on `PATH`, then in the usual install folders (`~/.local/bin`, `~/.cargo/bin`, `/opt/homebrew/bin`, `/usr/local/bin`, or `%LOCALAPPDATA%\Programs\relate` on Windows, a provisional order), so the Serve panel works in an app opened from Finder, and the panel's command shows the full path of the CLI found (#460).
- Back up and convert copies the database showing to a new path, as a directory or a `.rl` file, keeping its snapshot format or converting it to Parquet, JSON or Markdown, with the embedded engine's clone; it shows the equivalent `relate clone` command and the time passed, checks the counts of the copy against the source, and never overwrites an existing path (#56).
- Sync reviews Neo4j and Aura pulls and push plans. Push uses a private copy and requires confirmation. Connections live in settings and passwords in session memory or the keychain (#86).
- Import shows samples and lets you choose a role, output name and type for each CSV or Parquet column, or skip it. The advanced header stays in sync. Check files previews the schema and counts before the installed CLI imports the reviewed copies into a new database (#85, #703).
- Extensions builds argument forms from installed command manifests and runs the reviewed command into a new verified store (#87).
- Limits and durability shows engine settings and adjusts four opening limits for local readers (#232, #88). The status bar compares the installed CLI with the engine. Upgrade and skill status remain unknown because Relate 1.6.0 returns only human-readable output for those checks.

**Settings and diagnostics**

- AI provider (#57) lets the user store, test or remove a key for OpenAI or Anthropic in the system keychain, pick a model or type its ID, and opt into samples or result rows separately for the current database.
- Durable preferences, layout, query and ontology history, and the library are in `settings.rl` (ADR-0051). Settings includes appearance, history, remote images, the AI provider, default limits, About and keyboard shortcuts from the action registry. Alternative bindings share one row per action in each scope (#36, #567).
- About, in Settings and the app menu, shows the app, engine and NVL versions, a Build row with the commit the binary was built from (`-dirty` when tracked files had changes, `unknown` when built without git) (#38, #461), the credits, and the log file's path with Copy (#462).
- The log records notices, plus a panic’s thread name and source location (#471). At startup the app rotates `relatitor.log` in the settings folder to `relatitor.log.1` past 1 MiB (#462).
- The gallery (`--gallery`) shows every colour token and component, the typed values, the vector pictures (#32), the editor, the map and the date picker.
- A debug build can open stores, run statements and put the window into other states from `RELATITOR_SHELL_START` (see the table below and `docs/start-words.md`). The Query tab shows a sample graph only when that variable asks for it.

**Platforms**

- **macOS.** The desktop app has had hands-on checks with the graph in WKWebView.
- **Windows.** The app builds and passes tests in CI. Running the WebView2 child window interactively remains unverified (#37).
- **Linux.** WebKitGTK on X11 or XWayland. The experimental tarball has automated graph checks. A hands-on input pass is outstanding (#75). See [Linux](docs/linux.md).
- **Web.** The [browser viewer](web/README.md) uses GPUI and the NVL page with Relate in a worker (#89, #90). Chrome has been tested with local JSON `.rl` snapshots. Each snapshot has its own worker, editor and graph (#755–#757). The input limit is 32 MiB per file and 64 MiB across resident snapshots. Explore covers the overview sample or the last query's nodes. Browser Fleet lists saved copies and existing OPFS stores, shows catalog facts and supports one-hop inspection (#759–#761). Query across runs one parameterized read per selected source and keeps results separate (#762, #763). Schema compares two to eight catalog observations and shows per-field coverage (#764). Model access and editing are desktop-only.
- **Live browser inspection** (#770–#783). Start with the [three-surface quickstart](web/quickstart.md), [protocol](web/protocol.md) and [test matrix](web/verification.md). Use the same Fleet controls in the embed and DevTools panel. Keep writes in the app worker and inspection read-only, gated and scoped to one grant. Test commit, rollback, trace consent, stale replies and revocation. Keep [resource budgets](web/budgets.md) and [archive restrictions](web/packages.md) in sync. Record docked DevTools and assistive technology checks separately from automation.
- **Browser Contents** (#766) compares mappings on checked open snapshots. Core owns bounded parameterized reads, typed observations, local vector scores and evidence. Opening an original in its source uses the captured row.

The macOS graph self-test covers copy, cut, paste, select all, undo and redo in page and GPUI fields using a private clipboard (#120). The external keyboard pass remains in the #119 checklist. See “Not yet confirmed” in `docs/architecture.md`.

The graph surface prototype is still in `spikes/nvl-gpui-desktop`, as a record. The app's graph surface is in `crates/relatitor/src/graph/` and `crates/relatitor/web/`.

## Read before you write

1. The issue you were given. It states the goal, the scope, what is out of scope and the acceptance criteria.
2. Every ADR the issue names, in `docs/adr/ADR/`. An accepted ADR is a constraint.
3. The design sections the issue names, in `docs/design/`. For how a screen looks, open `design/relatitor-design-brief/index.html` in a browser. Where the two differ, `docs/design/` and the ADRs win.
4. `docs/architecture.md` for where code belongs.

## Layout

```
AGENTS.md                 this file
CLAUDE.md                 points to this file
CONTRIBUTING.md           the workflow in short
README.md
ROADMAP.md                release coverage, work on main, open proposals and milestones
Cargo.toml                the workspace; gpui and wry are pinned here (ADR-0003)
rust-toolchain.toml       Rust 1.100.1
rustfmt.toml, clippy.toml formatting and lint settings
.github/
  workflows/ci.yml        CI on macOS, Windows and Linux
  workflows/web.yml       builds and tests the static viewer in Chrome and uploads it as an artifact
  workflows/release.yml   the macOS app bundle as an artifact: on a tag, by hand, and on packaging pull requests; on a tag also a draft release, a pre-release below 1.0.0
  release-notes-template.md
  ISSUE_TEMPLATE/task.md  the issue template
assets/
  basemap/                the basemap tiers (tier-a.rbt, tier-b.rbt, tier-c.rbt, RBT1, ADR-0055) and manifest.json, built from Natural Earth; see its README
  brand/                  the Relate logo and app icon; not Apache-licensed (ADR-0044)
  fonts/                  Public Sans and Fira Code, embedded in the app; SIL OFL 1.1, see its README
  geo/                    a 2-degree land mask derived from Natural Earth, for point locators; see its README
  icons/                  the icon set: stroke SVGs on a 24 px grid, drawn in the text colour
crates/
  relatitor/              the GPUI app (binary)
    build.rs, build/      embeds the web bundle, reads the NVL version and the build's commit (build/commit.rs)
    src/main.rs           arguments and the main window, the gallery or a debug mode
    src/window.rs         the main window
    src/browser.rs, browser/  read-only GPUI web viewer and lens views (#90)
    src/shell/            the main window's frame and its tabs:
      chrome.rs, pages.rs, panel.rs     title bar, rail, header, side panels, the settings page
      home.rs, home/                    Fleet home, review checkpoints, Compare, Query across, Compose and actions
      home/investigation/               context search, handoffs, decision references, recorded retrievals and clarifications
      composed.rs                      temporary compositions, stale checks, Recompose and Save as .rl
      open.rs, remote.rs                opening stores, recents and loopback HTTP
      edit.rs, edit/, graph_popup.rs    writer mode, review, validation, bulk and canvas edits
      limits.rs, provider_settings.rs, images.rs    session limits, AI and image preferences
      database_menu.rs                  the menu of open databases
      registry.rs, shortcuts.rs         the action registry, and the shortcuts section of Settings
      palette/                          the command palette and its Nodes search
      surfaces.rs                       one graph surface per open database
      status_bar.rs, about.rs           the status bar, and the About section
      start.rs                          runs the RELATITOR_SHELL_START words (debug builds)
      style.rs                          label colours and graph style per database
      inspector/                        the inspector, with Find similar (similar/)
      tabs/overview/, tabs/schema/      the Overview and Schema tabs
      tabs/query/                       the Query tab: toolbar, editor, params, namespace, sidebar (library, row menu), history and pins, views (graph, table, plan, raw)
      tabs/explore/                     shared filters and lenses including map/, time/, vectors/ and reader/
      tabs/operate/                     Serve, Back up and convert, Sync, Import, Extensions, Limits and durability
      tabs/ask.rs, tabs/ask/           Ask tab, trace, answer and global panel
      tabs/ontology.rs, tabs/ontology/   ontology studio, graph edits, review, history, drafting and drift
    src/ui/               shared components (buttons, pills, tabs, inputs, rows, popovers, context menu, virtual list and table, the code editor, typed value views, the map element, the date picker)
    src/graph/            the graph surface: web view host (macOS, Windows and Linux), bridge, keys, self-test, key probe
    src/theme/            role tokens, dark and light; the only place colours are written
    src/typography.rs, typography/, icons.rs, assets.rs   fonts, text styles, icons and embedded assets
    src/query_runner.rs, query_runner/   one pending statement polled as a GPUI task
    src/device_zone.rs    the device's time zone, read once at start
    src/build_info.rs     the app's version and the commit it was built from
    src/gallery.rs, gallery/   the theme and component gallery (--gallery) and its sections
    src/popup_probe.rs    the popup spike, kept as a debug mode (--popup-probe)
    src/settings_dir.rs   the settings folder for the run (--settings-dir, RELATITOR_SETTINGS_DIR)
    src/log_file.rs       the log file in the settings folder: notices and panic locations
    src/open_requests.rs  stores the system asks the running app to open; src/finder.rs decodes Finder's (macOS)
    src/services.rs       the secret store and the relate CLI check, as globals of the main window (RELATITOR_SECRETS)
    examples/app_icon.rs  renders the app icon into a macOS iconset, for the bundle
    web/                  the graph surface page: NVL, bridge.ts, the schema test
    tests/                bridge schema, colour literals, guarded run options, and runs of the app binary: the settings folder and the graph self-test (ignored by default)
  relatitor-web/          Wasm bindings for the browser worker (#89)
  relatitor-core/         logic with no UI dependency (library, ADR-0004)
    src/engine.rs, engine/   the Relate engine behind a trait; engine/convert.rs reads engine results
    src/session.rs, session/ open a store, run and explain statements on a session thread
    src/edit.rs, edit/      per-editor staging, typed statements, undo/redo and transactional commits (#67)
    src/result.rs, result/   the typed result model: values, result sets, plans, notifications, table sort and export
    src/cypher.rs, cypher/   Cypher for the editor: the highlighting tokenizer, bracket matching, error positions, completion, quoting names
    src/ask.rs, ask/         the Ask context and per-database switches (#59), then draft, explain, repair and run reads (#60)
    src/catalog.rs, catalog/ the schema catalog, cold reads, findings, the schema graph's patterns, property profiles
    src/ontology.rs, ontology/, engine/ontology.rs   ontology documents, validation and one confirmed edit (#62), graph editing and YAML highlighting (#63), review and restore (#64), schema and model drafts (#65)
    src/query.rs, query/     the Query tab without UI: requests, guardrails, params, history, saved queries, the library, samples, SHOW, the Raw view's JSON
    src/fleet.rs, fleet/     discovery, metadata, watches, tags, comparison, cross-store reads and maintenance
    src/fleet/compose/        source identity, matching, field evidence, conflicts and temporary graph creation
    src/fleet/impact.rs, src/fleet/retrievals.rs, src/fleet/review.rs   task citations, run events and review baselines
    src/inspect.rs, inspect/ what the inspector reads: a node, a relationship, a label or type, neighbours, expand, Find similar
    src/graph/               the graph model Rust owns, results and the schema as graphs, exploring, style, and the bridge messages
    src/model.rs, model/     streaming Anthropic and OpenAI clients, OpenAI embeddings and recorded replies (#58)
    src/vectors.rs           numbers for the vector pictures
    src/geo.rs               the land mask for point locators
    src/about.rs             names, versions and credits for About
    src/settings/            the settings store (settings.rl, its graph model, migrations, writer thread), and the keychain for secrets
    src/shell.rs, shell/     the shell's route, workspace and layout, the command palette's ranking, the start words' parser, without UI
    src/search.rs, search/   node search for the command palette: fulltext indexes, or a bounded CONTAINS fallback
    src/explore/             the Explore lenses without UI: the type profiler and its cache (#40), the filter compiler and conditions (#41, #396), the frame (#42), the Graph and Table reads (#337), the Time lens (#43, #45, #336), the date picker's grid and ranges (#44), the Map lens's places, areas, lines and date paths (#49, #50, #51, #415)
                             projections, vector plots and semantic search, document chains and Reader, polygon tests
    src/basemap/             the basemap without UI: the RBT1 tier reader (#357, ADR-0055), the Web Mercator projection and viewport (#48), and tiers by zoom, culling, simplifying, borders, labels and the scale bar (#333)
    src/cli/                 the installed relate CLI as a subprocess: find it (PATH, then install folders), check its version, run it, supervise long-running children, end them when the app dies (guard/) (ADR-0046, ADR-0053)
    src/serve.rs, serve/     serving a database with relate serve: the plan and its checks, the command with the credential in RELATE_AUTH, the credential, ports, readiness, snippets (#332)
    src/operate/             clone, import mappings, Neo4j sync and extension commands
    src/images.rs, images/    opt-in thumbnail fetching and caching
    src/viewer.rs, vault.rs   browser support and Markdown vault handling
    examples/build_fixtures.rs  builds fixtures/out with the embedded engine
    tests/                engine spike, sessions, results, settings, fixtures, the UI-dependency check, one file per feature (catalog, query, inspector, explore lenses, map, time, search, serve, clone, …), the CLI runner against a stub CLI (tests/stub/), the basemap reader against a sample tier (tests/data/basemap/) and every committed tier
web/                      static viewer, worker, packaging and browser tests (#89, #90)
docs/
  agent-evidence.md       worked example of decision, task and retrieval records
  architecture.md         crates, layers, the bridge, the Ask loop
  linux.md                X11 and XWayland installation, packaging and checks
  model-client.md         provider requests, recorded tests and opt-in live OpenAI checks
  adr/                    decision records: a Relate markdown vault
    ADR/NNNN-slug.md      one decision each
    Area/                 the areas decisions belong to
  release.md              how the macOS bundle is built, signed and released
  releases/               versioned release notes, starting with 0.3.0
  start-words.md          the words of RELATITOR_SHELL_START, one line each, by area
  tour.md                 the app in pictures, area by area, and how the pictures are made
  screenshots/            the pictures the README and the tour show
  design/
    screens.md            every screen, in words
    tokens.md             colours, themes, fonts
    basemap.md            Natural Earth layers, zooms, tiers
    user-stories.md       stories by id
    cli-map.md            Relate command to app feature
design/
  relatitor-design-brief/ the illustrated brief: one HTML page of mockups, both themes
fixtures/
  README.md               what each fixture holds, and how tests find them
  src/                    Cypher and ontology sources of the test fixtures
  out/                    built fixtures (ignored by git)
packaging/
  macos/                  the Info.plist template and signing entitlements of the app bundle
scripts/
  basemap/                the basemap pipeline: fetch and check the Natural Earth sources, build the tiers with mapshaper, convert to RBT1, write the manifest; its own npm package
  build-fixtures.sh       builds fixtures/out with the embedded engine
  derive-land-mask.py     derives assets/geo/land-mask.txt from Natural Earth countries
  package-macos.sh        builds dist/Relatitor.app and its zip (docs/release.md)
  package-linux.sh        builds the Linux tarball (docs/linux.md)
  linux-graph-smoke.sh    runs the packaged graph self-test on X11 and XWayland
spikes/
  basemap-format/         the basemap tier format spike (issue #46, ADR-0055); its own Rust crate and npm package
  nvl-gpui-desktop/       the graph surface prototype (GPUI + wry + NVL)
LICENSE                   Apache 2.0
```

The spikes live outside the workspace. Build each from its own folder.

## Working an issue

- One issue per pull request. Name the issue in the description with `Closes #N`.
- Stay inside the issue's scope. If the work needs something the issue excludes, stop and say so in the pull request or the issue.
- Meet every acceptance criterion, or state which one you did not meet and why.
- Add tests with the change. Core logic gets unit tests. Anything visible is checked in both themes.
- Report what you ran and what happened. If a test fails or a step was skipped, say so.

## Rules that come from decisions

- **Decisions.** Do not contradict an accepted ADR. If one is wrong or out of date, propose a new ADR that supersedes it, as its own pull request. See `docs/adr/README.md` for the format. Take the next free number and never reuse one.
- **The ADR vault is read-only to tools.** Query it with `--read-only`. Never open it for writing, so that Relate does not write a manifest into it. Add or change ADRs by editing markdown files.
- **Crate boundary.** `relatitor-core` has no dependency on GPUI or any windowing crate (ADR-0004). UI code never builds Cypher strings. It asks the core.
- **Cypher.** Values always go in as parameters, never by string interpolation. Text copied for the person to paste elsewhere (the inspector's Copy Cypher) may carry an integer element id that the core formats; every statement the app runs still takes values as parameters.
- **Read-only by default.** A database opens as a read-only snapshot. Listing databases never opens them. Use edit mode for a writer lease (ADR-0006). A confirmed ontology replacement or Fleet checkpoint uses a short, dedicated edit lease. For read-write Serve, the child process holds the lease (ADR-0054).
- **The graph surface.** Rust owns the graph and the page is a view (ADR-0009). Bindings for plain keys are scoped to GPUI focus (ADR-0010). One graph surface per open database, shared by its tabs; closing the database drops it (ADR-0047).
- **Colour.** Components use role tokens, never a brand colour or a hex value (ADR-0016). Label colours come from the eight slots in order (ADR-0017). Status colours carry an icon or a word.
- **Serve.** Bind to loopback. Never expose unauthenticated Bolt beyond loopback (ADR-0040).
- **AI features.** Default database context is the stored ontology or inferred schema plus index metadata (ADR-0033). Samples and previous result rows require separate per-database opt-ins. Ask includes the question and thread, and can return a draft and planning diagnostics for repair. Ontology drafting never sends result rows. Search by meaning sends the typed text to OpenAI for embedding and searches locally. Keep app credentials in the system keychain through `Secrets`. Never persist keys in settings, logs or screenshots (ADR-0034).
- **Every action maps to Relate** (ADR-0007). If you add an action, add its row to `docs/design/cli-map.md`.
- **Actions.** An issue that adds an action registers it in `crates/relatitor/src/shell/registry.rs` (its own provider function, one line in `PROVIDERS`) and adds its row to `docs/design/cli-map.md` in the same pull request (ADR-0050). An action that runs nothing in Relate goes in the app-only table at the end of that file; a test fails if a registered action has no row. Plain-key shortcuts need a key context, and registration rejects one without (ADR-0010). Key bindings come from the registry, not from a hand-written list.
- **Engine crates.** `relate`, `relate-storage`, `relate-model`, `relate-ontology` and `relate-parser` are pinned to `=1.6.0` and move together. An engine upgrade is its own pull request: it updates `ENGINE_VERSION` by hand and re-runs the tests that match engine message text (ADR-0045).
- **Features with no engine crate.** Serve, import, Neo4j pull and push, extensions and supported version checks run the installed `relate` CLI as a subprocess, behind a small trait in the core (ADR-0046). Check `relate --version` against the engine version and report a mismatch. Read only machine output (`--json`, `--mode envelope`), never screen text. Pass values as arguments, never interpolated. Serve binds to loopback only.
- **Settings.** Desktop settings, preferences, saved queries and history live in one Relate store, `settings.rl` in the settings folder. Use `relatitor_core::settings::SettingsStore` (ADR-0051). No JSON settings file is read or written. New settings data is added to its graph model and migration chain in `crates/relatitor-core/src/settings/`, with statements as constants and values as parameters. Never put a secret in it (ADR-0034).
- **Guardrails.** The row limit is a display limit ("Show first N rows"); never present it as protection. A statement timeout is always on; the user can change its length, not remove it (ADR-0048).

## Toolchain

- Rust 1.100.1, pinned by `rust-toolchain.toml`. gpui 0.3.0 does not build on Rust 1.97.
- gpui 0.3.0, wry 0.58.2, NVL 2.1.2. Do not upgrade these in passing (ADR-0003).
- The Relate engine crates, `=1.6.0` (ADR-0045), in `crates/relatitor-core/Cargo.toml`.
- Node and npm build and test the graph bundle and browser viewer, and rebuild the basemap tiers. See `web/README.md` for the Wasm toolchain and Chrome checks. CI uses Node 22. npm fetches TypeScript and esbuild, pinned in `crates/relatitor/web/package.json`, and mapshaper 0.8.22, pinned in `scripts/basemap/package.json` (install it with `npm ci --ignore-scripts`).
- The `relate` CLI, to query the ADR vault and for the fixture checks that compare with it. The fixtures themselves are built with the embedded engine. Check `relate --version` first. The design was verified against v1.6.0.

## Commands

The workspace, from the repository root:

```sh
(cd crates/relatitor/web && npm ci && npm run build)  # required before building the desktop app
(cd crates/relatitor/web && npm test)                  # the page's half of the bridge schema check: tsc, then node --test
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo build --workspace --locked
scripts/build-fixtures.sh                              # recreates fixtures/out/ with the embedded engine (fixtures/README.md)
RELATITOR_REQUIRE_FIXTURES=1 cargo test --workspace --locked
```

For basemap or packaging work, choose the relevant commands below. The committed basemap tiers are sufficient for a normal build.

```sh
scripts/basemap/fetch.sh --verify                      # check the Natural Earth sources in assets/basemap/source/ against their SHA-256; downloads nothing
scripts/basemap/build-all.sh                           # rebuild assets/basemap/ (tiers and manifest) from those sources; needs `npm ci --ignore-scripts` in scripts/basemap; no network
(cd scripts/basemap && npm test)                       # the pipeline's own tests: the converter against the spike's bytes, fetch.sh --verify; no data needed
scripts/package-linux.sh                               # Linux tarball and runtime dependencies in docs/linux.md
scripts/package-macos.sh                               # macOS: dist/Relatitor.app and its zip, signed ad-hoc unless the signing variables are set (docs/release.md)
```

Manual checks and agent runs always use a temporary settings folder. Pass `--settings-dir <folder>` or set `RELATITOR_SETTINGS_DIR` for the shell session. The flag takes precedence. A settings folder alone does not isolate the keychain. In a POSIX shell, run the two exports before choosing a debug example or probe below.

```sh
RELATITOR_SETTINGS_DIR="$(mktemp -d)" || exit 1
export RELATITOR_SETTINGS_DIR
export RELATITOR_SECRETS=memory
cargo run -p relatitor                                 # open the app window
cargo run -p relatitor -- fixtures/out/basic.rl         # open a fixture read-only
cargo run -p relatitor -- --theme dark                 # pin a theme for this run (auto, dark, light)
cargo run -p relatitor -- --gallery                    # show the component gallery
cargo run -p relatitor -- --gallery buttons            # one section, an unknown name lists the sections
RELATITOR_SHELL_START=compose-demo cargo run --locked -p relatitor  # three temporary stores, no provider call
```

For changes to multi-agent review, start with the relevant [Fleet tests](crates/relatitor-core/tests/) and the desktop flows in [home/tests](crates/relatitor/src/shell/home/tests/). These focused commands complement the full workspace checks above.

```sh
cargo test --locked -p relatitor-core --test compose --test compose_semantic --test fleet_handoff --test fleet_impact --test fleet_retrievals --test fleet_review --test fleet_preferences
cargo test --locked -p relatitor --bin relatitor -- fleet_context_search_ui fleet_review home::tests::compose
```

The macOS probes need an unlocked GUI session. The graph self-test also runs on Linux, including in the virtual displays set up by `scripts/linux-graph-smoke.sh`. Only the macOS host runs the AppKit keyboard stages.

```sh
cargo run -p relatitor -- --selftest                   # graph surface self-test: prints SELFTEST lines, then SELFTEST PASS, exits 0
cargo run -p relatitor -- --selftest --selftest-timeout 8 --selftest-sabotage  # must time out: exit 2
cargo test -p relatitor --test graph_selftest -- --ignored --test-threads=1  # both runs above, as tests
cargo run -p relatitor -- --key-probe                  # keyboard probe for a person: what GPUI and the graph page each receive (ADR-0010)
cargo run -p relatitor -- --popup-probe                # popups over the graph (ADR-0011): prints PROBE lines, ends with DONE, exits 0
cargo run -p relatitor -- --popup-probe --popup-probe-shots DIR  # the same, saving captures of the probe window to DIR
cargo run -p relatitor -- --popup-probe-manual         # the probe window for a person to drive; logs which side got each click and key
```

`--selftest-allow-drag-fallback` makes the self-test accept NVL's API fallback when the real drag handler does not fire. A bad argument prints the full usage and exits 2.

The self-test and the popup probe drive the window with events made inside the app, not with a real keyboard or pointer. The self-test's keyboard stages need its window to be the key window, so before any stage it activates the app and waits up to 3 s for its window to become key; another app in front at the start is fine. If another app takes the front during the run, the self-test takes it back, up to three times. With the screen locked, or the session not on the console, it stops at once with exit 12 and opens no window; when the window cannot become key, or loses it a fourth time, it stops with exit 13 (issue #122). The popup probe exits 1 when it cannot run and 2 after 180 s. Its findings are reported, not judged: a finding that is not as needed still ends in exit 0, so read the `PROBE check` and `summary` lines.

Environment variables:

| Variable | Effect |
|---|---|
| `RELATITOR_SHELL_START=query,ask-panel` | Debug builds only. Words, separated by `,`, that put the main window into a state, for checking screens by eye without a pointer or keyboard. Every word, by area, and what it prints are in `docs/start-words.md`; use `--settings-dir` |
| `RELATITOR_GALLERY_MEASURE=1` | The gallery's `lists` section (debug builds only) starts "Measure scrolling" as soon as it is drawn, and prints `LISTS frame_ms p50=.. p95=.. max=..` when done. The `map` section, when shown, runs a scripted pan at world view, a pan at zoom 6 and a zoom from 0 to 8, in debug and release builds, and prints `MAP frame_ms zoom=<z> p50=.. p95=.. max=..` per phase. In debug builds, `RELATITOR_GALLERY_MAP_VIEW=world`, `europe`, `portugal` or `bay-area` starts the `map` section on that view, for captures |
| `RELATITOR_BLESS=1` | Rewrites `crates/relatitor/web/test/bridge-samples.json` when running `cargo test -p relatitor --test bridge_schema` |
| `RELATITOR_LIVE_OPENAI=1` | Opts the explicitly selected, ignored `model_live` tests into billable calls. Only those tests read `OPENAI_API_KEY` from the ignored root `.env` into memory. See [Model client](docs/model-client.md#verification) for the synthetic prompts and individual commands. Ordinary checks need no provider key. |
| `RELATITOR_REQUIRE_FIXTURES=1` | A missing fixture fails a test instead of skipping it. CI sets it |
| `RELATITOR_REQUIRE_RELATE_CLI=1` | A missing `relate` CLI fails the checks that compare with the CLI instead of skipping them |
| `RELATITOR_SETTINGS_DIR=/tmp/rt-settings` | Keeps settings in this folder for the run, as `--settings-dir` does; the flag wins when both are given. An empty value is ignored |
| `RELATITOR_SECRETS=memory` | Debug builds only. Keeps secrets, such as the Serve panel's credential, in memory for the run instead of the system keychain, so checks by hand and agent runs never touch the real keychain. The start word `serve-start` runs only with it. Release builds ignore it |

Two more variables are set by `crates/relatitor/build.rs` for the compiler and are not for the user to set: `RELATITOR_BUILD_COMMIT` (the commit About's Build row shows) and `RELATITOR_NVL_VERSION`.

The graph surface page lives in `crates/relatitor/web/`. npm fetches the pinned NVL packages and esbuild, and `npm run build` writes `crates/relatitor/web/dist/index.html` and `crates/relatitor/web/dist/nvl-bundle.js`, which `build.rs` embeds on every desktop platform. The bundle, `dist/` and `node_modules/` are never committed. `build.rs` stops the build with a message if the bundle is missing; rebuild it after changing `crates/relatitor/web/src/`. The Linux job runs the graph self-test on virtual displays. The macOS self-test still needs a desktop session. Its exit codes are listed in `crates/relatitor/src/graph/selftest.rs`.

Running the app writes `settings.rl`, a single-file Relate store, in the settings folder. By default that is the platform config folder: `~/Library/Application Support/Relatitor/` on macOS, `$XDG_CONFIG_HOME/relatitor/` (by default `~/.config/relatitor/`) on Linux, `%APPDATA%\Relatitor\config\` on Windows. `--settings-dir <folder>` or `RELATITOR_SETTINGS_DIR` moves it to another folder for the run; both name a folder, never a file, and the keychain is not affected. The folder is chosen once at start (`crates/relatitor/src/settings_dir.rs`), and every path that reads or writes settings takes its store from there. The main window saves its position and panel sizes there when they change and on quit, and a theme chosen in Settings or the gallery is saved too. `--theme` is not saved. The store is read once before the first window opens; saves are queued and written on the store's own thread, which takes the writer lease only for each save. At start the app prints to standard error how long after launch the layout was known, and the store's notice if it could not be used: held by another process, written by a newer app or engine (left untouched, nothing saved), or damaged (moved aside as `settings.rl.corrupt-<seconds>`). The `relate` CLI can read the store with `--read-only` while the app is not saving. Tests do not write to the real folder: core tests use `SettingsStore::at` or `SettingsStore::open_with` on a temporary folder, and app tests use `theme::init_for_tests` and a shell with no settings store or one in a temporary folder. The ignored graph self-test runs the app binary, which still opens its log and reads the saved theme. Set `RELATITOR_SETTINGS_DIR` for that test. `cargo test -p relatitor --test settings_dir -- --ignored --test-threads=1` runs it with the override and checks that the real folder is unchanged. If you run the main window without `--settings-dir`, it changes your own settings store. Every run, the self-test and the probes included, appends a start line (time, version, build commit, OS, architecture) and each `relatitor:` notice to `relatitor.log` in the settings folder of the run. A panic adds only the thread and source location (#471). Keep secrets, statement text and parameter values out of the log. A test in `crates/relatitor/src/log_file.rs` lists the files allowed to write notices.

Build output and git worktrees. Each worktree should have its own cargo target folder, which is what cargo does by default (`target/` in the worktree). A target folder shared between worktrees, through `CARGO_TARGET_DIR` or a `build.target-dir` setting, can link a crate built from another worktree. Tests then give wrong results, and tests that embed a path at compile time (`env!("CARGO_MANIFEST_DIR")`, used by the bridge schema, colour, fixture and font tests) fail once that worktree is removed. Use a target folder per worktree, or run `cargo clean -p relatitor-core -p relatitor -p relatitor-web` first.

The bridge messages between Rust and the page are defined twice, as serde types in `crates/relatitor-core/src/graph/bridge.rs` and as TypeScript types in `crates/relatitor/web/src/bridge.ts`, with a version number the page reports at ready. `crates/relatitor/web/test/bridge-samples.json` holds one sample of every message, written by Rust: `cargo test` fails when it is out of date, and `npm test` fails when the TypeScript schema does not match it. After changing a message on purpose, change both files, bump `BRIDGE_VERSION` in both, then run `RELATITOR_BLESS=1 cargo test -p relatitor --test bridge_schema` and `npm test --prefix crates/relatitor/web`.

Colours come only from `crates/relatitor/src/theme/`. `crates/relatitor/tests/colour_literals.rs` fails if any of these appears anywhere else in the app crate (ADR-0016): a hex colour (`#` and six or eight digits, a `0x` integer of six or eight digits, or a whole string literal such as `"#fff"` or `"#0a6f"`); a `rgb(`, `rgba(` or `hsla(` call; or a call to one of gpui's named colours, such as `black()`, `white()`, `red()` or `transparent_black()`, outside comments and strings. Issue numbers such as #121 are not colours.

CI (`.github/workflows/ci.yml`) runs for every pull request and every push to `main`. Each desktop job first builds the web bundle and runs `npm test`. Then, on macOS, Windows and Linux, it runs the format, clippy, build and test commands, with `--locked` and the toolchain from `rust-toolchain.toml`. Before the tests it builds the fixtures with the embedded engine (`cargo run -p relatitor-core --example build_fixtures`), and the tests run with `RELATITOR_REQUIRE_FIXTURES=1`, so fixture tests run on all three platforms and a missing fixture fails. The `relate` CLI is not installed there, so a check that needs the CLI must skip with a clear message when it is missing; anything else that must be covered builds its own store with the embedded engine. The Linux job also unpacks a debug tarball and runs the graph self-test on Xvfb and on Weston with XWayland.

The separate [Web viewer workflow](.github/workflows/web.yml) runs on relevant pull requests and pushes to `main`. It checks all three crates for `wasm32-unknown-unknown`, builds the worker and GPUI viewer, runs Chrome tests and uploads the viewer archive as `relatitor-web-viewer`, with the SDK, embed loader and build inventory as [separate artifacts](web/packages.md). Follow [the browser build and test instructions](web/README.md#build-and-run) for the local equivalent.

`cargo test` includes `crates/relatitor-core/tests/no_ui_dependencies.rs`. It runs `cargo tree` on the core crate and fails if gpui, wry or a windowing crate appears in its dependency tree (ADR-0004).

The prototype:

```sh
cd spikes/nvl-gpui-desktop
cd web && npm ci && npm run build && cd ..
cargo run                  # macOS, native host
cargo run -- --selftest    # prints SELFTEST PASS and exits 0
```

The decision log:

```sh
relate query "MATCH (a:ADR) RETURN a.id, a.title, a.status ORDER BY a.number" -d docs/adr --read-only
```

## Data

- Sample databases are not in the repository. Tests use small fixtures that a script builds with the embedded engine: run `scripts/build-fixtures.sh`, and see `fixtures/README.md` for what each fixture holds and how tests find them.
- CI builds the fixtures the same way before the tests and requires them, so fixture tests run on macOS, Windows and Linux. Locally they skip with a message until you build the fixtures.
- Most core tests need no fixture: they build stores in a temporary folder or in memory.
- Never write to a database you did not create for the test. Copy it first.
- Never commit a database or an API key.
- For documentation captures, use the [tour workflow](docs/tour.md#how-the-captures-were-made). Keep the README and tour on the same PNGs in `docs/screenshots/`. Check that jobs have completed, statements match captions and window contents contain no private paths, account details or credentials. Label recorded replies and any older captures explicitly.
- Brand files: only those in `assets/brand/` are committed (ADR-0044). Do not edit them, and do not add other files from the brand kit.

## What is not in the repository

- The NVL bundle. It is fetched by npm at build time. NVL's licence allows use only with Neo4j products, and Neo4j has given permission for its use in Relatitor. That permission does not extend to other projects.
- The Relate brand kit. Only the logo and app icon files the app needs are committed, in `assets/brand/` (ADR-0044). The rest of the kit is not. The mascot appears only inside the published design brief, which is frozen at Draft 6, as inline SVG; the app never uses it (ADR-0044). The Apache 2.0 licence does not cover the Relate name, logo or mascot (ADR-0043), and `assets/brand/README.md` gives the usage rules.
- Natural Earth source downloads. `scripts/basemap/fetch.sh` fetches the 40 approved files into `assets/basemap/source/` (git-ignored) and checks each against `scripts/basemap/SHA256SUMS`. The tiers built from them are committed in `assets/basemap/`.
- Built fixtures (`fixtures/out/`), the desktop graph bundle (`crates/relatitor/web/dist/`), the browser viewer (`web/dist/`) and `node_modules/`. Each is built locally.
- The app bundle, its icon and its zip (`dist/`), made by `scripts/package-macos.sh`. Signing credentials are repository secrets that only the owner adds; never create, ask for or handle them (`docs/release.md`).
