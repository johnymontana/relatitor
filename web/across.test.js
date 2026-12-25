import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { test } from "node:test";
import { startSessions } from "./worker-harness.js";

export function acrossTests(start) {
  test("Query across worker sessions validates, stacks, cancels and keeps the pool usable", async t => {
    const { browser, url } = await start(t, true);
    const page = await browser.newPage();
    t.after(() => page.close());
    await startSessions(page, url, 0);
    const bytes = await Promise.all(["a", "b"].map(async id =>
      new Uint8Array(await readFile("../fixtures/out/browser-" + id + ".rl"))));
    const facts = await page.evaluate(async bytes => {
      const { SnapshotPool } = await import("./pool.js");
      const { startAcross, stringifyWire } = await import("./across.js");
      const pool = new SnapshotPool();
      const stores = bytes.map(data => pool.open(new File([data], "same.rl")));
      await Promise.all(stores.map(s => s.ready));
      let lookups = 0;
      const resolve = source => {
        lookups++;
        return stores.find(s => s.source.id === source.id);
      };
      const targets = stores.map(({ source }, i) => ({ source, label: (i ? "B" : "A") + " · same.rl" }));
      const start = (statement, parameters) => startAcross({ targets, resolve, statement, parameters });
      const bad = await start("RETURN $x", "[]").catch(error => error.message);
      const before = lookups;
      const query = await start("MATCH (p:Place) RETURN $v AS database, p ORDER BY p.name LIMIT 5",
        '{"v":9223372036854775807}');
      const report = await query.done;
      const exact = stringifyWire(report.targets[0].rows[0]?.[0]);
      const none = await (await start("MATCH (p:Missing) RETURN p LIMIT 2")).done;
      const refused = await (await start("CREATE (:Place)")).done;
      workerHarness.hold(0);
      const held = await start("RETURN 42");
      held.stop();
      const stopped = await held.done;
      workerHarness.resume(0);
      const totals = await (await start("MATCH (p:Place) RETURN count(p)")).done;
      pool.close();
      return {
        bad, before, columns: report.columns, exact, partial: report.partial,
        shown: report.targets.map(t => t.shown),
        none: none.targets.map(t => [t.status, t.total]),
        refused: refused.targets.map(t => t.status),
        stopped: stopped.targets.map(t => t.status),
        totals: totals.targets.map(t => t.rows[0][0].value),
      };
    }, bytes);
    assert.match(facts.bad, /JSON object/);
    assert.equal(facts.before, 0);
    assert.deepEqual(facts.columns, ["database (2)", "p"]);
    assert.match(facts.exact, /9223372036854775807/);
    assert.equal(facts.partial, false);
    assert.deepEqual(facts.shown, [2, 3]);
    assert.deepEqual(facts.none, [["done", 0], ["done", 0]]);
    assert.deepEqual(facts.refused, ["failed", "failed"]);
    assert.deepEqual(facts.stopped, ["stopped", "stopped"]);
    assert.deepEqual(facts.totals, [2, 3]);
  });

  test("Query across Wasm scheduler rechecks a queued target and a replaced generation", async t => {
    const { browser, url } = await start(t);
    const page = await browser.newPage();
    t.after(() => page.close());
    await startSessions(page, url, 0);
    const facts = await page.evaluate(async () => {
      const { startAcross } = await import("./across.js");
      const gates = Array.from({ length: 5 }, () => Promise.withResolvers());
      const calls = [];
      const stores = gates.map(({ promise }, i) => ({
        source: { id: i + 1, generation: 1 },
        runWire() { calls.push(i); return promise; },
      }));
      const targets = stores.map(({ source }, i) => ({ source, label: "S" + i }));
      let peak = 0;
      const run = await startAcross({
        targets, resolve: source => stores[source.id - 1], statement: "RETURN 42",
        onProgress({ targets }) {
          peak = Math.max(peak, targets.filter(t => t.status === "running").length);
        },
      });
      const first = calls.slice();
      stores[0].source.generation++;
      stores[3] = null;
      targets[4].label = "replacement";
      gates[1].reject(new Error("Worker timed out."));
      gates[2].reject(new Error("broken read"));
      gates[0].resolve("stale");
      gates[4].resolve(" ".repeat((16 << 20) + 1));
      const report = await run.done;
      return { first, peak, calls, partial: report.partial,
        outcomes: report.targets.map(t => [t.label, t.status]) };
    });
    assert.equal(facts.peak, 3);
    assert.deepEqual(facts.first, [0, 1, 2]);
    assert.deepEqual(facts.calls, [0, 1, 2, 4]);
    assert.equal(facts.partial, true);
    assert.deepEqual(facts.outcomes, [
      ["S0", "disconnected"], ["S1", "timeout"], ["S2", "failed"],
      ["S3", "disconnected"], ["S4", "limit"],
    ]);
  });
}
