# Browser verification

Run the [viewer build](README.md#build-and-run) from a fresh checkout
through `npm test`, including the synthetic fixture builder. Leave the
manual server stopped. Use installed Chrome for the page tests or set
`CHROME_PATH` to a compatible Chromium executable. Run the remaining
[Web viewer workflow](../.github/workflows/web.yml) commands from `web/`.

```sh
node --test budgets.test.js
node benchmark.js --ci
npm run test:inspection
./node_modules/.bin/playwright-core install chromium
npm run test:extension
```

No account, API key or web store is needed. The first install and build
need network access. The tests start temporary loopback servers and fresh
browser contexts. The two npm scripts compile the SDK consumer and stage
the local example, playground and extension. The last script requires
a Chromium build and policy that allow unpacked extensions. It fails if
the extension worker cannot start. Leave `EXTENSION_CHROME_PATH` unset
for Playwright's pinned Chromium.

Pull requests touching the workflow, browser assets, fixtures, crates or
toolchain run the matrix. It also runs on pushes to main and on manual
dispatch. Desktop checks run in their existing workflows.

## What the automated gates cover

| Surface | Evidence | Failure checks |
| --- | --- | --- |
| Static site | `npm test` opens JSON stores, switches tabs, runs Fleet reads and exercises schema, linked graphs, overlay, contents and snapshot differences. | Worker loss, read cancellation, limits, locked OPFS, unavailable storage, quota cleanup and wrong-source or stale replies. |
| SDK and live inspector | `test:inspection` uses real Wasm workers for memory and writer-held OPFS. It checks transactions, bounded refresh, trace, remount, revocation and the [playground](playground.md). | Held replies after revoke, overlapping local IDs, trap retirement, trace bounds and unauthorized operations. The protocol suite in `npm test` also tests two loopback origins, forged identities and replay. |
| Keyboard and privacy | `verification.test.js` follows Tab order in light and dark at 620 × 860 with the workbench at 125% CSS zoom. It compares two files, selects a node through its text alternative, closes dialogs and disconnects an embedded app. | Checks focus and occlusion, offline reads after load, unexpected network requests, a synthetic parameter in console or requests, page errors and changes in storage occupancy. |
| Simulated transport | `extension.test.js` and `panel.test.js` exercise sender checks and simulated JSON ports, including the packaged panel under its CSP with real SDK workers. | Rejects stale, oversized and wrong-direction frames. Verifies port cleanup, focus on Retry and no retained inspector on revocation. |
| Unpacked extension | `test:extension` loads the actual MV3 manifest, service worker, panel, SDK and viewer in a fresh persistent Chromium profile. The harness opens packaged panel pages directly and supplies the inspected tab ID. Timeline tests cover both embedded and unpacked connections. | Two tabs with identical source names and different results, subframe rejection, navigation, disconnect, reauthorization, storage occupancy and host writes after detachment. |
| Quickstart | `quickstart.test.js` runs the literal [guide](quickstart.md) worker and HTML with the packaged SDK and embed. | The worker commits a book, the inspector reads it and the host revokes and disposes it. |
| Budgets | `budgets.test.js` and `benchmark.js --ci` exercise bounded concurrency, repeated teardown and resource accounting. | The benchmark gates lifecycle and capacity invariants. Wall time and heap observations vary by machine. |

Use only generated test data. Storage probes compare local and session
storage counts, cookie length, IndexedDB databases, Cache Storage and
top-level OPFS entries before and after the flow. This catches new
persistence on clean origins. It cannot prove secure memory erasure.
The offline check covers an already loaded viewer. A cold launch still
needs access to the served assets.

## Reproducing keyboard regressions

- At narrow width, open `browser-a.rl` and `browser-b.rl`. In Fleet
  choose **Select open**, **Schema**, then **Compare selection**. Tab
  past the Retry buttons to the first Nodes cell. Press Right. The active
  cell must stay visible. Previously the sticky row header covered it.
  Cell text now wraps and small viewports use scrolling headers.
- In the [embedded example](embed.md), activate **Enable inspection**
  from the keyboard. The first enabled source checkbox must receive focus.
  Previously the attempted focus target was the disabled attach button.
  Space selects the source. Shift+Tab twice reaches **Attach selected**, and
  closing the inspector returns focus to **Enable inspection**.

## Evidence and manual checks

Local keyboard and simulated panel checks ran on Debian GNU/Linux 13,
Linux 6.18.64, Chromium 156.0.8078.79 and Node 24.22.3. This managed
browser disallows unpacked extensions. The
[initial unpacked panel run](https://github.com/johnymontana/relatitor/actions/runs/52028262110/job/160868278314)
passed both themes on Ubuntu 24.04 with Chrome for Testing 159.0.8154.6
(Playwright Chromium revision 1255). For subsequent runs use the workflow
job's OS, browser and Node diagnostics. These results apply to the tested
builds only.

**Manual checks remain unverified.** Follow the
[DevTools checklist](extension.md#verification) in a disposable profile.
Check actual registration, docking, hide/show, worker stop and reconnect.
Then repeat the keyboard steps in both themes at 100% and 200% browser
zoom with a screen reader. Check spoken source labels, checkbox state,
busy and disconnected status, graph table selection, focus after Escape,
and whether tabbing out of the frame is possible. Record OS, browser
build, assistive technology and version, theme, zoom, steps and result
per check. Keep evidence synthetic and omit query values and tickets.
