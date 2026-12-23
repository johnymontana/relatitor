# Record decision evidence in agent stores

**Does the coding agent still rely on the old download endpoint?** In this example the policy store says the decision was superseded. The coding store still calls it approved. We can trace one affected task and two recorded reads. Neither read tells us which endpoint the agent used.

This guide is for people who populate Relate stores. It uses [Relatitor desktop from source](../README.md#build-and-run-from-source) and runs locally without a model. For a read-only introduction with data already supplied, try [`compose-demo`](start-words.md#compose-demo). That example has different data and no recorded replacement.

## Create three disposable stores

Use your Relate writer to create three new, empty stores in one test folder. Run each of the following **write statements once in its own store**. For the Compose step, save the same [Release Memory ontology](examples/release-memory.yaml) in each store. It declares `id` unique per label so Compose can match the copies. You can paste the YAML in the [Ontology editor](tour.md#ontology), validate it and review the diff before saving. Checkpoint the stores and close the writers.

### 01-policy.rl

Record the replacement as a directed link from the new decision to the old one. Keep the old wording so you can check references to it.

```cypher
CREATE (a:Decision {id:'D-17', project:'Exporter', release:'2.4',
                    text:'Keep the legacy download endpoint',
                    status:'superseded', owner:'Release team'}),
       (b:Decision {id:'D-18', project:'Exporter', release:'2.5',
                    text:'Use the signed download endpoint', status:'approved'}),
       (b)-[:SUPERSEDES]->(a)
```

### 02-coder.rl

Keep the stored decision ID, project, release and wording identical to the source. The two citations below deliberately refer to the same task. Record each access separately, with the run ID and time on the event.

```cypher
CREATE (a:Decision {id:'D-17', project:'Exporter', release:'2.4',
                    text:'Keep the legacy download endpoint', status:'approved'}),
       (b:Decision {id:'D-18', project:'Exporter', release:'2.5',
                    text:'Use the signed download endpoint', status:'approved'}),
       (task:Task {id:'T-42', title:'Maintain the existing endpoint',
                   project:'Exporter', release:'2.5', status:'Open'}),
       (task)-[:CITES]->(a), (task)-[:CITES]->(a),
       (:Retrieval {id:'E-1', run_id:'coder-41',
                    timestamp:'2026-12-01T09:30:00Z'})-[:RETRIEVED]->(a),
       (:Retrieval {id:'E-2', run_id:'coder-42',
                    timestamp:'2026-12-02T12:20:00Z'})-[:RETRIEVED]->(b)
```

### 03-research.rl

This store has no status or owner for D-17. Its tasks illustrate three different reasons to leave a task out of the active count.

```cypher
CREATE (a:Decision {id:'D-17', project:'Exporter', release:'2.4',
                    text:'Keep the legacy download endpoint'}),
       (:Task {id:'T-71', title:'Archive the old test matrix',
               project:'Exporter', release:'2.4', status:'Closed'})-[:CITES]->(a),
       (:Task {id:'T-72', title:'Support an approved migration window',
               project:'Exporter', release:'2.5', status:'Open',
               exception:'approved'})-[:CITES]->(a),
       (:Task {id:'T-73', title:'Discuss D-17 with the policy team',
               project:'Exporter', release:'2.5', status:'Open'})
```

## Check the evidence

In **Fleet → Watch folder…**, choose the folder and check the three stores. Each question has a different starting point.

| Question | Action | Expected result |
|---|---|---|
| Where do the agents disagree? | [Compose](tour.md#compose-stores) the three stores and open **Conflicts** for the disputed status. [Select D-17 in the graph](tour.md#check-field-evidence) to inspect its owner. | One disputed field, `status`. Policy says superseded and coder says approved. Research omits it. Only policy supplies `owner`. |
| Which tasks need review? | In **Search contexts…**, search locally for `legacy download endpoint`. On D-17 in **01-policy**, choose [Find references](tour.md#find-references-to-a-decision). | D-18 replaces D-17 for 2.5. T-42 counts once with two paths. T-71 is historical, T-72 has an approved exception and T-73 is a text mention. |
| Which runs retrieved which record? | Back in the results, choose [Retrievals](tour.md#recorded-retrievals) on D-17 in **02-coder**. Check the defaults. Repeat on D-18 by searching for `signed download endpoint`. | Only `coder-41` retrieved D-17 in these logs. Only `coder-42` retrieved D-18. Policy has no event logging. |

**Why the selected source matters.** The policy store has the replacement link. Starting from the coder’s D-17 leaves the replacement unconfirmed. Retrievals likewise reads the store behind the selected result. Choose **Show query** to inspect the local read.

## Observe a later run

Close any open sessions on the coder store. Preview **02-coder** in Fleet and choose [Mark reviewed](tour.md#since-review). Turn on **Since review** to hide the unchanged store. For an optional change, use your writer to run this statement once in the **same disposable coder store**, checkpoint it and close the writer.

```cypher
MATCH (d:Decision {id:'D-18'})
CREATE (:Retrieval {id:'E-3', run_id:'coder-43',
                    timestamp:'2026-12-03T10:00:00Z'})-[:RETRIEVED]->(d)
```

When **02-coder** reappears as **Changed**, click its row to preview it again. Choose **Read additions** before marking it reviewed again. One newly observed node should appear. Inspect E-3 and check its run ID. This comparison uses local node numbers, which can be reused. A full edit or deletion history would require separate logging.

## Adapt an agent’s schema

- **Decisions.** Give each decision a unique stored string or integer `id`. Use consistent types and nonempty text for `project`, `release` and `text`. A different project or even a change in the quoted wording leaves a cross-store citation unverified. The reference check uses the specific labels and properties shown above, independently of Compose’s matching rules.
- **Tasks.** Fleet follows `Task → CITES → Decision` and `Task → EXTRACTED_FROM → Message → CITES → Decision`. An active task needs the same project, a verified replacement release and a status of `open`, `active`, `in progress` or `in_progress` (case-insensitive). Record approved exceptions explicitly. An ID in free text is only a lead.
- **Retrievals.** Map the event label, run ID property, timestamp property and directed relationship for the current store and search. Keep the target’s stored ID unique. A run ID can be text, an integer or a UUID. Use a consistent timestamp format such as the UTC strings above. Emit an event only when a run actually retrieves a record.
- **Coverage.** Check warnings before interpreting an empty list. A busy or changed source, a missing event pattern or a capped read can leave the answer unknown. See [decision scan limits](architecture.md#decision-references-and-retrievals) and [recorded retrievals](design/screens.md#recorded-retrievals).
