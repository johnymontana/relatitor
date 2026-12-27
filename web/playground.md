# Launch review

Use a clean local origin and synthetic data only. After the [viewer build](README.md#build-and-run)
run `node run-playground.js` in `web/`. Open the printed loopback URL in
Chrome. Keep the local server running. After the dependencies and build
outputs are available the walkthrough works without an internet connection.

The worker owners model three independent observations of launch claim C-17.
Memory and Conversation are ephemeral. Knowledge has an exclusive OPFS writer
in a fresh, random `relatitor_play_` directory. The host names the store at
startup. Keep the page open through cleanup.

| Registration | Nodes | Edges | Initial claim | Evidence |
| --- | ---: | ---: | --- | --- |
| Memory | 2 | 1 | Launch, Thursday | E-17 |
| Knowledge | 2 | 1 | Launch, Friday | E-17 |
| Conversation | 4 | 3 | Launch and Echo, both Thursday | E-17 and Retrieval 1 |

1. Choose **Enable inspector**. Review and attach all three workers in Fleet.
   Select open databases, then choose **Query across**. Expand the host's
   **Example reads and expected answers** for the statement and parameters.
2. Run the following with `{"key":"C-17"}`. Expect 1, 1 and 2 rows.
   Inspect each returned Claim. The text and evidence key identify the original
   record even when two workers use the same local ID.

```cypher
MATCH (c:Claim {key:$key})-[r:CITES]->(e:Evidence)
RETURN c,r,e ORDER BY c.name LIMIT 10
```

3. In **Compare graphs** choose Memory and Knowledge. Link Claim by key,
   add Evidence by key and select Launch. Compare the two original days.
   Choose Conversation as the second result to see two candidates. Return
   to results.
4. In **Snapshot differences**, freeze Memory as baseline. Return to
   results. Choose **Stage Friday** on the host. Run the read again.
   Memory is busy and the other two still answer. Roll back and rerun.
   Memory still says Thursday. Stage again, commit and rerun. In Snapshot
   differences freeze Memory as candidate from this new result. Map Claim
   and Evidence by key on both sides. Compare to see one changed day.
5. **Retrieve evidence** reads the memo in Knowledge and records another
   Retrieval in Conversation. Run the second example with empty parameters.
   Only Conversation returns rows, one for Retrieval 1 and one for Retrieval 2,
   each pointing to E-17.
6. **Disconnect conversation** revokes the old roster. Re-enable inspection
   to query the remaining two. **Reset demo** restores the initial fixture
   and revokes access. It can be repeated. **Remove demo data** terminates the
   three owners and removes only this page's generated OPFS directory.
   If the tab closes beforehand, use the browser's OPFS tools to remove only
   that recorded demo directory under `relate/`. Keep other application data.
