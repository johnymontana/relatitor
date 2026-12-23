# Graph composition across Fleet stores

**Approved on 18 December 2026.** The original [14 stories](user-stories.md) cover GC1–GC14. [PR #739](https://github.com/johnymontana/relatitor/pull/739) added Compose to `main` after v0.3.1. The [current controls](../screens.md#compose-stores) also cover field evidence and conflict review. See the [roadmap](../../../ROADMAP.md) for related proposals.

## Destination

I can pick stores that share an ontology name in Fleet, build a temporary combined graph from them, see on one canvas what they all agree on, what each store adds and where they contradict each other, and run ordinary Cypher against that combined graph.

## The problem

[Query across](../screens.md#g-compare-and-query-across-the-fleet) answers “What does each memory say?” Suppose a planner and a coder agree that a task exists, but assign it to different people. A maintainer needs to see both assignments, why the tasks matched and which stores supplied the evidence. Compose lets the maintainer query those records together while preserving the disagreement.

## Decisions

These are the approved choices. The table includes the limits and storage format used on `main`, where the property check also covers relationships.

| Decision | Why it matters | Alternatives set aside |
|---|---|---|
| Composition builds a temporary combined graph. It can be viewed and queried with full Cypher, and saving it as a new `.rl` is optional | Real Cypher over the combined graph answers questions that stacked results cannot, such as paths that cross what two agents each recorded | A view-only overlay with no query, or a materialized file with no view of agreement |
| Nodes match on the ontology's `unique` keys first, then on normalised names (the Contents rule), then on suggested semantic similarity. The user reviews the suggested matches | Agent memories rarely share keys and often use different words for one thing ("export API" and "legacy download endpoint") | Keys only (misses most real overlap), keys and names without semantics |
| Compose flags conflicting property values on a matched node or relationship, and competing assignments at a relationship end declared `max_count: 1`. For `name`, equivalent spellings and explicitly approved aliases can agree | The inspector preserves name variants. Any unexplained difference still counts as a conflict | Values only, or user-written conflict rules |
| Only stores in one ontology-name group can be composed. Versions may differ, and the differences are shown | The name identifies candidates. Compose combines keys and relationship rules from the participating documents | Any stores with a manual mapping, or an identical id and version only |
| "Agreed" uses a quorum the user sets. It defaults to all participating stores and can be lowered (for example 2 of 3). An element below the quorum that nothing contradicts shows as "added by" its stores | One sparse memory shouldn't empty the base, and the user decides how much consensus counts | A fixed "all stores" rule, or a fixed majority |
| Key and name matches apply automatically. Semantic matches are suggestions with their score and the text compared. The user accepts them one by one or accepts all at or above a threshold they pick | Semantic matching sets recall and is also the riskiest kind of merge, so the user stays in control without clicking through every pair | Confirming every match, or merging above a fixed threshold automatically |
| v1 never resolves a contradiction. The combined graph keeps every conflicting value and target, tags each with its source and marks the element contradicted. Nothing is written back | Disagreement between agents is the finding. Resolving it, and any change to a source store, is separate work that can reuse edit mode and Review later | Picking a winner inside the composed graph, or staging the winner back into the source |
| Every node and relationship carries `rt_sources` (store letters) and `rt_status` (`agreed`, `added` or `contradicted`). Conflicting values go in `rt_conflicts`, a map encoded as JSON text | Plain Cypher can filter on provenance while keeping the original labels and types | Status labels mixed in with ontology labels, or separate source nodes |
| Fleet → Compose opens the result as an open database with its own tab and a `Composed · N stores` mode pill. Overview, Query, Explore, Ask and the inspector work as they do on a read-only store. The inspector also lists each element's sources and any conflicting values | All the existing tabs are reused. ADR-0047's one graph surface per open database applies unchanged | A separate composed panel inside Fleet with its own canvas and query box |
| Composition reads one snapshot per store and records each store's checkpoint. When a source's checkpoint moves, a banner marks the graph stale and offers Recompose. Recompose keeps the matches the user already reviewed | The view never reshuffles under the reader, and reviewing matches is work worth keeping | Recomposing automatically while following the sources live |
| Compose accepts two to eight stores. Above 60,000 nodes per store, choose labels to bring the read under the cap | A silent cut would distort agreement and additions | Always choosing labels up front, or no cap |
| Ask works on the composed graph in v1. Its context explains the reserved properties, so "what do all the agents agree about X?" can plan Cypher on `rt_status` | Asking in plain language is the easiest way to explore what memories share. The ADR-0033 rules apply to the composed graph as one database | Leaving Ask out of v1 |
| A label's quorum counts only the stores that hold at least one node with that label. The view says, for example, “Require 2 of 2 stores with Decision” | A memory that never recorded a kind of thing hasn't disagreed about it. Silence must not look like a contradiction | Counting every selected store, so one store with no decisions keeps every decision out of the base |
| Semantic matching embeds each candidate node's `name` with one approved OpenAI model. It first shows what will leave the device. Accepted matches are kept by label, store path, file identity and name, and found again in the same read that composes. A replacement file requires fresh approval | Vectors from different models can't be compared. One model gives every fleet semantic matches. Under ADR-0028 and ADR-0033, approval comes before anything is sent | Stored vectors only, which gives a mixed fleet no semantic matches |
| The reserved names are `rt_sources`, `rt_status` and `rt_conflicts`. A store using one of them is excluded with an explanation | The original data stays intact and the provenance fields remain unambiguous | Renaming a source property silently |
| Query colours nodes by status (agreed, added, contradicted), with words in the legend as ADR-0016 requires. This is the default on a composed graph. Label colours are one click away, and a store filter shows what a single store contributed | Overlap and conflict are what this view is for, so they show at a glance | Colouring by source store, or label colours with status only in the inspector |

## Scope

The approved scope covers selection within one ontology group, matching records, classifying agreement and conflicts, viewing and querying the combined graph, Ask, Recompose and saving a copy. Agreement applies to the node or relationship. Inspect each property separately to see who supplied the value.

[Other candidates](user-stories.md#other-candidates) include cross-ontology mappings, custom conflict rules, choosing a winner, writing back to a source and live recomposition. [#735](https://github.com/johnymontana/relatitor/issues/735) also proposes generating one query from a question for a whole group and comparing query fingerprints. Ask currently targets one database, which can be a composed graph.

## A worked example

Three agents use “Agent Memory” as their ontology name. The planner (A) has version 1.3.0 and the researcher (B) and coder (C) have 1.2.0. In Fleet I select the group and choose **Compose**. I check their versions and use **All 3**. This is the [debug example](../../../crates/relatitor-core/src/fleet/compose/example.rs) available through `compose-demo`.

| Element | A | B | C | Composed result (quorum 3) |
|---|---|---|---|---|
| `Person {id: 7, name: "Ada"}` | yes | yes | yes | **agreed**, `rt_sources = ['A', 'B', 'C']` |
| `Release {version: "2.4"}` | yes | yes | yes | **agreed** |
| `Decision D-17`, `status` | `"approved"` | — | `"superseded"` | **contradicted**. The node omits `status`. Its `rt_conflicts` text is `{"status":{"A":"approved","C":"superseded"}}` |
| `Task T-42 -ASSIGNED_TO-> Person` (`max_count: 1`) | → Ada | — | → Bob | both relationships kept, both **contradicted** |
| `Source` nodes | — | 2 | — | **added by B**. Quorum counts 1 of 1 stores with `Source` |

The tab opens as `Composed · 3 stores`. All three agents agree on Ada and release 2.4. The researcher alone records the two sources. Open **Conflicts · 2** to see the status of D-17, then press Down for the competing assignments on T-42. Both assignments count as one dispute. B has no matching decision or task. The status `superseded` is the coder’s assertion. This example has no recorded replacement decision.

To inspect the underlying graph with Cypher, run these queries separately.

```cypher
MATCH (n) WHERE n.rt_status = 'contradicted'
RETURN n, n.rt_sources, n.rt_conflicts LIMIT 25
```

```cypher
MATCH (task)-[r:ASSIGNED_TO]->(person) WHERE r.rt_status = 'contradicted'
RETURN task.id, person.name, r.rt_sources LIMIT 25
```

The second query shows Ada and Bob with the sources for each assignment. The task itself has no conflicting property.

### Reading agreement counts (GC9)

The preview offers **All** and each lower count down to two among included stores. A store with an exclusion keeps its letter and reason and contributes no votes. A second path to the same file is excluded so one database cannot supply two votes. The open graph shows the threshold for that snapshot. Expand **Agreement** for counts by node label and relationship type. The first number is the threshold capped by the number of stores with that label or type. The second is the number of stores that hold it. For a node with several labels, the engine counts each store holding any of those labels once.

One source alone cannot establish agreement, even at **1 of 1**. A conflict takes precedence over the threshold. The graph and its counts stay together until the user chooses **Recompose**, which applies the same choice to the new snapshot. See the [Compose controls](../screens.md#compose-stores).

## What exists

- **Fleet ontology groups** (`crates/relatitor-core/src/fleet/context.rs`, `table.rs`): cached ontology names, checked on request. Grouping matches the name with case, and all versions of a name share one group.
- **Compare → Contents** (`fleet/content.rs`, `content/fields.rs`) compares names, directed triples, typed values and vectors. Compose uses the same normalisation rule for the `name` property on nodes without a complete key.
- **Query across** (`fleet/across.rs`, `fleet/read.rs`): bounded parallel readers (at most three), one snapshot per store, and a failure or busy store reported per store without blocking the rest.
- **Search by meaning and Fleet context search** (`explore/meaning.rs`, `fleet/meaning.rs`): resolve the embedding model per store, and send text to OpenAI only after review.
- **Ontology** (`ontology.rs`, `engine/ontology.rs`): the stored document has `unique` and `must_exist` properties and relationship `max_count` (see `fixtures/src/ontology.yaml`).
- **[Compose](../../../crates/relatitor-core/src/fleet/compose.rs)** reads each participating snapshot and writes a temporary directory store. The [inspector](../screens.md#compose-stores) can explain why two records matched, show which stores supplied a property and distinguish an omitted field from a missing record or an excluded source.

## Constraints from existing decisions

- [ADR-0039](../../adr/ADR/0039-across-databases.md) keeps Query across results stacked by source. [Proposed ADR-0057](../../adr/ADR/0057-composing-stores-explicit-provenance-tagged-identity.md) describes Compose as a separate operation. A match uses ontology keys, normalised names or an accepted semantic suggestion. Engine IDs stay local to their snapshots.
- **ADR-0006 / ADR-0037 / ADR-0038:** source stores are only read. Listing never opens them. A busy store is reported and skipped.
- **ADR-0033 / ADR-0028:** semantic matching sends text to a provider. Say what leaves the device and ask before sending. Sharing choices belong to each store.
- **ADR-0004:** composition logic lives in `relatitor-core`. The UI asks the core and never builds Cypher.
- **ADR-0009 / ADR-0047:** Rust owns the graph and the page is a view. One graph surface per open database, so a composed graph is treated as one open database.
- The [agent context design](../agent-context-fleet/design.md) keeps searches and clarifications separate from composition.

## Open questions

The original planning questions have implementation answers on `main`. See [Composition in Fleet](../../architecture.md#composition-in-fleet) for the code and limits.

| Planning question | Current behaviour |
|---|---|
| Where does the graph live? | A temporary directory store opens as an ordinary read-only session. Closing the tab removes the store. **Save as .rl…** clones it to a new file. |
| What survives a save? | The copy keeps the three provenance properties where present and all competing relationships. Match explanations and support for each field belong to the temporary graph. |
| How large can the read be? | Each store contributes up to 60,000 nodes. For a larger store, select labels and preview again. The preview lists up to 1,000 labels per store. |
| Which matches can be reused? | Settings keep accepted pairs by ontology name, label, source paths, file identities and reviewed names. Recompose checks both ends. A moved or replaced source needs fresh review. |
| Which decision covers composition? | ADR-0057 proposes an amendment to ADR-0039. The design is approved and the ADR remains proposed. |
