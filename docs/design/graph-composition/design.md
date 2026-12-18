# Graph composition across Fleet stores

**Status: in design.** Started 18 December 2026 with `/gbuild:design`. Not yet approved.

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
| Provenance is stored in reserved properties on every node and relationship: `_sources` (store letters or names) and `_status` (`agreed`, `added` or `contradicted`). Conflicting values go in a per-property map. Cypher filters with, for example, `WHERE n._status = 'agreed'` | Plain Cypher works, and the ontology's labels and relationship types stay unchanged | Status labels mixed in with ontology labels, or source nodes linked by FROM relationships (heavier queries, and relationships can't point to relationships) |
| Fleet → Compose opens the result as an open database with its own tab and a `Composed · N stores` mode pill. Overview, Query, Explore, Ask and the inspector work as they do on a read-only store. The inspector also lists each element's sources and any conflicting values | All the existing tabs are reused. ADR-0047's one graph surface per open database applies unchanged | A separate composed panel inside Fleet with its own canvas and query box |
| Composition reads one snapshot per store and records each store's checkpoint. When a source's checkpoint moves, a banner marks the graph stale and offers Recompose. Recompose keeps the matches the user already reviewed | The view never reshuffles under the reader, and reviewing matches is work worth keeping | Recomposing automatically while following the sources live |
| v1 is bounded, and every limit is stated in words: at most 8 stores (as in Compare) and a node cap per store, set during planning by measurement. A store over the cap is composed only for the labels the user chooses | Agent memories can be large. A silent cut would make "agreed" and "added" wrong | Always choosing labels up front, or no cap |
| Ask works on the composed graph in v1. Its context explains the reserved properties, so "what do all the agents agree about X?" can plan Cypher on `_status` | Asking in plain language is the easiest way to explore what memories share. The ADR-0033 rules apply to the composed graph as one database | Leaving Ask out of v1 |

## Scope

In scope: in Fleet, choosing an ontology-name group or part of one; matching nodes; classifying every node, relationship and property value as agreed, added or contradicted; opening the result as a composed database with the existing tabs, Ask included; a stale banner and Recompose; optionally saving it as `.rl`.

Out of scope for v1: stores that don't share an ontology name, user-defined conflict rules, resolving contradictions or writing anything back to a source store, and recomposing automatically while sources change.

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

## Open questions

- When a store has no node of a given label, does it count against the quorum for that label's elements, or only stores that could hold the element?
- Semantic matching: what text is embedded per label, and which model is used when the stores record different embedding models?
- Reserved names: what happens when a source store already has a property called `_sources` or `_status`?
- Research for planning: can the embedded engine create a temporary in-memory store to load the combined graph into, and can it be saved as `.rl` with the existing clone path?
