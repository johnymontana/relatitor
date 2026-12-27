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

## Trace the launch decision

Start from a fresh demo. For the panel, load the unpacked extension and open
Relatitor in this tab's DevTools. Paste its ID in the demo and choose
**Offer to DevTools**, then **Connect** in the panel. For the embedded
version use **Enable inspector**. Use one connection at a time.

1. Attach all three sources and run the first example from Query across.
   Open **Timeline**. In the host choose **Start trace**, then **Run failing
   read**. The Knowledge error has no query text. Check **Include statement
   text** and start tracing again to clear that history and opt in.
2. **Retrieve evidence** returns Friday from the release memo E-17. Select
   the Knowledge read. Supply `{"key":"C-17"}` and choose **Explain read**.
   Look for the separate inspector event. The Conversation write creates
   the USED edge to E-17. Selecting it runs nothing. Confirm the citation
   with the second example after comparing captures.
3. Select Memory in Timeline and **Pin last read**. Stage and roll back.
   **Capture again**, map Claim.key and Evidence.key, then compare. Expect
   no changes. Return, stage and commit. Capture again and compare. Expect
   Launch.day to change from Thursday to Friday. Check the capture times
   and observed sequence numbers. A stale baseline can show a direct
   property change but cannot prove global additions or removals.
4. **Revoke trace**, **Revoke access**, then **Remove demo data**.
