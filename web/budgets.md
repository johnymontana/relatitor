# Browser resource budgets

The viewer can bound admitted input, scheduled work and the wire data it
keeps. Total memory also includes app-owned engines, decoded Rust models,
Wasm linear-memory high-water marks, JS objects, GPUI, DOM, NVL, fonts and GPU
resources. A successful small benchmark does not guarantee a store fits on a
particular device.

## Reproduce

Use the [fixture and build steps](README.md) and an installed Chromium. Set
`CHROME_PATH` if Chrome is not on its usual channel. The larger synthetic
fixture is optional. The full run needs a fresh output path.

```sh
# From the repository root after building fixtures and web/dist/site
work=$(mktemp -d)
cargo run --locked -p relatitor-core --example benchmark_bundle -- "$work/pressure.rl"
cd web
node --test budgets.test.js pool.test.js
node benchmark.js --ci
node benchmark.js "$work/pressure.rl" > "$work/report.json"
```

The short run exercises one, three and eight registrations, plus two
close/reopen cycles. The full report adds a large file and 25 cycles. Both
use real app workers with the pinned binding, a localhost-only staged viewer
and fresh browser storage. No store data or query text appears in the JSON.
The correctness checks cover queued work, saturation, graph rendering,
trace delivery, retained captures and teardown. Wall times, heap samples
and frame intervals are informational. Host load and GPU acceleration can
change them considerably.

The deterministic Node tests lower the source, queue, byte, response,
history and timeout limits. They exercise 25 watchdog expiries with a
nonresponding owned worker and a stalled borrowed request while a healthy
source still answers. Snapshot timeout terminates only its owned worker.
A borrowed timeout aborts the proxy. The application retains its worker.
A failed open can be retried after closing a source. A rejected result
can be retried with fewer rows, columns or databases.

## Defaults and rationale

| Resource | Admission or retention policy | Rationale |
| --- | --- | --- |
| Snapshot workers | Four resident, 32 MiB per file and 64 MiB aggregate input | Keep two near-cap inputs or several small ones. Reserve saved copies at full size until known. A named OPFS handle consumes a slot even without a file buffer. |
| Borrowed sources | Eight per connection | The host already owns the engines. Borrowing adds no duplicate database worker. Host and viewer memory still add up. |
| Dispatch | Three active, one per source, at most two automatic | Leave capacity for an interactive request during continuous changes. User jobs run ahead of queued refreshes. |
| Pending jobs | 24 waiting across all sources, six per source | Two turns for each of 12 possible sessions and room for a short burst on one. Opening also consumes a turn. Reject before adding a promise to the queue. |
| Deadline | 30 s engine default, 60 s pool watchdog after dispatch | Allow startup and transfer. App inspection may set a shorter deadline. Pending reads share their source's failure. |
| Wire response | 8 MiB per result | Three simultaneous replies can carry 24 MiB before copies. Check text length before UTF-8 encoding. Owned workers and the app protocol check before sending. A narrower local pool cap also checks borrowed responses. |
| Query across | 16 MiB admitted wire data, 256 columns, 250,000 aligned cells, 1,000 displayed rows per target | Bound alignment cost, including sparse columns. A refused target leaves other results available. |
| Query history | Up to three observations within 24 MiB of serialized reports plus drafts | Allow one full run plus a smaller prior result. Skip older observations that do not fit. Revoking part of a mixed run conservatively retains its original charge. |
| Frozen comparisons | Two captures up to 8 MiB each, 16 MiB combined matching input | Keep the existing capture if its replacement is too large. Release on discard or live revocation. |
| Trace | 128 events and 128 KiB per source | A bounded ring for each consenting source limits eight streams to 1 MiB of serialized events. Full histories evict older events. |

The 128 MiB graph and 16 MiB expression limits apply within engines.
Retained input bytes, active transfers and history charges are separate
measurements. Serialized byte counts exclude backing allocations, parsing,
duplicate columns and copies held by the renderer. A projected maximum
is not a supported simultaneous workload. This run does not verify eight
near-limit stores, mobile GPUs or low-memory devices.

## Measurement method

The JSON schema has `version: 1`. All byte counts are integers. Timing fields
end in `Ms`. `coldMs` measures navigation through the viewer's ready signal.
Each entry in `workloads` records attachment through initial samples and
catalogs, Query across through a browser frame after both NVL render
callbacks (one source measures the table), and the largest observed
animation-frame interval during that window. Query-to-render includes
freezing two captures in the multi-source runs. The app reads are 32
serialized in-worker scalar queries before and after metadata tracing.
See [the trace benchmark](trace.md) for warmed alternating trials.

`active` records logical reservations and scheduler counters. Peaks and
accepted transfer bytes are cumulative within one viewer. `wireBytes` is
the measured per-workload delta for successful pool wire reads.
`historyBytes`, `captureBytes` and `traceBytes` count retained serialized
payloads. `dom` counts top-document elements. The Chromium DevTools Protocol
`Runtime.getHeapUsage` samples the main isolate's heap, embedder heap and
backing storage. It excludes separate worker heaps and GPU allocations.
No forced GC is performed. Live counters returning to baseline demonstrate
resource release. An allocator may keep pages for reuse.

Each repeat cycle keeps two app workers, reauthorizes them, opens a fresh
file worker and renders two comparison panes. It then detaches the app
and releases the file. Each cycle compares active workers, source tabs,
iframes, comparison graphs, media-query change listeners, capture slots,
history, trace bytes, reserved inputs and queued or active requests with
the pre-attach baseline. The two app workers are disposed only by the host
at the end. The full run times a separate near-limit input on a fresh pool
and checks a narrower read succeeds after an oversized result.

## Local results

A full run with the Timeline integration at `85f8f27` used
headless Chromium 156.0.8078.79 at 1200 × 780 on
Linux with Node 24.22.3, AMD EPYC 9V74 and a shared container limited to
four CPU cores and 16 GiB. The viewer became ready in 2908 ms.
The initial page had an empty cache. Each workload used fresh memory owners
and a single synthetic Book per owner.

| Sources | Peak active / waiting | Attach ms | Query to render ms | Longest frame gap ms | Release ms | Host read ms, trace off / on |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 1 / 0 | 3622 | 672 | 1267 | 107 | 0.603 / 2.428 |
| 3 | 3 / 0 | 1328 | 2992 | 1100 | 175 | 1.334 / 1.025 |
| 8 | 3 / 5 | 3931 | 3334 | 1517 | 1316 | 1.544 / 0.662 |

| Sources | Transferred B | History B | Captures B | Trace B | DOM elements | JS heap used MiB | Backing storage MiB |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 5,020 | 346 | 0 | 11,167 | 218 | 7.7 | 74.7 |
| 3 | 14,831 | 882 | 670 | 11,162 | 324 | 10.5 | 80.5 |
| 8 | 39,562 | 2,223 | 670 | 11,163 | 479 | 10.6 | 13.5 |

The synthetic 32,575,488-byte JSON bundle took 1129 ms
to open. Reading 80 typed nodes with 62 KiB strings returned 5,090,773
bytes in 282 ms. A 160-node result exceeded the transfer limit.
The same session then answered a scalar query.

All 25 release checks returned to baseline with two application workers
and zero instrumented viewer resources. Median teardown took
385 ms (range 183–2475 ms).
After the owners stopped, the main isolate still reported
12.8 MiB of live heap and
18.7 MiB of backing storage.
These samples include the viewer that remained open.

Frame intervals include GPUI startup, graph initialization and contention
with other tasks. Multi-source rendering can visibly stall even for small
data. This evidence supports retaining three dispatch slots and limiting
automatic work to two. Eight attached sources are a capacity boundary.
Frame rates depend on the workload. The short app timing samples are
noisy and may invert under shared load.
