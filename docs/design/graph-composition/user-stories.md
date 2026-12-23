# User stories for graph composition

As a developer running several agents whose memories share one ontology, I want to build one graph from them. In it I can see what the agents agree on, what each one adds and where they contradict each other, and I can query it like any other database.

The [approved design](design.md) covers GC1–GC14. [Compose](../screens.md#compose-stores) is available on `main` after v0.3.1. The [roadmap](../../../ROADMAP.md) distinguishes these features from the five [other candidates](#other-candidates). These stories extend the [agent context stories](../agent-context-fleet/user-stories.md) and the [existing Fleet stories](../user-stories.md).

## Choose what to compose

My planner, research and coding agents each keep a memory that names its ontology "Agent Memory". The planner uses version 1.3 and the other two use 1.2.

| Id | I want to | So that |
|---|---|---|
| GC1 | select an ontology-name group, or some of its stores, in Fleet and choose **Compose** | I start from stores that use one vocabulary, without picking paths by hand |
| GC2 | see before composing which stores will be read, their ontology versions, and any store that is busy, too large or uses `rt_sources`, `rt_status` or `rt_conflicts` | I know what the composed graph will and won't cover before waiting for it |
| GC3 | pick which labels to compose from a store over the 60,000-node cap | a large memory still takes part, and nothing is cut without my knowing |

## Decide what is the same thing

| Id | I want to | So that |
|---|---|---|
| GC4 | see nodes matched on the ontology's unique keys, then on normalised names, with how each match was made | I can trust automatic matches and see why two records became one |
| GC5 | review semantic match suggestions with their score and the two texts compared, accepting them one by one or all at or above a threshold I choose | "export API" and "legacy download endpoint" can become one concept, but only when I agree |
| GC6 | see what text will be sent for embedding, and to which model, before anything leaves the device | I control what each agent's memory shares with a provider |

## Read the composed graph

| Id | I want to | So that |
|---|---|---|
| GC7 | open the result as its own database, `Composed · 3 stores`, with Overview, Query, Explore and the inspector | I can use every tool I already know on the combined graph |
| GC8 | see the canvas coloured by agreed, added and contradicted, each with an icon or word, and switch back to label colours | the consensus, the additions and the conflicts are visible at a glance |
| GC9 | set the agreement quorum, for example 2 of 3, and see each count over only the stores that hold that label | one sparse memory doesn't empty the base, and silence never looks like disagreement |
| GC10 | filter the canvas to one store's contribution | I can see what a single agent knows that the others don't |
| GC11 | inspect which stores supplied each field and review every disputed value or target across the snapshot | I can follow a disagreement back to each agent's memory |

## Query and keep it

| Id | I want to | So that |
|---|---|---|
| GC12 | run Cypher that filters on `rt_status` and `rt_sources`, and ask questions such as "what do all the agents agree about the 2.4 release?" in Ask | I can query the consensus and the conflicts, not just look at them |
| GC13 | see when a source has changed since composing and choose Recompose, keeping the matches I reviewed | the graph stays honest without me redoing the review |
| GC14 | save the composed graph as a new `.rl`, provenance properties included | I can share it or hand it to another agent as a single context |

## Cases to try against the stories

- **Shared key (GC4).** All three stores hold `Person {id: 7}`. It becomes one node with `rt_sources = ['A', 'B', 'C']` and `rt_status = 'agreed'`.
- **Different words (GC5, GC6).** The planner's `Concept "export API"` and the researcher's `Concept "legacy download endpoint"` appear as a suggestion scored 0.86. Under a 0.9 threshold it waits for me, and nothing is sent until I approve the text and model.
- **Value conflict (GC11).** Decision D-17 has `status: "approved"` in the planner's memory and `"superseded"` in the coder's. The node omits `status` and keeps both values in `rt_conflicts` as JSON text.
- **A field in only one memory (GC9, GC11).** In a separate example, all three agents have D-17. Only the planner records a status. The decision counts as agreed. Its status shows the planner’s value and two omissions. If all three agents supply the same status, I can see all three sources for that value.
- **Two against one (GC9, GC11).** At a threshold of two, two agents record the same status and a third records a different one. The disagreement remains visible with all three sources.
- **Single-target conflict (GC11).** `ASSIGNED_TO` is declared `max_count: 1`. Task T-42 is assigned to Ada in A and to Bob in C. Both relationships stay, both are marked contradicted, and the inspector shows them side by side.
- **Absent label (GC9).** Only the researcher records `Source` nodes. They show as added by B, not as rejected by A and C, and the quorum for `Source` reads "1 of 1 stores with Source".
- **Quorum (GC9).** A, B and C all use the same relationship type. A particular link found only in A and B is “added by A, B” at a quorum of 3 and “agreed” at a quorum of 2.
- **Busy store (GC2).** The coder's `.rl` is held by its writer. Composition goes ahead with A and B, and the result says that C was not read and why.
- **Reserved name (GC2).** One memory already has an `rt_status` property. That store is left out with its reason, and the others compose.
- **Stale source (GC13).** The research agent writes a new note. The composed tab shows a stale banner. Recompose keeps the semantic matches I accepted.
- **Review from the keyboard (GC10, GC11).** In the [worked example](design.md#a-worked-example), filtering the canvas to B leaves both disputes in **Conflicts**. Down moves from the status of D-17 to the assignment on T-42. Tab moves into the evidence.
- **Ask on consensus (GC12).** For “Which decisions meet the agreement threshold?”, I check the generated query for `rt_status = 'agreed'` and inspect a returned decision to see who supplied each field.
- **Saved evidence (GC14).** After opening a saved copy, I can still query source letters, status and disputed values. The temporary inspector’s field evidence stays with the original tab.

## Other candidates

GC15–GC19 remain outside the approved scope. [#735](https://github.com/johnymontana/relatitor/issues/735) also suggests asking a question across an ontology group and comparing query fingerprints across stores.

| Id | I want to | So that |
|---|---|---|
| GC15 | choose which value wins in a contradiction inside the composed graph | the saved composition reads as one view |
| GC16 | stage a chosen value back into the store that disagreed, through edit mode and Review | I can correct an agent's memory from the comparison |
| GC17 | compose stores with different ontologies through a label and type mapping | agents with their own schemas can still be compared |
| GC18 | write my own contradiction rules, such as two relationship types that cannot both hold | domain-specific conflicts are found too |
| GC19 | follow sources live and recompose automatically | a long-running session stays current without my input |
