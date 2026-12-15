# A tour of Relatitor

[Download v0.3.0 Alpha for macOS (Apple silicon, ZIP)](https://github.com/johnymontana/relatitor/releases/download/v0.3.0/Relatitor-0.3.0-macos-arm64.zip) · [Release notes](https://github.com/johnymontana/relatitor/releases/tag/v0.3.0)

Which topics do articles about California, Florida and Texas have in common? Start in **Fleet** with three small graphs, then open the full New York Times popular-articles archive to see what the extracts leave out. The [agent context walkthrough](#search-agent-contexts) covers the new Fleet features in 0.3.0. The other desktop and Chrome screenshots show 0.2.1. See the [capture notes](#how-the-captures-were-made) for the datasets and recorded model responses.

| Follow a workflow | Jump to a screen |
|---|---|
| Work across databases | [Fleet](#fleet) · [Compare schemas](#compare-schemas) · [Compare contents](#compare-contents) · [Query across](#query-across) · [Fleet actions](#fleet-actions) |
| Investigate agent records | [Search contexts](#search-agent-contexts) · [Trace a claim](#follow-a-claim-to-its-source) · [Compare evidence](#compare-the-evidence) · [Add a linked clarification](#add-a-linked-clarification) |
| Get to know a database | [Open and switch](#open-and-switch-databases) · [Markdown vaults](#markdown-vaults) · [Overview](#overview) · [Schema](#schema) |
| Investigate a question | [Query](#query) · [Inspector](#inspector) · [Search](#search) · [Ask](#ask) · [Ontology](#ontology) |
| Explore and change data | [Graph and Table](#explore) · [Time](#time) · [Map](#map) · [Vectors](#vectors) · [Reader](#reader) · [Editing](#editing) |
| Manage a store | [Operate](#operate) · [Import](#import) · [Browser viewer](#browser-viewer) · [Settings](#settings) |

## Fleet

Choose **Watch folder…** on the home screen. Fleet finds stores within four levels of that folder and also lists databases you opened recently. It reads checkpoint metadata without opening each database. **Watched folders** lists the locations and lets you stop watching one.

Here, seven databases include the full archive, three state extracts, two versions of a document graph and a Markdown vault. Each state extract contains the twelve most recent articles tagged with both that state and Global Warming, plus their related topics, places, organisations and people.

![Fleet shows one watched folder, a group named headlines and three checked extracts tagged Climate. The preview shows the unselected full archive.](screenshots/fleet-home.png)

**Click a row to preview it. Check a box to include it in an action.** The preview above shows the archive, but only the three extracts are checked. Shift-click extends a selection. Check a group to include its members. Collapsing the group keeps them selected. Filtering a row out removes it from the selection.

- **Find a store.** Sort by a column or filter by name, path, status or tag. Use **Add tag** on the selection, or on the preview if no boxes are checked. Fleet groups related filenames such as `headlines-fixed.rl` and `headlines-inferred.rl`.
- **Read the totals.** The cards cover the whole fleet. A trailing **+** means some measurements are missing. JSON and Markdown checkpoints lack counts, so **Unknown** does not mean zero. An open session can supply separate label counts in the preview.
- **Check availability.** A writer can hold a store while Fleet displays its last checkpoint. If opening it fails because it is locked, retry or connect read-only to a local Relate HTTP endpoint if one is running.

### Compare schemas

Check two to eight stores and choose **Compare**. In 0.3.0, review the paths and choose **Start comparison**. Each column starts with checkpoint facts and fills in as its read-only snapshot loads. The first readable schema is the reference. Letters identify the same stores throughout the comparison. Hover over a name for the full path.

![Compare schemas uses California as A, Florida as B and Texas as C. All have twelve Article nodes, but their counts for Geo, Topic and ABOUT_GEO differ.](screenshots/fleet-compare.png)

All three extracts have the same Article properties. Texas has 35 places and California has 18. Use **Only differences** to skip the matching rows, **Only labels** to concentrate on nodes or **Only catalog** to compare indexes and constraints. A locked column stays visible and is excluded from the differences.

### Compare contents

Do those graphs describe the same topics? Open **Contents**, choose **Names** and set the label to `Topic` and the name property to `name` for each store. Click **Compare**, then select a pair in the matrix. The mappings can differ between databases.

![The selected California and Florida pair shares 31 names. The detail lists topics found on both sides and those found only on the left or right.](screenshots/fleet-contents.png)

California and Florida have **31 topics in common out of 98 distinct names**, or 31.6%. California and Texas share 40 of 107, or 37.4%. Click **Shared**, **Left only** or **Right only** to see the names behind a score. **Show queries** reveals the statements and parameters used for each database.

The matrix compares pairs. Cross-check the two **Shared** lists for California and you’ll find **22 topics in all three extracts**, including Floods, Homeowners Insurance and Wildfires. Drought appears only in the California extract.

| Mode | What the comparison measures |
|---|---|
| Names | Distinct names shared by both stores divided by the names in either. Case and repeated whitespace are normalised. |
| Relationships | Overlap of directed triples using the two endpoint names and the relationship type. Both endpoints must have the mapped label. |
| Values | Overlap of distinct typed property values, with frequencies. Missing values count as null. |
| Vectors | Mean similarity for matching names, using `(cosine + 1) / 2`. Duplicate names, unequal dimensions and zero vectors cannot form a comparable pair. |

### Query across

Go back to Fleet with the three extracts selected. Choose **Query across**. In 0.3.0, review the paths and choose **Open query editor**. Enter this statement, set **Params · JSON** to `{"top":3}` and click **Run on 3**. Switch on **Group by database**.

```cypher
MATCH (a:Article)
RETURN a.section AS section, count(*) AS articles
ORDER BY articles DESC, section LIMIT $top
```

![Eight result rows grouped by source. Climate leads with six articles in California, seven in Florida and five in Texas.](screenshots/fleet-across.png)

The limit applies separately to each database. Florida has just two sections, so the result has eight rows. Each store gets a fresh read-only snapshot with the default guardrails. Up to three reads run at once. Relatitor stacks rows by column name and keeps their source. It performs no cross-store joins. A failure gets its own row and leaves the other results available.

### Fleet actions

Choose **Actions…** with the same three boxes checked. For **Back up**, choose a folder outside the selected stores. Review the timestamped destinations before confirming. Each finished copy is checked against its source.

| Review the destination paths | Check the outcome for each store |
|---|---|
| ![Three timestamped backup paths await confirmation.](screenshots/fleet-actions.png) | ![Three backups completed with matching counts. None were skipped or failed.](screenshots/fleet-completed.png) |

**Checkpoint** and **Copy ontology** need a writer lease. Close the target databases first. The checkpoint preview below explains why California will be skipped while it is open. For an ontology, choose a YAML file and inspect the diff for each target. Saving the document leaves graph constraints unchanged.

| A checkpoint with one open database | A proposed ontology for three closed databases |
|---|---|
| ![California is still open. Confirm checkpoint applies to Florida and Texas only.](screenshots/fleet-checkpoint.png) | ![The review lists the Article type and its three properties with a YAML diff per target.](screenshots/fleet-ontology.png) |

Confirmation rechecks the reviewed targets and processes them one at a time. A store that changed since review needs another preview. The tour ran the three backups and stopped at review for the checkpoint and ontology examples.

**Try Fleet without the archive.** Build the [test fixtures](../fixtures/README.md#build), watch `fixtures/out/` and compare `basic.rl` with `ontology.rl`. Try **Names** with `Person.name`, then run `MATCH (p:Person) RETURN count(p) AS people` in Query across. Each store should return 30. Use disposable copies for maintenance.

### Search agent contexts

**Should the Exporter team remove its API in release 2.4?** A coding agent has a task to remove it. A test run says the API works. The documentation agent calls it the “legacy download endpoint”. Use Fleet to find the release decision behind that wording, then attach it to the task.

[Download the 0.3.0 macOS alpha](https://github.com/johnymontana/relatitor/releases/download/v0.3.0/Relatitor-0.3.0-macos-arm64.zip) or use a current desktop build. If you’re upgrading, [back up your settings](release.md#testing-an-alpha-on-another-mac) first. This example uses three [synthetic agent databases](../fixtures/README.md#agent-context-in-fleet).

#### Choose the databases

Click a row, enter a **Context name** and choose **Use name**. The original filename stays visible. To group by ontology, check the stores, choose **Check ontology names…**, review the paths and click **Start check**. Fleet reads the stored documents in read-only snapshots and caches their names.

Choose **Group by → Ontology name**. The two versions of **Agent Memory** belong to one group. Check that group and add **Compatibility run 81** from **Test Results**. Choose **Search contexts…** and review the three paths before searching.

| Group by ontology name | Review the search targets |
|---|---|
| ![Fleet groups Docs agent and Coding agent under Agent Memory. The preview shows version 1.3.0 for exporter.rl. Compatibility run 81 has its own group.](screenshots/fleet-context-groups.png) | ![Search contexts lists the three idle stores and their paths, with export API ready to search.](screenshots/fleet-context-targets.png) |

#### Follow a claim to its source

Enter `export API` and choose **Search locally**. Fleet reads text and connections in each store. The coding task and compatibility result match. The docs search finds no matching text. Check the fields listed under **Partial** before drawing a conclusion from zero matches.

![The Docs agent has zero text matches. The Coding agent matches Task.title on T-42 and shows an existing note about checking the migration guide.](screenshots/fleet-context-local.png)

Open **Evidence mapping** for the Docs agent. The suggested path starts at `Statement.text`, follows `EXTRACTED_FROM` to a message and then `CITES` to a decision. Choose **Confirm and save** to keep those roles in local settings. For the compatibility run, choose `TestResult.result` as the observation. Run a new search to apply the mappings.

To find related wording such as “legacy download endpoint”, try a search by meaning. **Review search by meaning…** shows one ready index on `Statement.embedding`. The other two stores still support text search. In a live session, **Send to OpenAI and search** sends the typed text once per distinct approved model and can incur charges. Records and matches stay local. [Review what leaves the device](model-client.md#setting-up-fleet-context-search).

| Confirm the evidence path | Review the embedding request |
|---|---|
| ![The stored ontology and observed links support a path from Statement through Message to Decision.](screenshots/fleet-evidence-mapping.png) | ![The review shows the exact text export API, one model and one ready index. The other two databases lack vector indexes.](screenshots/fleet-context-meaning.png) |

**This example uses a recorded embedding.** No provider request was made. The local index returns statement `S-1`. Under **Mapped source**, message `M-8` cites decision `D-17`. The nearby message about site navigation is connected by `MENTIONS` and falls outside the confirmed source path.

![Search contexts traces the semantic match S-1 to M-8 and D-17. The release decision says to keep the endpoint available through 2.4. Three records are selected for comparison.](screenshots/fleet-context-search.png)

#### Compare the evidence

Click **Select** beside the decision at the end of the path, the coding task and the test result. Choose **Compare · 3**. All three records name the same project and release. They answer different questions.

- **30 November · D-17** promises support through release 2.4.
- **2 December · T-42** proposes removal in 2.4. The task is open.
- **3 December · R-81** reports a passing compatibility test. It says nothing about the support deadline.

Choose **Select for citation** on `D-17` and **Select as task** on `T-42`. The two records must be in different databases. **Show in graph** opens a verified record in Explore. **Back to search** restores the comparison and selections.

![Compare records shows the decision, open task and passing test with their original paths, dates and references. D-17 and T-42 are selected and Add clarification is available.](screenshots/fleet-evidence-compare.png)

#### Add a linked clarification

Choose **Add clarification…**. Check that the destination is `exporter.rl` and the original task is `T-42`. Quote from the decision’s `text` property. Keep one exact excerpt of up to 512 characters. Write the clarification in your own words.

> Keep the export API through 2.4. Revisit removal after 2.4.

Click **Choose destination mapping**. The coding graph already uses `(:Note)-[:ABOUT]->(:Task)`. Use `text`, `citation` and `excerpt` for the three values. If you need new types, [review and save the ontology separately](design/screens.md#add-a-linked-clarification). Discarding the note leaves the saved ontology in place.

| Write the clarification | Choose the link and properties |
|---|---|
| ![The draft shows the unchanged task and copies a reference to Docs agent decision D-17 and the exact support commitment.](screenshots/fleet-clarification-draft.png) | ![The destination maps the note to Task through ABOUT and provides distinct fields for wording, reference and excerpt.](screenshots/fleet-clarification-mapping.png) |

**Preview note and link** shows what will be copied and lists the existing migration note. Choose **Enter Edit mode and review**. Relatitor takes the destination writer lease and rechecks the task, notes and vocabulary. Review the two staged statements together. **Discard** drops both. **Commit** creates the note and its link in one transaction.

| Check the existing notes | Review the two changes |
|---|---|
| ![The preview shows the new Note, its three values and the existing migration note on T-42.](screenshots/fleet-clarification-preview.png) | ![The review shows two creates in one group. Validation passed for the Note and its ABOUT relationship.](screenshots/fleet-clarification-review.png) |

After committing, choose **Note** in the confirmation to inspect the saved citation. **Check again** verifies the original source. The reference and excerpt stay readable if the source goes away. To see both notes, run this read in the coding database.

```cypher
MATCH (n:Note)-[r:ABOUT]->(t:Task {id: 'T-42'})
RETURN n, r, t LIMIT 10
```

![The committed clarification and the original migration note both point to T-42. The inspector shows the new note’s citation, excerpt and guidance.](screenshots/fleet-clarification-linked.png)

## Open and switch databases

Drop a folder or `.rl` file onto the window, choose **Open…** or use ⌘O on macOS. A database opens as a read-only snapshot. A slow open shows elapsed time. **Cancel** closes the pending tab and discards a late result.

Use the database name in the header to switch or close a store. Each open database keeps its own active tab, selection and graph views. For a directory store, the mode pill can switch to **Read-only · live** to follow a writer. The inspector refreshes the selected element every two seconds.

| Switch between open databases | Inspect a relationship in a live directory |
|---|---|
| ![The database menu shows three open stores and marks the current headline graph.](screenshots/database-menu.png) | ![A ROAD from Porto to Coimbra is selected. Its distance and opening date appear in the inspector.](screenshots/live-directory.png) |

### Markdown vaults

Try a copy of this repository’s [decision records](adr/README.md). Open the folder and run this read to find the three decisions behind Fleet. A vault without a checkpoint opens read-only in memory. Select a note to read its body in the inspector.

```cypher
MATCH (a:ADR)-[r:IN_AREA]->(x:Area {name: 'fleet'})
RETURN a, r, x LIMIT 25
```

![The Fleet area connects to three decision records. The inspector shows ADR-0039 and its Markdown body.](screenshots/markdown-vault.png)

## Overview

Open the full archive. This 654.2 MB Parquet store has 128,980 nodes and 509,601 relationships. Its 45,336 articles link to topics, places, people, organisations, photos and snapshots of popular lists.

Drag the grip below the schema graph and click **Fit**. Resizing preserves zoom and pan. With the grip focused, the arrow keys change its height in 16 px steps. Press Enter or double-click to reset. Select **Article** to see its properties, indexes and constraints.

![The enlarged schema graph centres on Article. Overview reports seven labels, six relationship types, 13 indexes, 41 constraints and two skipped checks.](screenshots/overview-counts-schema.png)

**Read the findings with their coverage.** The archive has no detected ontology drift. Relatitor skipped two checks when the two-second budget ran out. Use **Show skipped** for details. The smaller [findings fixture](../fixtures/README.md#findings) demonstrates problems such as an index on a label with no nodes. Page through findings four at a time. **Open in Query** loads the evidence and parameters for inspection.

![The findings fixture shows four findings, including an index on Ghost and a constraint on Phantom. Both labels are empty.](screenshots/overview-findings.png)

### Schema

Back in the archive, filter **Schema** to **Article** and profile **section**. Every article in the sample of 10,000 has a section, with 50 distinct values. The full result opens above the table. The row chevron shows or hides it. **Open in Query** loads the first profiling statement without running it.

![The section profile reports full coverage, 50 distinct strings and lengths from 4 to 20 characters above the property table.](screenshots/schema-profile.png)

## Query

Choose a label or relationship type in the sidebar for a bounded sample. The editor highlights Cypher, matches brackets and offers completions from the schema. Use **Params** for typed values. On the archive, set `section` to the String `Climate` and `since` to the Date `2022-01-01`.

```cypher
MATCH (a:Article {section: $section})
WHERE a.published >= $since
RETURN a.published AS published, a.title AS title
ORDER BY published DESC LIMIT 25
```

![The two typed parameters appear above a table of the newest matching dates and article titles.](screenshots/query-params.png)

Sort or resize table columns, copy values, or export CSV or JSON. The toolbar shows timeout, safe mode, row display limit and namespace. **Show first** limits what you see after execution. Use a Cypher `LIMIT` to bound the rows returned by the statement. A timeout is always on.

**Explain** plans a statement. **Profile** runs it and adds measurements. In **Raw**, search and fold the typed JSON result, or copy the whole document.

| Plan for a query about Ukraine | Raw output from the Markdown vault |
|---|---|
| ![The Profile plan includes a Geo.name index seek and expansions from articles to topics.](screenshots/query-plan.png) | ![Raw shows typed string columns for the IDs and titles of Fleet decisions.](screenshots/query-raw.png) |

### Save a statement or pin a result

History belongs to one database and omits parameter values by default. Save a statement with that database or copy it into the shared **Library**. A Library run checks the statement with `EXPLAIN` first. A warning waits for your decision. **Pin** moves the current rows to a separate table, leaving the active graph clear for the next statement.

| Saved queries and Library | A pinned result |
|---|---|
| ![Two local queries and a Library copy of People most written about appear next to the leading topics.](screenshots/query-saved-library.png) | ![A separate time-stamped tab keeps the twenty topic counts while the active result is empty.](screenshots/query-pin.png) |

## Inspector

How do articles about climate connect to California? Set the String parameters `place` to `California` and `topic` to `Global Warming`. The first limit selects six articles. The second bounds their connections.

```cypher
MATCH (g:Geo {name: $place})<-[r:ABOUT_GEO]-(a:Article)-[:HAS_TOPIC]->(:Topic {name: $topic})
WITH g, r, a ORDER BY a.published DESC LIMIT 6
MATCH (a)-[link:HAS_TOPIC|ABOUT_ORGANIZATION|ABOUT_GEO|ABOUT_PERSON]->(n)
RETURN g, r, a, link, n LIMIT 150
```

Select California. The graph shows 75 nodes and 94 relationships. The inspector reads the place from the database and finds all 818 incoming `ABOUT_GEO` relationships. Expand a neighbour group to bring more articles into view.

![California is selected in the graph. The inspector lists coordinates, a locator map and incoming articles outside the result.](screenshots/inspector-node.png)

Switch between Force and Hierarchy, search captions, hide a label or remove a selection from the view. **Style** saves captions, colours, sizes and relationship widths per database. Removing something from the view leaves the stored graph unchanged.

Select a node with an indexed embedding and choose **Find similar**. Choose the relevant index if several cover its labels. Compare two hits, select the neighbours or show them as a graph. **Open in Query** loads a lookup for the selected element with its ID as a parameter.

| Style the California extract | Find similar articles in the full archive |
|---|---|
| ![Style offers colour, caption and size controls for Geo beside the Article and ABOUT_GEO tabs.](screenshots/query-style.png) | ![The selected heat-pump article has ten local neighbours, with vector strips and similarity scores.](screenshots/inspector-find-similar.png) |

### Search

Press ⌘K on macOS or Ctrl+K on Windows and Linux to search actions, databases, labels and saved queries. Two or more characters also search nodes. This archive has a full-text index, so the hits include scores and snippets. Without an index, Relatitor reports a bounded text search. Choose a hit to centre it in Explore or pin the search as a filter.

![The command palette shows ranked Article hits for climate over the archive’s Overview.](screenshots/palette-node-search.png)

## Ask

The screenshots use **recorded replies** for the proposed Cypher. Relate checked the statements and ran the reads locally against the archive. No model request was made for this tour. For live questions, configure OpenAI or Anthropic in **Settings → AI provider**. Calls can incur charges. Review [what leaves the device](model-client.md#what-leaves-the-device), including context sent for repairs. Sample values and previous result rows have separate opt-ins for each database.

### What does “Climate articles” mean?

> Which five topics appear most often in Climate articles? Show the topic name and article count, highest first.

Ask favours an exact category match when there is a suitable field. Here the first draft searched titles. Ask skipped it before planning, then checked a second draft that uses the section. Expand a step to see why it was skipped and inspect the repair instructions separately from the final Cypher.

![Ask marks Draft 1 as skipped and Draft 2 as checked. The final query filters on the Climate section and returns five topics.](screenshots/ask-repair.png)

Start a **New question** for each interpretation. The most frequent topic is Global Warming in both. The section question counts **543** articles. A case-insensitive title search counts **252**. Check the predicate as well as the plan.

| “Where the section is exactly Climate” | “Whose titles contain climate, ignoring case” |
|---|---|
| ![The section parameter is Climate. Global Warming leads with 543 articles and Greenhouse Gas Emissions follows with 394.](screenshots/ask-section.png) | ![The word parameter is climate. The title search counts 252 articles for Global Warming and 157 for Greenhouse Gas Emissions.](screenshots/ask-title.png) |

Choose **Open in Query** to inspect the statement and parameters. To check the section result yourself, set `section` to `Climate` and run this read.

```cypher
MATCH (a:Article {section: $section})-[:HAS_TOPIC]->(t:Topic)
RETURN t.name AS topic, count(DISTINCT a) AS articles
ORDER BY articles DESC LIMIT 5
```

### Ask for a graph

> Show a graph of 12 articles about California. Return the articles, their ABOUT_GEO relationships and the California place node.

Returning nodes and relationships makes **Graph** available in the Ask tab. The rail panel shares the selected database’s conversation and shows rows beside your current task. Switch databases in the panel to change which graph receives the question.

| Ask tab | Ask panel beside Query |
|---|---|
| ![Twelve articles surround the California node under the checked Cypher and its parameters.](screenshots/ask-graph.png) | ![The rail panel shows the same twelve rows beside a pinned Query result.](screenshots/ask-panel.png) |

A proposed write stops for review. **Review in edit mode** can translate supported proposals into [staged changes](#editing). Only **Commit** applies them.

## Ontology

Select **Article** in the archive’s ontology graph. The editor reveals its YAML definition and the inspector lists its properties. Edit either view, then **Validate**. A syntax problem leaves the last valid graph in place. **Drift** checks the current valid draft against the data. Overview checks the stored document separately.

![The stored ontology has seven node types and six relationship types. Article is selected in the graph, YAML and inspector.](screenshots/ontology-studio.png)

On a disposable copy with no stored ontology, choose **Start from the schema**. The local draft keeps `published` as `DATE` and `embedding` as `LIST<FLOAT>`. Compare them with [Schema](#schema). **Draft from data** uses the same local types, constraints and relationship endpoints and asks a provider for descriptions. Inferences on a fresh draft are flagged for review.

![An unsaved schema draft shows Article with eight properties, including a date and a list of floats. Validation succeeded.](screenshots/ontology-draft.png)

**Save** shows the changes to types, properties and YAML before confirmation. **History** keeps up to 20 prior documents per database on this device. Restoring one also requires review and confirmation.

## Explore

Choose a label and use **Add** for a text, equality, date or area condition. Compatible filters follow you between lenses. **Graph** and **Table** are always available. Hover over another disabled lens to see what the data needs. **Show Cypher** opens the statement and parameters for the current view.

| Graph · Article where section equals Climate | Table · Geo where name contains New |
|---|---|
| ![The Graph lens shows a bounded sample of articles, with the section property, Climate value and 1,000-node limit in Show Cypher.](screenshots/explore-graph-show-cypher.png) | ![The Table lens lists 69 matching places. New York City is selected and the inspector shows its coordinates and 1,198 incoming links.](screenshots/explore-table-conditions.png) |

The Graph lens samples up to 1,000 nodes of the chosen label. These articles connect through other labels, so the Article-only result has no edges. In Table, select a row to inspect it or export the data as CSV or JSON.

## Time

Choose `Article.published` and 2024. The archive has 10,471 articles from that year. The busiest day was 5 November with 45. The gap warning considers the whole archive, including old articles that appeared on much later lists.

| Day by day | Month by month |
|---|---|
| ![The year heatmap shows daily publication counts and bars for the days of the week.](screenshots/time-heatmap.png) | ![September drops to 587 articles between 936 in August and 922 in October.](screenshots/time-months.png) |

Choose **Range** and select 1–31 July. The picker counts **922 articles**. The shared date condition includes 1 July and excludes 1 August. Switch to Table to read the matching articles. Week and Year views are also available.

![July is highlighted in both the year grid and the calendar. The date filter chip shows the range boundaries.](screenshots/time-date-picker.png)

Time marks dates inferred from text or integer years. In edit mode, **Convert to dates…** previews the conversion and stages valid changes together. Invalid values stay untouched. For a selected node with dated, numeric relationships, use **Choose series** to plot a property over time.

## Map

Choose `Geo.location` and size points by relationship count. The map draws 3,965 places here, with a maximum of 5,000. Selecting the United States reveals 3,225 relationships. The built-in Natural Earth basemap works offline up to zoom 8.

![The Map lens plots places by degree. The United States is selected in the top places list and its coordinates appear in the inspector.](screenshots/map-points.png)

Use **Box**, **Circle** or **Polygon** to narrow the shared filter. This box from 12° W to 32° E and 34° N to 60° N contains 568 places. The panel shows the predicate, count and elapsed time. **Copy** preserves the original Cypher even where long lines wrap.

![A box highlights 568 places in Europe. The map panel shows the point.withinBBox predicate.](screenshots/map-box-search.png)

Clear the area and choose **Shade**. Switch between countries and states or provinces. Review how places matched to outlines, then click a region to filter all lenses. The legend reports unassigned points. Where a date is available on a place or a connected node, choose a date path below the map and drag across months to set the shared date filter.

| Countries | States and provinces |
|---|---|
| ![A five-step legend explains country shading and reports 94 unassigned points.](screenshots/map-regions.png) | ![The light map shows regional boundaries, point counts and a control to review place matches.](screenshots/map-states.png) |

Choose **Lines** and the path `Geo ← ABOUT_GEO ← Article → ABOUT_GEO → Geo`. Each line connects places mentioned by the same article. Thicker lines represent more paths. Click a line to inspect the paths behind it. This view keeps the 500 most connected pairs.

![Curved paths cross the world map between places linked by shared articles. The path picker identifies both ABOUT_GEO steps.](screenshots/map-lines.png)

## Vectors

Choose `Article.embedding` and colour by `section`. The two-dimensional principal component analysis (PCA) projection samples **20,000 of 45,336** vectors and retains 6.8% of their variance. After zooming, 19,842 points are visible. **Fit** restores the full plot.

![The zoomed plot separates visible, sampled and eligible counts. A Business article is selected, with its 384-dimensional vector and ten nearest neighbours.](screenshots/vectors-articles.png)

Use **Lasso** or a colour group to open a selection in Query. Selecting one point finds neighbours through the full vector index using all 384 dimensions. A close match can lie outside the sample or the visible plot.

If the property has no index, **Choose property…** appears when an indexed alternative is available.

The archive uses MiniLM embeddings. Projection and **Find similar** ran locally. **Search by meaning** sends typed text to OpenAI and requires a compatible embedding model. It was not used for this archive.

## Reader

Open two versions of the same document graph. For this example, six headlines from the California extract form a document with one chunk per headline. Reader follows the chunk chain and highlights linked names in the text. **Reader mapping…** lets you specify the labels and relationships if automatic detection misses them.

Choose **By position** to compare the same chunk across open stores. The first version linked California. The second also linked Senate. Choose **By text** when the same passage occurs at different positions.

![The first headline highlights Senate and California. The comparison on the right shows only California in the other database.](screenshots/reader-headlines.png)

Move forward twice. The comparison stays active and both versions now show Bees. In edit mode, select an entity to stage a corrected name, remove its links to this chunk or merge it with another entity.

![The third headline is selected and both extraction runs identify Bees.](screenshots/reader-compare.png)

## Editing

Work on a copy. **Edit** takes the writer lease. You can create nodes and relationships on the Query canvas, change typed properties or labels in the inspector, or use **Bulk edit** on a selection or the nodes matching an Explore filter.

In the California extract, select three articles. Set the String property `collection` to `Weekend reading`. Stage the group and open **Review** to read each statement, its typed parameters and the validation result.

![Three pending Article updates passed checks. Review shows the Weekend reading parameter, Undo, Remove group, Discard and Commit.](screenshots/edit-review.png)

Constraint failures block a commit. An override of ontology warnings applies only to the reviewed revision. Remove an item or group, undo or redo, copy the script, discard changes or commit them in one transaction. A delete selects checkpointing by default. The tour left these updates uncommitted.

## Operate

**Serve** runs the installed `relate` CLI on `127.0.0.1` over Bolt, HTTP or MCP. This example served the Florida extract read-only over HTTP and MCP, then stopped the server. Read-write service needs a directory store, a matching CLI and confirmation. The child takes the writer lease and the app follows live.

![Serve is running on loopback with HTTP on 17690 and MCP on 17691. The credential is masked.](screenshots/operate-serve.png)

**Back up and convert** uses the embedded engine to create a new directory or `.rl` file. Keep the format or choose Parquet, JSON or Markdown. An existing destination is refused. **Limits and durability** displays engine settings. **Adjust session limits** reopens this reader with new limits.

| Verify a backup | Inspect limits and durability |
|---|---|
| ![The California backup matches the original 120 nodes and 183 relationships.](screenshots/operate-backup.png) | ![The session shows snapshot access, safe mode, traversal and memory limits and checkpoint settings.](screenshots/operate-limits.png) |

### Import

Choose CSV or Parquet files and a new database path. Map the node IDs, labels, relationship endpoints and types. In this example two CSVs contain the 12 articles and 18 places from the California extract. A third holds their 38 links.

| Map the source files | Check the proposed import |
|---|---|
| ![Article and Geo are mapped as node files and ABOUT_GEO as relationships with start and end IDs.](screenshots/operate-import.png) | ![The dry run passed with 30 nodes and 38 relationships. The panel shows the inferred types and command awaiting confirmation.](screenshots/operate-import-review.png) |

**Check files** prepares local copies and runs the CLI check. Review the counts and schema before choosing **Import into new database**. The tour stopped after the dry run.

### Sync and extensions

**Sync with Neo4j or Aura** lets you review a pull or a push plan. Push uses a private copy and requires confirmation. **Extensions** lists installed commands, builds argument forms from their manifests and verifies the new store after a run. This screenshot shows setup only. No connection, transfer or extension run was made.

![The Operate tab shows a blank connection form, input and destination controls for Import, and List installed extensions.](screenshots/operate-transfer.png)

## Browser viewer

The [browser build](../web/README.md) opens local JSON-snapshot `.rl` files up to 32 MiB. The full Parquet archive exceeds the limit. The California extract fits. Drop it into the viewer in Chrome. **Keep a copy in this browser** is optional and stores a copy for this origin.

![Browser Overview counts 120 nodes and 183 relationships in the California extract. The inspector lists five labels.](screenshots/browser-overview.png)

Run this read in **Query**. The graph connects the twelve articles to eighteen places. Switch to Table to inspect individual rows.

```cypher
MATCH (a:Article)-[r:ABOUT_GEO]->(g:Geo)
RETURN a, r, g LIMIT 50
```

![Browser Query displays 38 rows as a graph of 30 nodes. Safe mode is on.](screenshots/browser-query.png)

Browser Explore works on the overview sample or nodes from the last successful query. Use the desktop app for Fleet, editing and model features.

## Settings

Choose a theme or follow the system. Review history preferences, default limits and the AI provider. Remote image previews are off by default and can be enabled for the active database. **About** gives the version, build and log path. Check the log for private details before sharing it. **Keyboard shortcuts** groups alternative bindings on one row for each action and scope.

| About | Keyboard shortcuts |
|---|---|
| ![About shows Relatitor 0.2.1, Relate 1.6.0 and NVL 2.1.2. Build is unknown in this temporary source copy without Git metadata.](screenshots/settings-about.png) | ![The shortcuts list groups global commands and editor commands, with multiple bindings for one action on the same line.](screenshots/settings-shortcuts.png) |

## How the captures were made

The screenshots were taken on 15 December 2026. The [agent context walkthrough](#search-agent-contexts) uses the macOS source build at [`cc432a0b`](https://github.com/johnymontana/relatitor/commit/cc432a0b322a151d11dbefd73eb0a6901317fa87). The other views use [v0.2.1](https://github.com/johnymontana/relatitor/tree/v0.2.1) on macOS and the corresponding Wasm build in Chrome. Temporary drivers in source copies exercised desktop controls that have no start words. The copies lacked Git metadata, so **About** shows `unknown` for the commit.

### Agent databases

The [Fleet journey test](../crates/relatitor/src/shell/home/tests/fleet_agent_journey.rs) shows how to build the three [agent fixtures](../fixtures/README.md#agent-context-in-fleet) in a temporary folder. The screenshots use the same fixture builder, a fresh settings directory and the in-memory secret store. The recorded client returned the fixture’s four-dimensional `AGENT_VECTOR` for `export API`. Relate ran the text search, vector lookup and graph reads locally. The model name in the review comes from the fixture ontology. No text went to OpenAI.

The walkthrough committed one clarification to a temporary `exporter.rl`. The check returned two notes linked to the same open task. The documentation and compatibility databases were unchanged.

### Data for the examples

To try the features on a fresh checkout, use the [fixtures](../fixtures/README.md) and a temporary copy of [the ADR vault](adr/README.md). The archive and derived extracts are local examples. These are the steps used to prepare them.

1. **Full archive.** Start with a read-only copy of `nyt-popular.rl`. Keep its stored ontology. Use a separate disposable copy without the ontology for **Start from the schema**.
2. **State extracts.** Repeat the [Inspector query](#inspector) for California, Florida and Texas. Set the first limit to 12 and the final limit to 300. In a fresh store for each state, create each article once with `title`, `section` and a typed `published` date. Merge neighbours by label and name. Copy the `link` relationship once per row, preserving its type. The separate `r` value repeats and is already present in `link`. Use JSON for California and Parquet for the other two.
3. **Reader.** Take headlines four through nine from the California articles, newest first. Create one `Document` with a title and six `Chunk` nodes with `text` and a zero-based `position`. Link each chunk to the document with `PART_OF` and to the next chunk with `NEXT`. For each tagged name in a headline, create or reuse an `Entity` with that `name` and the original label as `kind`. Add `(e:Entity)-[:IN_HEADLINE]->(c:Chunk)`. Leave out Senate in one version. Save the two versions as `headlines-inferred.rl` and `headlines-fixed.rl`.
4. **Fleet.** Put those six files and a copy of the decision vault in one folder. Open the California extract, return to Fleet, watch the folder and tag the three extracts `Climate`. Use a different folder for backups. For the ontology preview, close all three extracts and choose a YAML document describing Article with `title` and `section` as strings and `published` as a date.
5. **Import.** Export the California articles and places to `Article.csv` and `Geo.csv` with distinct IDs. Write `ABOUT_GEO.csv` with `:START_ID` and `:END_ID` columns. Map and check the three files together.

Check the extracts before comparing them in Fleet.

| Extract | Expected contents |
|---|---|
| California | 120 nodes, 183 relationships, 67 topics |
| Florida | 113 nodes, 195 relationships, 62 topics |
| Texas | 151 nodes, 206 relationships, 80 topics |

### Desktop

Build the [graph page and debug app](../AGENTS.md#commands). Use a new settings folder and the debug in-memory secret store. This example uses the [lens fixture](../fixtures/README.md#lens) and works without the archive.

```sh
RELATITOR_SECRETS=memory \
RELATITOR_SHELL_START='open:fixtures/out/lens,live,query,run:MATCH (a:City)-[r:ROAD]->(b:City) RETURN a, r, b LIMIT 25;,view:graph,wait:3,select:rel:1,wait:2' \
target/debug/relatitor --theme dark --settings-dir "$(mktemp -d)"
```

On macOS, read the window number from standard error. Wait for `relatitor: start: all done` and for any background reads or layouts to settle. Check the view for timeouts, private paths, account information and credentials. Capture just that window. Most desktop examples use 1,440 × 900 points. Fleet captures range from 1,100 to 1,620 points wide.

```sh
screencapture -x -o -l "$WINDOW_ID" shot.png
sips --resampleWidth 1600 shot.png --out live-directory.png
```

The following [start words](start-words.md) follow `open:<copy>,` on the appropriate store. They log their arguments to standard error, including paths, statements and values. Keep secrets out of them.

- **Fleet** — `fleet`, then watch a folder, check targets and follow the [Fleet steps](#fleet). Only confirm maintenance on disposable copies.
- **Overview and Schema** — `overview`, then drag the grip and click Fit. Use `schema-profile:Article:section,wait:2` for the profile.
- **Query** — `query,run:<statement>;,view:graph,wait:3,select:node:0`. See [Params and Library](start-words.md#query-tab) for typed inputs, saving, pinning and copying.
- **Search and inspection** — `overview,search:climate,wait:2`. For a selected article with a vector index, use `similar` in Query.
- **Explore** — `filter-label:Article,explore-add:equals:section:Climate,lens:graph,show-cypher,wait:3` or `filter-label:Geo,explore-add:text:name:New,lens:table,lens-select:0,wait:2`.
- **Time** — `lens:time,time-property:Article.published,time-year:2024,date-pick:range:2024-07-01:2024-07-31`.
- **Map** — `lens:map,map-property:Geo.location` followed by `map-select:0`, `map-tool:box,map-box:-12:34:32:60` or `map-lines:0`. Use Shade for region counts.
- **Vectors and Reader** — `lens:vectors`, then colour by section, zoom and select a point. Open both headline stores before `lens:reader` and choose By position.
- **Editing** — In Query, return Article nodes from a disposable copy, enter Edit, select three and stage a group with Bulk edit.
- **Operate** — `operate,scroll:sync-panel` or `operate,scroll:limits-panel`. Use an unused destination for a real backup. For a local service use `serve:http:17690,serve:mcp:17691,serve-start` with available ports, capture the window and stop the server.
- **Settings** — `about` and `shortcuts` open the corresponding sections.

The `ask` and `ask-panel` start words only navigate. The temporary driver supplied fixed Cypher and parameter proposals through the project’s [recorded client](../crates/relatitor-core/src/model/recorded.rs). It deliberately offered the title predicate first for the repair example. The local engine supplied the plans and results. For a live provider check, see [model verification](model-client.md#verification). Responses can differ and calls can incur charges.

### Browser

[Build the viewer](../web/README.md#build-and-run) and serve the static site on loopback. In a fresh Chrome profile, open the California JSON extract and run the [browser query](#browser-viewer). The captures used a 1,440 × 900 viewport. Both colour schemes showed the 120-node overview and the 38-row result.
