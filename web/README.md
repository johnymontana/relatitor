# Browser worker

Issue #89 adds a read-only engine test page. The full viewer and NVL host are tracked in #90. The desktop application's embedded graph bundle is separate in [crates/relatitor/web](../crates/relatitor/web).

## Build and run

Start in the repository root. Use the pinned Rust toolchain, Node 22 or newer, and wasm-pack 0.15.1. wasm-pack uses the wasm-bindgen version in Cargo.lock. The only npm dependency, playwright-core, is for the browser test.

```sh
rustup target add wasm32-unknown-unknown
cargo run --locked -p relatitor-core --example build_fixtures
cd web
npm ci --ignore-scripts
npm run build
npm test
python3 -m http.server 8000 --bind 127.0.0.1
```

The fixture builder recreates `fixtures/out/`. The test runs installed Chrome in a fresh profile with a temporary loopback server. Set `CHROME_PATH` to another Chromium executable when needed. For a manual check, open [the worker page](http://127.0.0.1:8000/worker-test.html).

1. Drop `fixtures/out/browser.rl`. The page reports read-only access and Relate 1.6.0.
2. Run `MATCH (p:Person) RETURN count(p) AS total`. The typed integer is 30. Explain displays its plan. `CREATE (:Person)` is refused.
3. Choose **Keep a copy in this browser**, reload, select `browser.rl` and choose **Open copy**. The count is unchanged. Browser storage belongs to the current origin, including its port. Browser storage policies or clearing site data can remove it. Keep the original file.
4. Drop the ordinary Parquet `basic.rl` to see how to make a JSON copy. The worker also checks dropped and stored files against a 32 MiB limit before reading their contents.

## Session contract

Import `Session` from `session.js`. Each instance owns one dedicated worker. Await `open(file)` or `openStored(name)`, then `run(statement, params)` or `explain(statement, params)`. Parameters use the core's tagged values. `list()` lists this origin's copies. `keep()` writes the originally opened file once. `close()` terminates the worker and rejects queued requests.

```js
const result = await session.run("RETURN $n AS answer", {
  n: { type: "INTEGER", value: 42 }
});
console.log(result.rows[0][0]); // { type: "INTEGER", value: 42 }
```

Read-only access, safe mode, a 30 second statement timeout and the default 1,000 row display limit come from the core. JavaScript receives structured typed results with BigInt for integers beyond its safe number range. Use current Chrome on localhost or HTTPS for worker-only OPFS access. Other browsers have not been verified. See [the engine notes](../docs/architecture.md#the-browser-dependency) for limits and dependency provenance.
