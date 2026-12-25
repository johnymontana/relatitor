// Drive the scheduler without wall-clock races or a Wasm engine.
import { test } from "node:test";
import assert from "node:assert/strict";
import { SnapshotPool } from "./pool.js";

function workers(t) {
  const started = [];
  const workers = [];
  const original = globalThis.Worker;
  t.after(() => { globalThis.Worker = original; });
  globalThis.Worker = class {
    constructor() { workers.push(this); }
    postMessage({ id, action, file, statement }) {
      started.push(statement ?? file.name);
      this.answer = () => this.onmessage({ data: {
        id, result: action === "drop" ? { size: file.size } : statement,
      } });
    }
    terminate() { this.closed = true; }
  };
  return { started, workers };
}

const file = name => new File(["data"], name + ".rl");

test("one turn per source, including cancellation before and during an open", async t => {
  const { started, workers: slots } = workers(t);
  const pool = new SnapshotPool({ concurrent: 1 });
  const a = pool.open(file("a"));
  const first = a.run("A1");
  const second = a.run("A2");
  const b = pool.open(file("b"));
  const c = pool.open(file("c"));
  const d = pool.open(file("d"));
  const interrupted = assert.rejects(b.ready, /closed/);
  const withdrawn = assert.rejects(c.ready, /closed/);
  c.close();
  slots[0].answer();
  await a.ready;
  assert.deepEqual(started, ["a.rl", "b.rl"]);
  b.close();
  slots[1].answer(); // A late reply cannot release d's slot.
  await Promise.all([interrupted, withdrawn]);
  assert.equal(pool.usage.busy, 1);
  slots[2].answer();
  await d.ready;
  const third = d.run("D1");
  slots[0].answer();
  await first;
  slots[2].answer();
  await third;
  slots[0].answer();
  await second;
  assert.deepEqual(started, ["a.rl", "b.rl", "d.rl", "A1", "D1", "A2"]);
  pool.close();
  assert.ok(slots.every(slot => slot.closed));
});

test("budget rejections allocate nothing and timeout settles queued work", async t => {
  const { workers: slots } = workers(t);
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const pool = new SnapshotPool({ timeoutMs: 50, bytes: 5 });
  const stuck = pool.open(file("a"));
  const waiting = stuck.run("A");
  assert.throws(() => pool.open(file("b")), /capacity/);
  assert.throws(() => pool.open({ size: (32 << 20) + 1 }), /32 MiB/);
  assert.equal(slots.length, 1);
  const checks = [stuck.ready, waiting].map(p => assert.rejects(p, /timed out/));
  t.mock.timers.tick(50);
  await Promise.all(checks);
  const retry = pool.open(file("a"));
  assert.notDeepEqual(retry.source, stuck.source);
  slots[1].answer();
  await retry.ready;
  const running = retry.run("B");
  const queued = retry.run("C");
  pool.close();
  await Promise.all([running, queued].map(p => assert.rejects(p, /closed/)));
  assert.deepEqual(pool.usage, { residents: 0, busy: 0, bytes: 0 });
  assert.throws(() => pool.open(file("a")), /closed/);
  assert.ok(slots.every(slot => slot.closed));
});

test("Stop withdraws queued Query across work without interrupting other requests", async t => {
  const { started, workers: slots } = workers(t);
  const pool = new SnapshotPool({ concurrent: 1 });
  const a = pool.open(file("a"));
  slots[0].answer();
  await a.ready;
  const first = a.runWire("unrelated");
  const controller = new AbortController();
  const queued = a.runWire("cancelled", "{}", { signal: controller.signal });
  const stale = a.runWire("replaced", "{}", { current: () => false });
  const remaining = a.runWire("later");
  controller.abort();
  await assert.rejects(queued, /abort/i);
  slots[0].answer();
  await first;
  await assert.rejects(stale, /closed/);
  slots[0].answer();
  await remaining;
  assert.deepEqual(started, ["a.rl", "unrelated", "later"]);
  pool.close();
});
