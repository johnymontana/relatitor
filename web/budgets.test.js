import assert from "node:assert/strict";
import { test } from "node:test";
import { SnapshotPool } from "./pool.js";
import { remember } from "./response.js";

test("Reduced limits reject input, registrations, queued jobs, UTF-8 results and history locally", async t => {
  const hold = Promise.withResolvers();
  const pool = new SnapshotPool({bytes:2,concurrent:1,registrations:3,queued:2,perSource:1,response:4});
  t.after(() => pool.close());
  const a = pool.borrow("A",() => hold.promise);
  const b = pool.borrow("B",async text => text);
  const c = pool.borrow("C",async text => text);
  assert.throws(() => pool.borrow("D",() => ""),/Close a live tab/);
  assert.throws(() => pool.open({size:3}),/capacity/);
  const active = a.runWire("slow");
  const one = a.runWire("later");
  await assert.rejects(a.runWire("full"),/queue full/);
  const two = b.runWire("read");
  await assert.rejects(c.runWire("full"),/queue full/);
  await assert.rejects(pool.open({size:1}).ready,/queue full/);
  assert.equal(pool.usage.residents,0);
  assert.equal(pool.pressure.queued,2);
  hold.resolve("done");
  assert.deepEqual(await Promise.all([active,one,two]),["done","done","read"]);
  await assert.rejects(b.runWire("abcé"),/fewer columns/);
  assert.equal(await c.runWire("éé"),"éé");
  assert.equal(pool.pressure.transferred,16);
  assert.equal(pool.pressure.largest,4);
  assert.equal(pool.pressure.peakBusy,1);
  assert.equal(pool.pressure.peakQueued,2);
  const records = [3,4,1].map(bytes => ({bytes}));
  assert.deepEqual(remember(records,4),[records[0],records[2]]);
  assert.throws(() => remember(records,2),/fewer columns/);
});

test("Refresh uses at most two slots and yields to foreground work",async t => {
  const pool = new SnapshotPool();
  t.after(() => pool.close());
  const started = [];
  const release = Promise.withResolvers();
  const [a,b,c,d] = Array.from("ABCD",name => pool.borrow(name,text => {
    started.push(text);
    return text.startsWith("auto") ? release.promise : "user";
  }));
  const refresh = (entry,index) => entry.runWire("auto"+index,"{}",{background:true});
  const ongoing = [refresh(a,1),refresh(b,2),refresh(c,3)];
  assert.equal(pool.usage.busy,2);
  assert.equal(await d.runWire("user"),"user");
  assert.equal(await c.runWire("user2"),"user");
  assert.deepEqual(started,["auto1","auto2","user","user2"]);
  release.resolve("ok");
  await Promise.all(ongoing);
  assert.equal(pool.pressure.peakBusy,3);
  assert.equal(pool.pressure.queued,0);
});

test("25 watchdog expiries release owned engines and detach borrowed reads without killing the host",async t => {
  const original = globalThis.Worker;
  let workers = 0;
  globalThis.Worker = class {
    constructor() { workers++; }
    postMessage() {}
    terminate() { workers--; }
  };
  t.after(() => { globalThis.Worker = original; });
  t.mock.timers.enable({apis:["setTimeout"]});
  const pool = new SnapshotPool({residents:1,timeoutMs:50});
  const healthy = pool.borrow("healthy",() => "ok");
  for (let n=0;n<25;n++) {
    const own = pool.open({name:"stuck.rl",size:1});
    assert.throws(() => pool.open({size:1}),/capacity/);
    let hostSignal;
    const app = pool.borrow("app",(_s,_p,{signal}) => {
      hostSignal = signal;
      return new Promise((_,reject) => signal.addEventListener("abort",() => reject(signal.reason),{once:true}));
    });
    const errors = [own.ready,own.runWire("queued"),app.runWire("slow"),app.runWire("queued")]
      .map(p => assert.rejects(p,/timed out/));
    assert.equal(await healthy.runWire("user"),"ok");
    t.mock.timers.tick(50);
    await Promise.all(errors);
    assert(hostSignal.aborted);
    assert.equal(workers,0);
    assert.equal(pool.pressure.borrowed,1);
    assert.equal(pool.pressure.queued,0);
    assert.deepEqual(pool.usage,{residents:0,busy:0,bytes:0});
  }
  pool.close();
  assert.equal(pool.pressure.borrowed,0);
});
