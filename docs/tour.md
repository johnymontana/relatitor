# A tour of Relatitor

[Download v0.3.1 Alpha for macOS (Apple silicon, ZIP)](https://github.com/johnymontana/relatitor/releases/download/v0.3.1/Relatitor-0.3.1-macos-arm64.zip) · [Release notes](https://github.com/johnymontana/relatitor/releases/tag/v0.3.1) · [Back to the README](../README.md)

*Red Mars* has five settings in this catalogue. Follow the blue dots and three of them look like the same planet. Should they count as one place? Start by looking at what the catalogue actually says.

![Five SET_IN arrows fan out from Red Mars. The other two books link to India, Zurich and Antarctica. The inspector shows Red Mars and its publication year.](screenshots/query-books.png)

| Follow a question | Try these views |
|---|---|
| Why does Mars appear three times? | [Overview](#overview) · [Query](#query) · [Ask](#ask) · [Editing](#editing) |
| What connects five Climate stories? | [Inspector](#inspector) · [Query plan](#query-plan) · [Ontology](#ontology) |
| Which places appear together in the news? | [Explore](#explore) · [Map](#map) · [Time](#time) |
| Can a story about beer lead to barbecue? | [Vectors](#vectors) · [Search](#search) |
| How do founders recognise product-market fit? | [Search by meaning](#search-by-meaning) |
| What changes between three readings of one interview? | [Reader](#reader) · [Fleet](#fleet) · [Query across](#query-across) |
| Should an agent remove an API? | [Search agent contexts](#search-agent-contexts) · [Add a linked clarification](#add-a-linked-clarification) |
| How do I share a graph? | [Operate](#operate) · [Browser viewer](#browser-viewer) · [Capture notes](#how-the-captures-were-made) |

**Try it with a fresh install.** The books, news and podcast databases are local examples, separate from the download. On an empty Fleet, choose [**Try the 2.4 example**](#search-agent-contexts) for a built-in walkthrough. If you have this repository, you can also [query the Markdown files](#markdown-vaults). Neither needs a provider key.

## Open and switch databases

Drop a folder or `.rl` file on the window or press ⌘O. Each database opens as a read-only snapshot. Use the database name in the header to switch between stores. Each keeps its own tab, selection and graph position. For a directory store, the mode pill also lets you follow a writer live.

## Overview

Open `books.rl`. Drag the grip below the schema graph down and choose **Fit**. The circles here represent labels. Select **Book** to see the 1,811 books and the 29 properties their records use. Follow the arrows to **Author** and **Place** to find the relationship names for your first query.

![Book is highlighted at the centre of the catalogue schema. Summary cards count 17,431 nodes, 30,365 relationships and 14 labels. The inspector lists the Book properties.](screenshots/overview-counts-schema.png)

### Schema

Choose **Open in Schema** to focus on one label. Use **Profile** beside a property to check coverage and distinct values. Look at the sample size before drawing conclusions. For example, profiling `Article.section` in the news archive found 50 distinct values across a sample of 10,000 articles.

## Query

Paste this into **Query** and press ⌘Return. The first arrow points from a book to its author. The second points from that same book to a place.

```cypher
MATCH (a:Author {name: 'Kim Stanley Robinson'})<-[w:WRITTEN_BY]-(b:Book)-[s:SET_IN]->(p:Place)
RETURN a, w, b, s, p LIMIT 25
```

**Table** has eight rows, one for each book and place pair. **Graph** draws each node once, so the eight rows share one author and three books. Choose **Hierarchy**, drag the books between the author and their settings, then zoom in to get the [opening view](#a-tour-of-relatitor).

Select *Red Mars*. The five places are `Mars`, `Mars (Planet)`, `Marte (Planeta)`, `Solar system` and `Terra`. The first three are separate records. Inspect their other connections before deciding whether to merge them. The query only includes books with a `SET_IN` link, so it cannot tell you how many books the author wrote.

### Last successful result

Try removing `LIMIT 25` and running the query again with safe mode on. The editor now holds an unbounded read. Relatitor refuses it and leaves the eight earlier rows in view. Choose **Show Cypher** on **Last successful result** and compare the two statements. The one above the table still has the limit.

![The editor contains the refused query. The previous statement with LIMIT 25 appears above the eight retained rows and the inspector shows Kim Stanley Robinson.](screenshots/query-retained.png)

Restore the limit before continuing. **Show first** controls how many rows the interface displays. A Cypher `LIMIT` belongs to the query itself.

### Save a statement or pin a result

Use **Pin** to keep the rows in a separate table while you work on the next query. Save a statement with this database or copy it to the shared **Library**. A Library run first checks the statement with `EXPLAIN`. **Raw** lets you search the JSON. Use **Table** to copy rows or export CSV or JSON.

## Ask

Here’s another route to the same graph. These two turns used **live OpenAI responses** from `gpt-4.1-mini`. Relate checked the Cypher and ran it locally. You can run the [query above](#query) without using a model.

Configure a provider in **Settings → AI provider**, open **Ask** on `books.rl` and type the question below. Choose **Review context** before sending. This run shared the question, inferred schema and index metadata. Both optional sharing switches stayed off. Follow-ups include conversation context. [Check what leaves the device](model-client.md#what-leaves-the-device) before sending. Calls can incur charges and drafts vary.

> Where are Kim Stanley Robinson’s books set? Show me a graph of the author, books and places.

![The first checked draft returns an author, book and place in three columns. Five of the eight rows refer to Red Mars.](screenshots/ask-books.png)

The first draft matched relationships but returned only `a, b, p`. **Graph** could draw the nodes, but the result contained no edges to draw. Leave the conversation open and ask a follow-up.

> Please include both relationships in each result so I can see how the books connect to their author and settings.

![The follow-up adds WRITTEN_BY and SET_IN columns between the nodes. The checked draft uses a String parameter for Kim Stanley Robinson.](screenshots/ask-relationships.png)

Choose **Open in Query**. Check the `author` string under **Params**, then run it. The draft now returns `a, r1, b, r2, p`. The same eight rows give you twelve nodes and eleven relationships. The [opening query](#query) uses the author’s name inline so you can paste it without setting a parameter.

## Editing

Add *Red Mars* to a reading list on a disposable copy of the catalogue.

1. Select the book, choose **Edit** and click **+ Property** in the inspector.
2. Enter `reading_list`, keep **Text** and set the value to `Book club`. Choose **Stage**.
3. Open **Review** and choose **Show Cypher**. The property was absent. The proposed value is a string. Check the node ID and parameters before deciding what to keep.

![Review shows one staged update to Red Mars, the change from absent to Book club, and the parameterised SET statement above the original rows.](screenshots/edit-review.png)

This walkthrough used **Undo** and left Edit mode. **Commit** would apply the reviewed changes in one transaction. Constraint failures block a commit. If you quit with edits pending, Relatitor lists the affected databases, including ones in the background.


## Inspector

Open `nyt-popular.rl`, a graph built from *The New York Times* most-popular lists. Its 128,980 nodes include 45,336 articles. Start with five recent Climate articles mentioning California, then bring back the topics, organisations, places and people connected to each one.

```cypher
MATCH (g:Geo {name: 'California'})<-[r:ABOUT_GEO]-(a:Article {section: 'Climate'})
WITH g, r, a ORDER BY a.published DESC LIMIT 5
MATCH (a)-[link:HAS_TOPIC|ABOUT_ORGANIZATION|ABOUT_GEO|ABOUT_PERSON]->(n)
RETURN g, r, a, link, n LIMIT 120
```

In **Graph**, choose **Force** and **Fit**. Select California. The five turquoise articles share the same yellow node. The graph contains 49 nodes and 63 relationships, but the inspector lists **818** incoming `ABOUT_GEO` relationships for California across the database.

![California is selected among five article clusters. The inspector locates it on a small map and lists articles from the full archive.](screenshots/inspector-node.png)

Pick a title in the inspector to follow a connection. **Open in Query** loads a read for the selected node with its ID as a parameter. **Expand neighbours** adds connections to the current graph. Use **Reset view** to get back to the original result.

### Query plan

Run **Profile** on the five-article query and open **Plan**. In this archive, the engine finds California through a range index on `Geo.name`. The notification identifies a different lookup, the filter on `Article.section`, and suggests a range index for it. No index was created during this walkthrough.

![The six-operator plan shows a node index seek and an expansion. A notification describes the missing range index on Article.section.](screenshots/query-plan.png)

Use **Explain** to see the plan without running the statement. **Profile** executes it and adds measured row counts and timings.

## Ontology

Open **Ontology** and follow the arrow from **Article** to **Geo**. That’s the `ABOUT_GEO` step in the query. Select a type to locate its definition in the YAML. The archive’s stored model declares `published` as a date, which you’ll use in [Time](#time).

![A seven-type ontology fans out from Article to Photo, Organization, Topic, Geo, Snapshot and Person. The YAML beside it defines Article properties.](screenshots/ontology-studio.png)

Use **Validate** to check a draft and **Drift** to compare it with the data. **Save** shows a diff first. In a database without a stored ontology, **Start from the schema** creates a local draft. **Draft from data** can ask a provider to suggest descriptions. Both leave you with an unsaved draft.

## Explore

**Graph** and **Table** share a selection with the inspector. **Map**, **Time**, **Vectors** and **Reader** become available when the data supports them. Choose a label and use **Add** to narrow the data. The chips stay visible as you change lenses. Use **Clear** before trying an unrelated example.

## Map

Choose **Geo** and **Map** in the news archive. The map plots 3,965 places using `Geo.location`. Open **Lines** and pick the path from one place back through an article and out to another place.

```cypher
(:Geo)<-[:ABOUT_GEO]-(:Article)-[:ABOUT_GEO]->(:Geo)
```

![Curves connect places on either side of the Atlantic. Gold dots mark places and the side panel lists the top places in view.](screenshots/map-lines.png)

Each arc represents a pair of places. Its width reflects the number of paths through articles they share. Click a line to inspect the paths. The map shows up to 500 pairs. Zoom and pan work offline with the bundled Natural Earth basemap.

Switch to **No lines**, choose **Shade** and **Show states and provinces**, then zoom in on the United States. Drag a **Box** across the West. This rectangle found **253 places**. Shading counts places in each region, so a city with many articles still contributes one place.

![A yellow box covers part of the western United States. The map shades regions by place count and shows the point.withinBBox search on the right.](screenshots/map-box-search.png)

Move a handle to change the boundary. Switch to **Table** to read the matching records. For a keyboard-only search, choose a shape and open **Coordinates**.

## Time

Clear the area filter. Select **Article**, open **Time** and choose `Article.published`. Set the year to **2024**. In **Range** mode, select 1 July and 31 July. Change **Top by** to **section**.

![The 2024 heatmap and date picker highlight July. The weekday chart sits below the heatmap. U.S. leads the selected month with 266 articles.](screenshots/time-date-picker.png)

The year contains 10,471 articles. **922** fall in July, including 266 in U.S. and 197 in Opinion. The grid counts publication dates of articles in this archive. It doesn’t measure the newspaper’s entire output.

Switch to **Table** and choose **Show Cypher**. The July chip is still active. The statement includes the first day of July and stops just before 1 August. **Open in Query** takes the statement and its typed parameters to the editor.

![The table shows 922 articles and the open Cypher panel shows a lower bound of 1 July and an exclusive upper bound of 1 August 2024.](screenshots/explore-table-conditions.png)

## Vectors

Clear the date filter, open **Vectors** and choose `Article.embedding`. Colour by **section**. Zoom in and select a point. This one represents *A Battle Over Beer Split a Texas Town’s Biggest Party*.

![Article embeddings coloured by section fill the plot. The inspector shows the Texas article, its vector and ten nearest neighbours.](screenshots/vectors-articles.png)

The plot projects a sample of 20,000 of the archive’s 45,336 vectors into two dimensions. This projection retains 6.8% of the variance. Use it to explore, then check the ranked neighbours. The local index compares all **384 dimensions** and can find articles outside the plot.

Choose **Select neighbours → Show as table**. Widen the node column and select the first result, *Texas Barbecue Is the Best It Has Ever Been. Here’s Why.* Choose **Find similar** in the inspector. Pick two hits to compare their vectors.

![The left table preserves the original ten ranks and scores. The right inspector starts a new search from the barbecue story and compares two hits marked A and B.](screenshots/inspector-find-similar.png)

The left table still ranks neighbours of the beer story. The right side now ranks neighbours of the barbecue story. Both searches use stored vectors and work without a provider key.

### Search

Press ⌘K and type `Texas barbecue` to look for matching words. Choose a node to open it in **Explore**. The same palette finds saved queries, labels and actions.

### Search by meaning

What if you have a question but no starting node? Open `lennys-memory-full-corpus-openai.rl`, a separate podcast database. In **Vectors**, choose the indexed `Statement.embedding` property and **Search by meaning**. The database’s manifest identifies `text-embedding-3-small` with 1,536 dimensions. Choose the model used to build the index.

> How do founders know when they have product-market fit?

![Search by meaning shows the question, the embedding model and ten ranked statement IDs next to the projection of podcast statements.](screenshots/vectors-search.png)

This was a live embedding request. OpenAI received the search text and model ID. Relate searched the index locally. **Select neighbours → Show as table** carries the hits into Query with their ranks and scores. Keep the generated `selection` and `limit` parameters and replace the statement with this one to read what each match says.

```cypher
UNWIND $selection.hits AS hit
MATCH (s:Statement) WHERE id(s) = hit.id
RETURN hit.rank AS rank, round(hit.score * 1000) / 1000.0 AS score, s,
       s.subject AS subject, s.predicate AS predicate, s.object AS object
ORDER BY rank LIMIT $limit
```

![Ten ranked statements are broken into subjects, predicates and objects. The first questions whether a founder who has to ask has found a market. The third describes building the right product for the right market.](screenshots/vectors-statements.png)

Switch to **Table**. One result treats the need to ask as a warning sign. Another defines fit as building the right product for the right market. These are extracted claims. A high score measures similarity to the question. To check the wording and who said it, go back to the source passage.


## Reader

Open the three Simon Willison interview databases together. They contain different extractions from the same conversation with Lenny Rachitsky. The copies here have shorter names, `simon-extracted.rl`, `simon-fixed.rl` and `simon-free.rl`.

In `simon-free.rl`, choose **Explore → Reader**. Select chunk **3** and scroll to 00:10:56. Rachitsky asks about Anthropic and OpenAI. In his answer, Willison compares the complexity of *Grand Theft Auto V* with Microsoft Excel.

![Coloured highlights mark speakers, products and companies in the transcript. The selected chunk has nine entities and eight relationships, including mentions of the game and the spreadsheet.](screenshots/reader-interview.png)

Read the highlighted words against the relationships on the right. Both products have a `MENTIONS` link from the speaker. You need the sentence to understand the comparison.

Use **By position** to check the same chunk number in another run or **By text** to require an exact text match. Expand unmatched stores to see why they didn’t align. For a comparison across the whole interview, return to Fleet.

## Fleet

Fleet combines recent databases with stores found in watched folders. Click a row to preview it. Checkboxes choose the targets for an operation. Check the three interview databases, then choose **Compare**. Review the paths and click **Start comparison**.

### Compare schemas

The three graphs have **22 chunks each**. The rest of their structure varies. Each column keeps its letter as you move from schema to contents.

| Extraction | Nodes | Relationships | Nodes labelled Person |
|---|---:|---:|---:|
| A · extracted | 126 | 192 | 50 |
| B · fixed | 114 | 171 | 53 |
| C · free | 148 | 271 | 56 |

The schema comparison also lists properties, indexes and constraints. **Only differences** hides rows where the stores agree.

### Compare contents

Choose **Contents → Names** and use `Person` and `name` in each row. Click **Compare**, then select the cell for **A and B**.

![A three-by-three overlap matrix highlights 7 shared names and 63.6% overlap. The table below identifies shared names, duplicates and names unique to either run.](screenshots/fleet-contents.png)

The two runs share **7 of 11** distinct normalised names. Both contain 22 records named Lenny Rachitsky and 22 named Simon Willison. A count of nodes would overstate the number of different names. The table also exposes a classification worth checking in the source. One run labels “Claude Fable 5.2” as a person.

### Query across

Go back to Fleet with the same stores checked. Choose **Query across → Open query editor**, turn on **Group by database** and run this read.

```cypher
MATCH (p:Person) RETURN p.name AS name, count(*) AS occurrences
ORDER BY occurrences DESC, name LIMIT 4
```

![Three groups of four rows retain the source letters A, B and C. Lenny Rachitsky and Simon Willison lead all three groups with 22 records apiece.](screenshots/fleet-across.png)

The limit applies to each database. Four rows from each make twelve in the result. Fold a group to focus on another run. **Copy and export** lets you copy checked rows or export the displayed data with source coverage. Including paths is optional.

### Fleet actions

Keep the stores checked and choose **Actions…**. For backups, choose a separate destination folder and check the timestamped paths before confirming. Checkpointing and ontology replacement need a writer lease, so close the target stores first. For **Copy ontology**, review the proposed changes for each destination. A preview leaves the stores untouched.

**Try this with test data.** Build the [fixtures](../fixtures/README.md#build), watch `fixtures/out/` and compare `basic.rl` and `ontology.rl` using `Person.name`. Run `MATCH (p:Person) RETURN count(p) AS people` in **Query across**. Expect 30 in each.

### Search agent contexts

**Can the team remove the export API in 2.4?** On an empty Fleet, choose **Try the 2.4 example**. Relatitor creates three temporary databases and runs a local search for `export API`. You can complete this example without changing a real task.

#### Compare the evidence

| Record | What it tells you |
|---|---|
| Docs · D-17 | The legacy download endpoint must remain available through 2.4. |
| Coding · T-42 | A task proposes removing the API in 2.4. |
| Compatibility · R-81 | The compatibility test passed. It says nothing about when support ends. |

The decision and the task conflict. Cite the decision on the task so the next person to pick it up can see the reason to wait.

#### Add a linked clarification

Choose **Cite D-17 on T-42**, then **Stage note and link**. Read the two statements together. One creates a note with the citation, excerpt and guidance. The other connects that note to the task with `ABOUT`.

![The built-in demo shows the three source records above the two staged statements. The note advises keeping the API through 2.4 and revisiting removal afterwards.](screenshots/fleet-demo-review.png)

Choose **Discard both changes**, then **Reset demo**. The built-in walkthrough stops at review and never commits to your databases.

#### Follow a claim to its source

With your own stores, check the databases in Fleet, choose **Search contexts…** and verify the paths. Enter your search and choose **Search locally**. Check field coverage before treating an empty result as evidence that a record is missing. **Text not covered** lets you search omitted fields in one database. Optional [search by meaning](model-client.md#setting-up-fleet-context-search) shows the text and models for review before sending.

For a longer exercise, use the [agent fixtures](../fixtures/README.md#agent-context-in-fleet). In **Evidence mapping**, follow a statement through `EXTRACTED_FROM` to a message and `CITES` to the decision. **Compare records** lets you select a source for citation and a task in another database. **Show in graph** opens the record in Explore.

Choose **Add clarification…** and review the exact excerpt, destination fields and existing notes. Use **Preview note and link** before entering Edit mode. If you commit the pair on a disposable copy, choose **Check again** to verify the source and run this query in the coding database to see the notes linked to the task.

```cypher
MATCH (n:Note)-[r:ABOUT]->(t:Task {id: 'T-42'})
RETURN n, r, t LIMIT 10
```

See the [0.3.0 walkthrough](https://github.com/johnymontana/relatitor/blob/v0.3.0/docs/tour.md#search-agent-contexts) for the full fixture example with a recorded embedding.

## Markdown vaults

Open a copy of this repository’s [decision records](adr/README.md) as a folder. A vault without a checkpoint opens read-only in memory. Run this query to find the decisions about Fleet.

```cypher
MATCH (a:ADR)-[r:IN_AREA]->(x:Area {name: 'fleet'}) RETURN a, r, x LIMIT 25
```

![Three Markdown notes connect to the Fleet area. Selecting ADR-0039 shows the title, status and body of the decision about queries across databases.](screenshots/markdown-vault.png)

Choose **ADR-0039** and read the note in the inspector. It explains why the [interview query](#query-across) returned a stack of separate results. **Why read-only?** offers a route to **Back up and convert** if you want an editable copy.

## Operate

Use **Back up and convert** to copy a store to a new directory or `.rl` file. Keep the existing format or choose Parquet, JSON or Markdown. Check the counts in the receipt before opening the copy.

**Serve** runs the installed `relate` CLI on `127.0.0.1` over Bolt, HTTP or MCP. Start with read-only access. Read-write service needs a directory store, a matching CLI and confirmation. The server takes the writer lease and the app follows it live.

### Import

Choose CSV or Parquet files and a new database path. Map node IDs, labels, relationship endpoints and types. Choose **Check files**, then review the inferred types and counts before choosing **Import into new database**.

### Sync and extensions

**Sync with Neo4j or Aura** previews a pull or push plan. A push uses a private copy and requires confirmation. **Extensions** lists installed commands and builds argument forms from their manifests.

## Browser viewer

You can take the opening graph into a browser. Use **Back up and convert** to save the books catalogue as a JSON-snapshot `.rl` file in a new folder. The copy here is 7.7 MiB, well within the [browser viewer’s](../web/README.md) 32 MiB limit.

Drop the copy into the viewer in Chrome. Open **Query** and run the [same books query](#query). The colours and layout have changed, but the eight rows still connect one author, three books and eight places.

![The light browser viewer shows Red Mars with five place nodes, The Ministry for the Future with two and Antarctica with one. The status bar shows eight rows and twelve nodes.](screenshots/browser-query.png)

The viewer reads the file locally. **Keep a copy in this browser** is optional. To try the viewer without the catalogue, open `fixtures/out/browser.rl` from the [fixture build](../fixtures/README.md#build) and follow the [browser exercises](../web/README.md#build-and-run).

## Settings

Choose a theme or follow the system. Review history preferences, default limits and provider settings. Remote image previews start off and can be enabled per database. **Keyboard shortcuts** lists the bindings for each area.

## How the captures were made

All screenshots show [Relatitor 0.3.1](https://github.com/johnymontana/relatitor/tree/v0.3.1). Most came from the signed Apple silicon download. The Ask, Time, July table, Markdown and podcast vector examples used a temporary debug build of the same tag. It supported [start words](start-words.md) and an in-memory provider key.

### Data for the examples

We used disposable copies of `books.rl`, `nyt-popular.rl`, `lennys-memory-full-corpus-openai.rl` and the three `simon-willison-2.0-custom-*.rl` interview graphs from a local `relates/` folder. We shortened the interview filenames for display. These databases are excluded from version control. The [Markdown example](#markdown-vaults) uses a copy of `docs/adr/`. The [2.4 demo](#search-agent-contexts) creates its own stores.

### Desktop

Use a fresh settings directory for each session. In the release app, open the copies and follow the steps above. For automated navigation, [build the graph bundle and debug app](../AGENTS.md#commands). This example uses a copy of the Markdown vault and works without the local demo files.

```sh
work=$(mktemp -d)
cp -R docs/adr "$work/adr"
RELATITOR_SECRETS=memory \
RELATITOR_SHELL_START="open:$work/adr,query,run:MATCH (a:ADR)-[r:IN_AREA]->(x:Area {name: 'fleet'}) RETURN a, r, x LIMIT 25;,view:graph,wait:2,select:node:0,wait:1" \
target/debug/relatitor --theme light --settings-dir "$work/settings"
```

For July, use `lens:time,time-property:Article.published,time-year:2024,date-pick:range:2024-07-01:2024-07-31` after opening the archive. Choose **section** in **Top by**. Start words log their arguments, so keep secrets and private values out of them.

The live captures used a temporary test setup to supply the OpenAI key in memory. The distributed app uses **Settings → AI provider** and the system keychain. Sample values and result-row sharing stayed off. **Ask** and **Search by meaning** were submitted through the interface. The graph layouts, column widths and map zoom were adjusted in the app.

Wait for the reads, layouts and any model calls to finish. In a debug run, check standard error for the window number and `relatitor: start: all done`. Inspect the window for credentials, private paths and account details. These captures used a 1,440 × 900 point window in light or dark mode. Capture just the app window and resize it proportionally.

```sh
screencapture -x -o -l "$WINDOW_ID" shot.png
sips --resampleWidth 1600 shot.png --out docs/screenshots/markdown-vault.png
```

Use the same PNGs in the README and the tour. For other routes, see [debug start words](start-words.md) and [model verification](model-client.md#verification).

### Browser

Build the [viewer](../web/README.md#build-and-run) from the same tag. For the browser capture we used `relate clone --to-snapshot-format json` to create the copy, opened it in a fresh Chrome profile and ran the books query. We captured the light theme at 1,600 × 1,000 CSS pixels with a device scale factor of 1.
