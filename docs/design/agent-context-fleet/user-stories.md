# User stories for agent context in Fleet

As a developer working with several local agents, I want to choose contexts by agent or shared ontology name, find what each recorded about a topic and check the sources. I can then propose a linked clarification in another agent's context and decide whether to commit it.

The [approved design](design.md) covers 17 stories (AF1–AF5 and AF11–AF22), available in v0.3.1. On `main`, [Since review](../screens.md#since-review) (AF6), [recorded retrievals](../screens.md#recorded-retrievals) (AF7) and [cited handoffs](../screens.md#copy-a-cited-handoff) (AF8) bring the total to 20. AF9 has a read-only review. Its correction step and AF10 remain [open](#other-candidates). See the [roadmap](../../../ROADMAP.md), [original Fleet stories](../user-stories.md) and [graph composition stories](../graph-composition/user-stories.md).

## Find the right contexts

My docs agent has years of conversations. My coding agent keeps separate project databases. Each test run leaves a small graph behind. I need to know whether we can remove the export API in release 2.4.

| Id | I want to | So that |
|---|---|---|
| AF1 | check and correct the agent, project or run names that Fleet suggests from paths and metadata | I can select the right contexts and leave out backups and unrelated projects |
| AF22 | check ontology names on demand and use the cached groups for search or comparison | I can find related contexts across projects even when every database has a different filename |
| AF2 | search those contexts once for “export API” and see the matching passage, agent and database together | I can find the discussion without knowing what each graph calls a decision |
| AF3 | see which databases supported text, connected evidence and search by meaning, and where a read was limited or skipped | I know whether the test agent had no matches or its database was busy |
| AF16 | find a reference to the “legacy download endpoint” when I search for “export API”, and see why it matched | I can investigate the same concept under different names |
| AF19 | see why a database cannot search by meaning and get guided setup while I continue with text and graph results | I can investigate now and include that database in a later semantic search |

For example, `docs.rl` and `exporter.rl` both name their ontology “Agent Memory”. I select that group, check the versions and add `run-81.rl` from “Test Results”. I can also use the group to compare the two memory graphs before choosing which to search.

## Understand an unfamiliar graph

One database describes its memory model in an ontology. Another uses a custom schema shared across test runs. A third has only labels and properties.

| Id | I want to | So that |
|---|---|---|
| AF17 | see how the stored ontology and observed schema led Fleet to suggest a claim, its text and a path to its source | I can confirm that the proposed interpretation matches what the agent records |
| AF18 | correct a suggestion or define and reuse my own mapping for a custom schema | I can interpret repeated runs consistently without editing the agent's ontology |
| AF11 | continue with generic search and graph browsing when a mapping is missing or incomplete | I can still investigate a one-off test graph without configuring it first |

## Follow the evidence

The coding agent has a task labelled “Remove export API in 2.4”. The docs agent records “Keep the legacy download endpoint available through 2.4”. The test agent has a passing compatibility test.

| Id | I want to | So that |
|---|---|---|
| AF4 | see connected evidence alongside a match, follow the actual path to its source and return to my search | I can read the original wording and tell when a source is missing |
| AF5 | compare the records with their dates, project, release and sources where available | I can distinguish a proposed task, an approved decision and an observation |
| AF7 | check which runs recorded a retrieval of the selected decision and inspect the event | I can distinguish a recorded retrieval from a citation and see when the evidence is incomplete |
| AF8 | choose a few records and sources, review exactly what I will share and copy a handoff for the next agent | I can pass on the decision without exposing an unrelated conversation |

In this example the docs agent's graph links a statement to a message citing release decision D-17. I check that the endpoint is the same one. The decision promises support through 2.4. The passing test tells me what works today. It says nothing about how long we promised to support it.

## Add a linked clarification

I want the coding agent to have the release decision before it acts on the task. My proposed clarification is “Keep the export API through 2.4. Revisit removal after 2.4.” The source is D-17.

| Id | I want to | So that |
|---|---|---|
| AF12 | select the decision and its citation, choose the coding agent's project database and review what will be shared | I can leave the rest of the conversation private |
| AF20 | review a short excerpt alongside its source reference and choose exactly which words travel with the clarification | I can verify the original wording even after a temporary source database disappears |
| AF13 | preview the new clarification, its citation to D-17 and its link to task T-42 using the destination's vocabulary | I can keep the original task and its history intact |
| AF21 | use an existing type and relationship, or review a proposal for new ones separately when no mapping fits | I can decide how this graph represents a clarification before I commit one |
| AF14 | check the proposed clarification against the current task and any notes already attached | I can avoid adding duplicate or obsolete guidance |
| AF15 | review the exact changes and validation results, then commit the clarification and link together or discard both | I control what reaches the chosen database and can verify the outcome |

After a successful commit I can inspect the resulting record. If the agent logs retrievals and the decision has a unique stored ID, I can check which runs retrieved that decision in Search contexts (AF7). Even a recorded retrieval cannot tell me whether the agent followed the guidance.

## Cases to try against the stories

- **One ontology name, two versions (AF22).** I find versions 1.2 and 1.3 of `Agent Memory` in one group and can select both. `Agent memory` stays in a separate group because names are case-sensitive.
- **Read-only check (AF22).** I choose two databases and run **Check ontology names**. Fleet reads just those databases without changing them. Reopening Fleet or switching grouping shows cached results and the last check time without opening any databases.
- **Unknown membership (AF22).** I can distinguish a database with no stored ontology from one Fleet could not check. I can retry a locked database later. A confirmed rename moves that database to the new group after refresh.
- **Missing vector index (AF19).** The test run still returns a text match. I can open the setup guide, see what is missing and close it without losing results or changing the database.
- **Partial search (AF3).** The test agent holds its `.rl` file open. The other two contexts return results. I can tell that the tests remain unchecked. A search limited to titles also states that limit.
- **Missing source (AF4).** A summary has no source link. I can inspect it and see that I cannot verify the original message from this graph.
- **Shared source (AF5).** Two agents cite D-17. I can see both references when I compare their records and recognise that I have one underlying decision.
- **A citation without a retrieval (AF7).** A task cites D-17. Only run 81 has an event linked to D-17. I can inspect that event. If the store lacks the mapped event pattern altogether, I can tell the check was inconclusive.
- **An outdated handoff (AF8).** I select passages from T-42 and D-17. If a source changes before I choose Copy, the clipboard stays unchanged.
- **Similar wording (AF16).** A result about a different download endpoint looks promising. I can see that it matched by meaning and check its project and source before using it.
- **Ontology drift (AF11, AF17, AF18).** The ontology declares a source relationship that the agent no longer writes. I can inspect actual edges, correct the mapping or browse without one.
- **Different schemas (AF12, AF13).** The docs agent stores a `Statement` linked to a `Message`. The coding agent stores a `Task` with linked notes. I can see which note and relationship Fleet will add and exactly which source details they will contain.
- **Busy or changed destination (AF14).** The coding agent is writing or has already corrected the task. I can tell why the edit cannot proceed or see the revised task before committing anything.
- **Deleted source (AF20).** I can read the exact excerpt I approved and its reference to D-17. Fleet reports that the original is unavailable. The rest of the source conversation stayed private.
- **No suitable link (AF21).** I can review a proposed `Clarification` type and `CLARIFIES` relationship, decline them and keep my draft. If I approve and save an ontology change, Fleet still waits for me to review and commit the actual note.
- **Discarded clarification (AF15, AF21).** Discard adds no note or relationship. Any separately confirmed ontology save remains in effect.

## Since review

| Id | I want to | So that |
|---|---|---|
| AF6 | return after an overnight run and see which contexts changed since my last review, with new records where the graph supports that comparison | I know where to resume without rereading every conversation |

## Other candidates

[Find references](../screens.md#find-references-to-a-decision) already separates active tasks from history, approved exceptions and text matches. I can open the original decision in Explore and return to the list. To draft a correction today, I return to the search results and choose a citation and a task in [Compare records](../screens.md#add-a-linked-clarification).

| Id | I want to | So that |
|---|---|---|
| AF9 | start a clarification for one eligible task directly from Find references ([#707](https://github.com/johnymontana/relatitor/issues/707)) | I can fix the affected projects while preserving historical records and exceptions |
| AF10 | review last activity and verified backup coverage before archiving a context ([#708](https://github.com/johnymontana/relatitor/issues/708)) | I can clean up after a release without mistaking an idle agent for an abandoned one |
