# Observing app commits

Enable changes separately on each development [registration](live.md).

```js
const {source} = registry.register({name:"Notes",kind:"memory",port,changes:true});
```

The authorized viewer gets a source-qualified observation counter per grant.
The app worker inspects the pinned binding's effect counters after successful
autocommits. A script can commit a prefix before failing. Each successful
effect in that prefix counts. Inside an explicit transaction, only commit
with a bookmark counts, once for the entire transaction. Ordinary reads,
no-effect updates, denied requests, errors and rollback don't count.
The counter describes this SDK path only. Other writers are untracked.

- **Change** counts observed effects since the connection opened. A bookmark
  identifies a commit where the binding supplied one. Each source has its
  own timeline. Reconnecting starts a new observation period.
- **Stale** identifies older results, catalog, inspector and comparison
  observations. Review and rerun Query, Query across or Compare manually
  if the change affects your work. Frozen rows keep their observation time.
- **Event gap** means the viewer missed a sequence number. Delivery uses
  the protocol's bounded event window. At capacity the registry retains
  only the newest invalidation per source and retries every 100 ms until
  delivery or detach. **Unknown freshness** also covers unrecognized
  effect statistics. A fresh read can't recover that missing history.
- **Updates untracked** means there is no event stream. Use manual refresh.
  A reported reset closes the affected tab. Authorize and review again
  before inspecting the replacement, which may reuse element IDs.

## Read policy

**Refresh live source** uses the built-in count and sample statements,
followed by eight catalog reads. Each is a separate observation. After
reviewing the source, enable **Auto-refresh overview and catalog** in its
Fleet preview to run only those eleven reads on a change. The toggle is
off initially and forgotten on close. There is no query polling, replay
of editor drafts, refresh of comparisons or implicit Explain.

Each source waits for 500 ms of quiet and starts at most once per two
seconds. One active refresh and a single dirty bit bound work during a
burst. A newer change invalidates pending results and schedules a trailing
refresh. A busy app pauses the attempt until the next change or manual
refresh. Hiding the page cancels automatic work and restores a pending
invalidation on return. Disconnect and expiry cancel all borrowed reads.
The graph keeps its camera and surviving selection. If an item leaves
the sample, it may still exist in the store.

After building the staged viewer run `node --test changes.test.js` from
`web/`. This covers a fake clock and real Chromium memory and writer-held
OPFS workers, including a 100-write burst with a failing final statement.
