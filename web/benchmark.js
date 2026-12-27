// Local-only pressure report. Use the staged build, actual worker bindings
// and renderer. Fail only on correctness or lifecycle invariants.
import assert from "node:assert/strict";
import { cpus, platform } from "node:os";
import { performance } from "node:perf_hooks";
import { launchApp } from "./live-harness.js";

const ci = process.argv[2] === "--ci";
if (!ci && !process.argv[2]) throw Error("Supply the benchmark_bundle .rl path or --ci");
const cleanup = [];
const report = {version:1,ci,cpu:cpus()[0].model,platform:platform(),workloads:[]};
try {
  const {browser,origin} = await launchApp({after:fn => cleanup.unshift(fn)});
  report.browser = browser.version();
  const page = await browser.newPage({viewport:{width:1200,height:780}});
  const errors = [];
  page.on("pageerror",e => errors.push(e.message));
  const cdp = await page.context().newCDPSession(page);
  const heap = () => cdp.send("Runtime.getHeapUsage");
  const start = performance.now();
  await page.goto(origin+"/#inspect");
  await page.evaluate(async () => { await (await import("./viewer.js")).ready; });
  report.coldMs = performance.now()-start;
  report.coldHeap = await heap();
  await page.evaluate(instrument);
  await page.setInputFiles("#small","../fixtures/out/browser-a.rl");
  if (!ci) {
    await page.setInputFiles("#large",process.argv[2]);
    report.bundle = await page.evaluate(() => bench.bundle());
    assert(report.bundle.bytes > 30 << 20 && report.bundle.bytes <= 32 << 20);
    assert(report.bundle.refused);
  }
  for (const count of [1,3,8]) {
    await page.evaluate(n => bench.prepare(n),count);
    const row = await page.evaluate(() => bench.run());
    row.heap = await heap();
    row.teardown = await page.evaluate(() => bench.release());
    await page.evaluate(() => bench.end());
    assert.equal(row.active.peakBusy,Math.min(count,3));
    assert(row.active.peakQueued >= count-3);
    assert.equal(row.active.borrowed,count);
    assert.equal(row.graphs,count > 1 ? 2 : 0);
    if (count > 1) assert(row.captureBytes > 0);
    assert(row.traceBytes > 0);
    report.workloads.push(row);
    console.error("Completed",count,"sources");
  }
  // Two existing host workers plus one fresh owned worker per cycle.
  await page.evaluate(() => bench.prepare(2));
  const cycles = ci ? 2 : 25;
  const times = [];
  for (let i=0;i<cycles;i++) {
    const row = await page.evaluate(() => bench.run(true));
    assert.equal(row.graphs,2);
    assert(row.captureBytes > 0);
    times.push((await page.evaluate(() => bench.release())).ms);
    if ((i+1)%5 === 0) console.error("Checked",i+1,"cycles");
  }
  report.cycles = {count:cycles,teardownMs:times,baseline:await page.evaluate(() => bench.baseline())};
  await page.evaluate(() => bench.end());
  report.finalHeap = await heap();
  assert.deepEqual(errors,[]);
  console.log(JSON.stringify(report,null,2));
} finally {
  for (const fn of cleanup) await fn();
}

async function instrument() {
  const {acceptLive,detachLive} = await import("./viewer.js");
  const {SnapshotPool} = await import("./pool.js");
  const {appWorker} = await import("./sdk-host.test.js");
  const {createRegistry} = await import("./sdk.js");
  const ensure = (ok,message) => { if (!ok) throw Error(message); };
  const now = () => performance.now();
  const frame = () => new Promise(resolve => requestAnimationFrame(resolve));
  const wait = async (ok,name) => {
    const start = now();
    while (!ok()) {
      ensure(now()-start < 60000,"Waiting for "+name);
      await frame();
    }
  };
  for (const id of ["small","large"]) {
    document.body.append(Object.assign(document.createElement("input"),{type:"file",id,hidden:true}));
  }
  let workers = 0, listeners = 0;
  const instances = new Set();
  window.Worker = class extends Worker {
    constructor(...args) { super(...args); workers++; instances.add(this); }
    terminate() { if (instances.delete(this)) workers--; super.terminate(); }
  };
  for (const [key,delta] of [["addEventListener",1],["removeEventListener",-1]]) {
    const original = MediaQueryList.prototype[key];
    MediaQueryList.prototype[key] = function(...args) {
      if (args[0] === "change") listeners += delta;
      return original.apply(this,args);
    };
  }
  let fleet, registry, owners, registration, baseline, last, maxGap;
  // Observe public Fleet state on first attach, without a production
  // diagnostics endpoint or retaining handlers from previous generations.
  const {Fleet} = await import("./fleet.js");
  const changed = Fleet.prototype.changed;
  Fleet.prototype.changed = function() { fleet = this; return changed.call(this); };
  const traceBytes = () => [...fleet.timeline.streams.values()].reduce((sum,t) => sum+t.bytes,0);
  function tick(at) {
    if (last) maxGap = Math.max(maxGap,at-last);
    last = at;
    requestAnimationFrame(tick);
  }
  requestAnimationFrame(tick);
  const lifecycle = () => {
    const {pool,entries} = fleet.host;
    const {residents,borrowed,bytes,busy,queued} = pool.pressure;
    return {workers,listeners,frames:document.querySelectorAll("iframe").length,
      tabs:entries.length,graphs:fleet.editor.linked.panes.length,
      captures:fleet.editor.difference.slots.filter(Boolean).length,
      history:document.querySelector("#observation").options.length,
      traces:traceBytes(),residents,borrowed,bytes,busy,queued};
  };
  window.bench = {
    async bundle() {
      const pool = new SnapshotPool();
      const file = document.querySelector("#large").files[0];
      const start = now();
      const session = pool.open(file);
      await session.ready;
      const openMs = now()-start;
      const query = now();
      await session.runWire("MATCH (p:Payload) RETURN p LIMIT 80");
      const queryMs = now()-query;
      let refused = false;
      try { await session.runWire("MATCH (p:Payload) RETURN p LIMIT 160"); }
      catch (error) { refused = /Response exceeds/.test(error.message); }
      await session.runWire("RETURN 1");
      const active = pool.pressure;
      pool.close();
      ensure(!workers && !pool.pressure.bytes,"Snapshot retained");
      return {openMs,queryMs,refused,...active};
    },
    async prepare(count) {
      registry = createRegistry();
      owners = [];
      for (let i=0;i<count;i++) {
        const worker = await appWorker();
        owners.push(worker);
        const value = await worker.call("execute","CREATE (:Book {title:'Synthetic'})");
        ensure(!JSON.parse(value).error,"Cannot seed");
        const entry = registry.register({kind:"memory",port:worker.port,name:"Store "+i,changes:true,trace:true});
        registration ??= entry;
      }
      const grant = registry.enable({origin:location.origin,app:"Synthetic benchmark"});
      await acceptLive(grant);
      detachLive();
      baseline = lifecycle();
    },
    async run(cycle=false) {
      const grant = registry.enable({origin:location.origin,app:"Synthetic benchmark"});
      await acceptLive(grant);
      const {entries,pool} = fleet.host;
      const {editor} = fleet;
      const overhead = async () => {
        const {elapsed,total} = await owners[0].call("readMany",32);
        ensure(total === 32,"Lost app reads");
        return elapsed / total;
      };
      const offMs = await overhead();
      registration.trace.start();
      await fleet.live.client.read(registration.source,"RETURN 1");
      const onMs = await overhead();
      await wait(() => traceBytes(),"trace");
      last = now();
      maxGap = 0;
      const before = pool.pressure.transferred;
      const start = now();
      const panel = document.querySelector("#live-review");
      for (const box of panel.querySelectorAll("input")) box.click();
      panel.querySelector("button").click();
      if (cycle) fleet.host.add([document.querySelector("#small").files[0]]);
      await wait(() => entries.length === owners.length + Number(cycle) &&
        entries.every(e => e.facts && !e.busy),"catalog");
      const openMs = now()-start;
      const targets = entries.filter(e => e.input.kind === "live")
        .map(e => ({source:e.session.source,label:e.label}));
      document.querySelector("#across-tab").click();
      const query = now();
      await editor.execute(targets,"MATCH (b:Book) RETURN b LIMIT 1","{}");
      const result = editor.current();
      ensure(result?.targets.every(t => t.shown === 1),"Missing rows");
      let captureBytes = 0;
      if (owners.length > 1) {
        const diff = editor.difference;
        diff.open();
        for (let i=0;i<2;i++) {
          diff.freeze(i);
          captureBytes += new TextEncoder().encode(diff.slots[i].wire).length;
        }
        diff.dialog.close();
        editor.linked.open(result);
        await wait(() => editor.linked.panes.length === 2 &&
          editor.linked.panes.every(p => p.status.textContent.includes("1 nodes")),"two graphs");
      }
      await frame();
      const queryToRenderMs = now()-query;
      return {sources:owners.length,openMs,queryToRenderMs,maxGapMs:maxGap,offMs,onMs,
        wireBytes:pool.pressure.transferred-before,historyBytes:result.bytes,
        graphs:editor.linked.panes.length,captureBytes,traceBytes:traceBytes(),
        active:pool.pressure,dom:document.querySelectorAll("*").length,listeners};
    },
    async release() {
      const start = now();
      detachLive();
      for (const entry of [...fleet.host.entries]) fleet.host.close(entry);
      await frame();
      const state = lifecycle();
      ensure(JSON.stringify(state) === JSON.stringify(baseline),"Unexpected retention "+JSON.stringify({state,baseline}));
      return {ms:now()-start,...state};
    },
    baseline:lifecycle,
    async end() {
      registry.dispose();
      registration = null;
      await Promise.all(owners.map(o => o.close()));
      owners = [];
      ensure(!workers,"Unexpected worker retention");
    },
  };
}
