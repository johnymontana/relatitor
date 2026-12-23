# User stories

Each story reads "As a developer or agent builder, I want to … so that …". Issues cite stories by id. The milestone column preserves the original plan. See the [roadmap](../../ROADMAP.md) for release and implementation status.

## Find and understand: Fleet and summary

[Fleet home](screens.md#a-fleet-home) finds recent databases and stores in watched folders. The [agent context stories](agent-context-fleet/user-stories.md) cover how to select, search and check those sources. The [composition stories](graph-composition/user-stories.md) cover agreement and conflicts between them.

| Id | I want to | So that | Milestone |
|---|---|---|---|
| F1 | see every Relate database on my machine in one list | I stop hunting for paths | M5 |
| F2 | see size, counts and format for each database without opening it | browsing never locks or changes a store | M5 |
| F3 | see which databases are being written or served right now | I know what is safe to open for editing | M5 |
| S1 | open a database and get a one-page summary of labels, types, indexes and constraints | I understand an unfamiliar graph in a minute | M1 |
| S2 | see the schema as a graph | I can follow how the types connect | M1 |
| S3 | be told about oddities such as indexed labels with no data or placeholder vectors | I catch pipeline problems early | M6 |

## Query: Cypher workspace

| Id | I want to | So that | Milestone |
|---|---|---|---|
| Q1 | write Cypher with highlighting and completion drawn from the schema | I spend less time on typos | M1 |
| Q2 | switch a result between graph, table, plan and raw JSON | I can read it the way the question needs | M1 |
| Q3 | see the engine's notifications and remedies beside my query | I fix slow or wrong queries quickly | M1 |
| Q4 | have timeouts, row limits and safe mode on by default | an exploratory query cannot hang the app | M1 |
| Q5 | see vector properties as a picture, not an array of numbers | results stay readable | M1 |
| Q6 | pick a node and find its nearest neighbours through a vector index | I can check what the embeddings capture | M2 |
| Q7 | save queries and reuse them on other databases | my useful checks travel with me | M2 |

## See by type: Lenses and filters

| Id | I want to | So that | Milestone |
|---|---|---|---|
| L1 | see dates, points, links and long text drawn according to their type | rows are readable without decoding | M1 |
| L2 | see nodes that have a point on a map | I know where my data is and can spot a misplaced point | M2 |
| L3 | draw a box or a circle on the map to search by area | I can ask about a region without typing coordinates | M2 |
| L12 | see relationships between places as lines on the map | I can follow how places connect | M2 |
| L4 | see a calendar of how many nodes fall on each day | I find gaps and pick dates that have data | M2 |
| L5 | combine place, date and text filters and see the Cypher they make | I can narrow a result and still learn the query | M2 |
| L6 | compare several extraction runs of one document | I can choose a schema and a pipeline on evidence | M5 |
| L7 | search the map with a polygon I draw | I am not limited to rectangles | M6 |
| L8 | plot a label's embeddings in two dimensions, coloured by a property | I can check that similar things sit together | M6 |
| L9 | search by meaning with text I type | I can find nodes without knowing their words | M6 |
| L10 | read a source chunk beside the entities extracted from it | I can judge an extraction against its text | M6 |
| L11 | be told about duplicate nodes, misplaced points and dates stored as text | I can clean data I did not know was wrong | M6 |

## Ask: Natural language

| Id | I want to | So that | Milestone |
|---|---|---|---|
| A1 | ask a question in plain language and get an answer from the graph | I do not have to recall the schema | M3 |
| A2 | know the generated Cypher was validated before it ran | I can trust that it is at least well formed | M3 |
| A3 | see the final query and every attempt that led to it | I learn the schema and can correct the model | M3 |
| A4 | choose Anthropic or OpenAI, enter my key and pick the model | AI features use the account I pay for | M3 |
| A5 | approve any generated statement that writes | a question never changes my data by surprise | M3 |

## Edit: Graph data

| Id | I want to | So that | Milestone |
|---|---|---|---|
| E1 | edit a property in the inspector | I can fix a wrong value where I see it | M4 |
| E2 | create nodes and draw relationships on the canvas | I can model by hand | M4 |
| E3 | review staged changes as Cypher and commit or discard them together | nothing is written until I am sure | M4 |
| E4 | have a checkpoint or clone taken before a destructive change | I can go back | M4 |
| E6 | apply one edit to everything I have selected | I can fix many nodes at once | M4 |
| E5 | be warned when an edit would break a constraint or the ontology | bad data does not get in | M4 |

## Ontology: Model of the data

| Id | I want to | So that | Milestone |
|---|---|---|---|
| O1 | view the ontology as a graph and as its document | I can read it either way | M3 |
| O2 | edit, validate and save the ontology | the database carries its own description | M3 |
| O3 | draft an ontology from the data already in the store | I do not start from an empty page | M3 |
| O4 | see where ontology and data disagree | I know which one to fix | M5 |
| O5 | copy an ontology from one database to others | my stores stay consistent | M5 |

## Manage: Fleet and operations

[Query across](screens.md#g-compare-and-query-across-the-fleet) runs one statement independently on each store and stacks the results by source. On `main`, [Compose](screens.md#compose-stores) lets you query a temporary graph built from a single ontology group. The [browser viewer](../../web/README.md) opens a local JSON snapshot read-only.

| Id | I want to | So that | Milestone |
|---|---|---|---|
| M1 | compare schemas, catalogs and counts between databases | I can tell staging from production | M5 |
| M2 | run one query across several databases and see results side by side | I can answer fleet-wide questions | M5 |
| M3 | back up, duplicate or convert a database from a menu | I do not need to remember clone flags | M2 |
| M4 | serve a database over Bolt, HTTP or MCP and copy the connection details | other tools and agents can use it | M2 |
| M5 | import CSV or Parquet, and pull from or push to Neo4j and Aura, with a dry run first | data moves without surprises | M6 |
| M6 | use Relatitor in a browser | I can look at a graph without installing anything | M6 |
