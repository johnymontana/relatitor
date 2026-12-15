# User stories for agent context in Fleet

As a developer working with several local agents, I want to find what each recorded about a topic, check the sources and propose a change to another agent's context. I decide whether to commit it.

The [design](design.md) records the agreed direction. The stories below explore how it could work. They extend the [existing Fleet stories](../user-stories.md) and keep their IDs from the first discussion.

## Find the right contexts

My docs agent has years of conversations. My coding agent keeps separate project databases. Each test run leaves a small graph behind. I need to know whether we can remove the export API in release 2.4.

| Id | I want to | So that |
|---|---|---|
| AF1 | distinguish the docs agent, the coding agent's project and the relevant test run, even when the databases are all called `memory.rl` | I can select the right contexts and leave out backups and unrelated projects |
| AF2 | search those contexts once for “export API” and see the matching passage, agent and database together | I can find the discussion without knowing what each graph calls a decision |
| AF3 | see what each search covered, including skipped, limited and unavailable sources | I know whether the test agent had no matches or its database was busy |
| AF11 | search a custom graph and see which fields and relationships Fleet can interpret | I can still use the test results even when the test agent stores no conversations |

## Follow the evidence

The coding agent has a task labelled “Remove export API in 2.4”. The docs agent records “Support the export API through 2.4”. The test agent has a passing compatibility test.

| Id | I want to | So that |
|---|---|---|
| AF4 | follow a claim to the message, document or test it cites and return to my search | I can read the original wording and tell when a source is missing |
| AF5 | compare the records with their dates, project, release and sources where available | I can distinguish a proposed task, an approved decision and an observation |

In this example the docs agent's graph links a statement to a message citing release decision D-17. The decision promises support through 2.4. The passing test tells me what works today. It says nothing about how long we promised to support it.

## Propose a change to another agent's context

I want the coding agent to have the release decision before it acts on the task. My proposed clarification is “Keep the export API through 2.4. Revisit removal after 2.4.” The source is D-17.

| Id | I want to | So that |
|---|---|---|
| AF12 | select the decision and its citation, choose the coding agent's project database and review what will be shared | I can leave the rest of the conversation private |
| AF13 | see how the clarification would appear in the destination graph, including any affected task and fields that have no clear match | I can check that the change preserves the meaning of the original decision |
| AF14 | compare the proposed change with the destination's current records and resolve a conflict or duplicate before approving it | I can avoid replacing a newer decision or adding the same one twice |
| AF15 | review the exact changes and validation results, then commit or discard them | I control what reaches the chosen database and can verify the outcome |

After a successful commit I can inspect the resulting record. Evidence that an agent subsequently retrieved it would require a separate run record (AF7).

## Cases to try against the stories

- **Partial search (AF3).** The test agent holds its `.rl` file open. The other two contexts return results. I can tell that the tests remain unchecked. A search limited to titles also states that limit.
- **Missing source (AF4).** A summary has no source link. I can inspect it and see that I cannot verify the original message from this graph.
- **Shared source (AF5).** Two agents cite D-17. I can see both references when I compare their records and recognise that I have one underlying decision.
- **Different schemas (AF11, AF13).** The source has a `Statement` linked to a `Message`. The destination has a `Task` with a description. I can check the proposed wording and where the citation would go before any change.
- **Busy or changed destination (AF14).** The coding agent is writing or has already corrected the task. I can tell why the edit cannot proceed or see the revised task before committing anything.
- **Declined proposal (AF15).** I discard the proposal. All three agent databases retain their original contents.

## Other candidates

| Id | I want to | So that |
|---|---|---|
| AF6 | return after an overnight run and see which contexts changed since my last review, with new records where the graph supports that comparison | I know where to resume without rereading every conversation |
| AF7 | check whether a particular run retrieved the decision, when the agent records that link | I can distinguish a missing decision from one the agent never consulted |
| AF8 | choose a few records and sources, review exactly what I will share and copy a handoff for the next agent | I can pass on the decision without exposing an unrelated conversation |
| AF9 | find other contexts that still quote a superseded decision and review a correction for each one | I can fix the affected projects while preserving historical records and exceptions |
| AF10 | recognise which project contexts are still in use and which are old experiments before backing them up | I can clean up after a release without mistaking an idle agent for an abandoned one |
