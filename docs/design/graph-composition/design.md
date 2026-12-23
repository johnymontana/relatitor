# Graph composition across Fleet stores

**Approved on 18 December 2026.** The [user stories](user-stories.md) cover 14 stories in scope (GC1–GC14).

## Destination

I can pick stores that share an ontology name in Fleet, build a temporary combined graph from them, see on one canvas what they all agree on, what each store adds and where they contradict each other, and run ordinary Cypher against that combined graph.

## The problem

Fleet can group stores by ontology name, compare their contents and run one statement against each store separately. That covers "what does each memory say?" It cannot answer "what do these memories say together?" For example: show me what all these graphs agree on as a base, then add what each one contributes that no other graph contradicts. Two agent memories that share an ontology are two partial views of one domain, and today Relatitor can only show them side by side.

## Decisions

| Decision | Why it matters | Alternatives set aside |
|---|---|---|
| Composition builds a temporary combined graph. It can be viewed and queried with full Cypher, and saving it as a new `.rl` is optional | Real Cypher over the combined graph answers questions that stacked results cannot, such as paths that cross what two agents each recorded | A view-only overlay with no query, or a materialized file with no view of agreement |
| Nodes match on the ontology's `unique` keys first, then on normalised names (the Contents rule), then on suggested semantic similarity. The user reviews the suggested matches | Agent memories rarely share keys and often use different words for one thing ("export API" and "legacy download endpoint") | Keys only (misses most real overlap), keys and names without semantics |
| Two kinds of contradiction in v1: different values for the same property on a matched node, and a relationship declared `max_count: 1` pointing to different targets in different stores | Both follow from the ontology, so no rule language is needed | Values only, or user-written conflict rules |
| Only stores in one ontology-name group can be composed. Versions may differ, and the differences are shown | A shared ontology name defines labels, keys and single-target relationships for every store involved | Any stores with a manual mapping, or an identical id and version only |
| "Agreed" uses a quorum the user sets. It defaults to every selected store and can be lowered (for example 2 of 3). An element below the quorum that nothing contradicts shows as "added by" its stores | One sparse memory shouldn't empty the base, and the user decides how much consensus counts | A fixed "all stores" rule, or a fixed majority |
| Key and name matches apply automatically. Semantic matches are suggestions with their score and the text compared. The user accepts them one by one or accepts all above a threshold they pick | Semantic matching sets recall and is also the riskiest kind of merge, so the user stays in control without clicking through every pair | Confirming every match, or merging above a fixed threshold automatically |
| v1 never resolves a contradiction. The combined graph keeps every conflicting value and target, tags each with its source and marks the element contradicted. Nothing is written back | Disagreement between agents is the finding. Resolving it, and any change to a source store, is separate work that can reuse edit mode and Review later | Picking a winner inside the composed graph, or staging the winner back into the source |
| Provenance is stored in reserved properties on every node and relationship: `rt_sources` (store letters or names) and `rt_status` (`agreed`, `added` or `contradicted`). Conflicting values go in a per-property map, `rt_conflicts`. Cypher filters with, for example, `WHERE n.rt_status = 'agreed'` | Plain Cypher works, and the ontology's labels and relationship types stay unchanged | Status labels mixed in with ontology labels, or source nodes linked by FROM relationships (heavier queries, and relationships can't point to relationships) |
| Fleet → Compose opens the result as an open database with its own tab and a `Composed · N stores` mode pill. Overview, Query, Explore, Ask and the inspector work as they do on a read-only store. The inspector also lists each element's sources and any conflicting values | All the existing tabs are reused. ADR-0047's one graph surface per open database applies unchanged | A separate composed panel inside Fleet with its own canvas and query box |
| Composition reads one snapshot per store and records each store's checkpoint. When a source's checkpoint moves, a banner marks the graph stale and offers Recompose. Recompose keeps the matches the user already reviewed | The view never reshuffles under the reader, and reviewing matches is work worth keeping | Recomposing automatically while following the sources live |
| v1 is bounded, and every limit is stated in words: at most 8 stores (as in Compare) and a node cap per store, set during planning by measurement. A store over the cap is composed only for the labels the user chooses | Agent memories can be large. A silent cut would make "agreed" and "added" wrong | Always choosing labels up front, or no cap |
| Ask works on the composed graph in v1. Its context explains the reserved properties, so "what do all the agents agree about X?" can plan Cypher on `rt_status` | Asking in plain language is the easiest way to explore what memories share. The ADR-0033 rules apply to the composed graph as one database | Leaving Ask out of v1 |
| A label's quorum counts only the stores that hold at least one node with that label. The view says, for example, "agreed by 2 of 2 stores with Decision" | A memory that never recorded a kind of thing hasn't disagreed about it. Silence must not look like a contradiction | Counting every selected store, so one store with no decisions keeps every decision out of the base |
| Semantic matching embeds each candidate node's `name` with one approved OpenAI model. It first shows what will leave the device. Accepted matches are kept by label, store path, file identity and name, and found again in the same read that composes. A replacement file requires fresh approval | Vectors from different models can't be compared. One model gives every fleet semantic matches. Under ADR-0028 and ADR-0033, approval comes before anything is sent | Stored vectors only, which gives a mixed fleet no semantic matches |
| Reserved properties use the `rt_` prefix. If a source store already uses one of these names, composing stops for that store and names the clash | Plain names such as `_status` are likely to appear in agent data. Failing loudly beats renaming the source's data without saying so | Keeping `_` names and renaming the source's clashing property |
| A new style mode colours the canvas by status (agreed, added, contradicted), each with an icon or word as ADR-0016 requires. This is the default on a composed graph. Label colours are one click away, and a store filter shows what a single store contributed | Overlap and conflict are what this view is for, so they show at a glance | Colouring by source store, or label colours with status only in the inspector |

## Scope

In scope: in Fleet, choosing an ontology-name group or part of one; matching nodes; classifying every node, relationship and property value as agreed, added or contradicted; opening the result as a composed database with the existing tabs, Ask included; a stale banner and Recompose; optionally saving it as `.rl`.

Out of scope for v1: stores that don't share an ontology name, user-defined conflict rules, resolving contradictions or writing anything back to a source store, and recomposing automatically while sources change.

## A worked example

Three agents keep memories that name their ontology "Agent Memory": the planner (A, version 1.3), the researcher (B, 1.2) and the coder (C, 1.2). In Fleet I select the group and choose **Compose**. The preview lists all three stores and their versions, notes that the minor version difference changes no keys, and shows that nothing will be sent until I review semantic matches.

| Element | A | B | C | Composed result (quorum 3) |
|---|---|---|---|---|
| `Person {id: 7, name: "Ada"}` | yes | yes | yes | **agreed**, `rt_sources = [A, B, C]` |
| `Release {version: "2.4"}` | yes | yes | yes | **agreed** |
| `Concept "export API"` / `"legacy download endpoint"` | "export API" | "legacy download endpoint" | other concepts only | semantic suggestion scored 0.86. Once I accept it, the two names share one node, **added by A, B** |
| `Decision D-17`, `status` | `"approved"` | — | `"superseded"` | **contradicted**. `rt_conflicts.status` holds both values with their stores |
| `Task T-42 -ASSIGNED_TO-> Person` (`max_count: 1`) | → Ada | — | → Bob | both relationships kept, both **contradicted** |
| `Source` nodes | — | 12 | — | **added by B**. Quorum counts 1 of 1 stores with `Source` |

The tab opens as `Composed · 3 stores`, coloured by status. All three agents agree on Ada and release 2.4. The researcher's sources and the shared export concept are additions. Choose **Conflicts** to inspect D-17 and the assignment for T-42. The two competing assignments count as one dispute. The researcher knows Ada but never recorded an assignment, so only the planner supports the link to Ada. The status `superseded` is the coder’s assertion. This example has no link to a replacement decision.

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
- **Compare → Contents** (`fleet/content.rs`, `content/fields.rs`): per-store field mappings, the normalisation rule (`NORMALIZATION`), and overlap of names, directed triples, typed values and vectors. The name match and the per-store mapping can be reused.
- **Query across** (`fleet/across.rs`, `fleet/read.rs`): bounded parallel readers (at most three), one snapshot per store, and a failure or busy store reported per store without blocking the rest.
- **Search by meaning and Fleet context search** (`explore/meaning.rs`, `fleet/meaning.rs`): resolve the embedding model per store, and send text to OpenAI only after review.
- **Ontology** (`ontology.rs`, `engine/ontology.rs`): the stored document has `unique` and `must_exist` properties and relationship `max_count` (see `fixtures/src/ontology.yaml`).
- **Stores in memory:** an unbootstrapped Markdown vault already opens as a read-only store in memory, so the engine has some in-memory path.

## Constraints from existing decisions

- **ADR-0039** says results across stores are stacked, the app does no joins and equal node IDs carry no shared identity. Composition builds an explicit identity across stores and runs queries over it. It needs a new ADR that extends or supersedes ADR-0039. Identity comes from keys and matches the user reviews, never from node IDs.
- **ADR-0006 / ADR-0037 / ADR-0038:** source stores are only read. Listing never opens them. A busy store is reported and skipped.
- **ADR-0033 / ADR-0028:** semantic matching sends text to a provider. Say what leaves the device and ask before sending. Sharing choices belong to each store.
- **ADR-0004:** composition logic lives in `relatitor-core`. The UI asks the core and never builds Cypher.
- **ADR-0009 / ADR-0047:** Rust owns the graph and the page is a view. One graph surface per open database, so a composed graph is treated as one open database.
- The agent-context design (`../agent-context-fleet/design.md`) listed "a merged graph" as out of scope for that workflow. This design is where that work goes.

The decision is recorded in [ADR-0057](../../adr/ADR/0057-composing-stores-explicit-provenance-tagged-identity.md), which amends ADR-0039.

## Open questions

Every product question is settled. These need code to answer and become `research` nodes in `/gbuild:plan`:

- Can the embedded engine create a temporary in-memory store to load the combined graph into, and can it be saved as `.rl` through the existing clone path (`operate/` clone)?
- What node cap per store keeps composing and opening under a few seconds on representative agent memories? This sets the v1 cap.
- Can the composed store fit into `session.rs` as a new `StoreForm` or session kind, so that the existing tabs, Ask and the graph surface take it without special cases?
- Where are reviewed matches kept for Recompose? Settings (ADR-0051) keys stores by canonical path. Check how matches survive a source being moved or rewritten.
- Which ADR does this need: one that extends ADR-0039 (stacked results stay the default and composition is an explicit, provenance-tagged identity) or one that supersedes it? It is written as its own pull request.
