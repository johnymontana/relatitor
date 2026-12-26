import { test } from "node:test";
import assert from "node:assert/strict";
import { TraceBuffer, workerTrace, traceAuthority } from "./sdk-trace.js";
import { sdkPage } from "./sdk-server.test.js";

const sample = () => ({
  origin:"app", transaction:"none", started:performance.now(), operation:"execute",
  statement:"RETURN 'SECRET' AS x",
  result:JSON.stringify({rows:[{x:"SECRET"}],stats:{nodes_created:1,other:"SECRET"},
    notifications:["SECRET"],parameters:{x:"SECRET"},plan:{detail:"SECRET"},error:null}),
});

test("trace is opt-in, whitelists fields, clears sensitive history and isolates subscribers",() => {
  const buffer = new TraceBuffer();
  const worker = workerTrace(e => buffer.push(e));
  const host = traceAuthority((action,options) => worker.configure(action,options));
  assert.throws(() => host.host.start(),{code:"denied"});
  host.enable();
  host.activate();
  worker.observe(sample());
  assert.equal(buffer.sequence,0);
  host.host.start();
  worker.observe(sample());
  worker.observe({...sample(),error:Error("SECRET")});
  worker.observe({...sample(),operation:"executeScript",result:[sample().result,JSON.stringify({error:"SECRET"})]});
  assert.doesNotMatch(JSON.stringify(buffer),/SECRET/);
  assert.deepEqual(buffer.events.map(e => [e.operation,e.status,e.rows]),
    [["execute","ok",1],["execute","failed",0],["script","failed",1]]);
  assert.deepEqual(buffer.events[0].stats,{nodesCreated:1});
  host.host.start({text:true});
  worker.observe(sample());
  assert.equal(buffer.events.length,1);
  assert.match(buffer.events[0].statement,/SECRET/);
  assert.ok(!("diagnostic" in buffer.events[0]));
  host.host.start({diagnostics:true});
  worker.observe(sample());
  assert.match(buffer.events[0].diagnostic,/SECRET/);
  assert.ok(!("statement" in buffer.events[0]));
  host.host.start();
  assert.doesNotMatch(JSON.stringify(buffer),/SECRET/);
  host.host.pause();
  assert.throws(() => host.control("resume"),{code:"denied"});
  worker.observe(sample());
  assert.equal(buffer.events.length,0);
  host.host.resume();
  worker.observe(sample());
  assert.equal(buffer.events.length,1);
  host.host.revoke();
  assert.equal(buffer.events.length,0);
  assert.equal(buffer.consent,"off");
  assert.throws(() => host.control("resume"),{code:"denied"});
  const broken = workerTrace(() => { throw Error("Disconnected"); });
  broken.configure("start",{});
  assert.doesNotThrow(() => broken.observe(sample()));
});

test("bound in-flight delivery and retained bytes, reject older sequence numbers and report losses",() => {
  const sent = [], buffer = new TraceBuffer();
  const stream = workerTrace(e => { sent.push(e); buffer.push(e); });
  stream.configure("start",{});
  for (let i=0;i<200;i++) stream.observe(sample());
  assert.equal(buffer.events.length,32);
  for (const event of sent) stream.ack(event.sequence,true);
  stream.observe(sample());
  assert.equal(buffer.dropped,168);
  buffer.push(sent[1]);
  assert.equal(buffer.events.length,33);
  stream.configure("clear");
  for (let i=0;i<200;i++) {
    stream.observe(sample());
    stream.ack(sent.at(-1).sequence,true);
  }
  assert.equal(buffer.events.length,128);
  assert.equal(buffer.dropped,72);
  stream.configure("start",{text:true});
  for (let i=0;i<80;i++) {
    stream.observe({...sample(),statement:"A".repeat(8192)});
    stream.ack(sent.at(-1).sequence,true);
  }
  assert.ok(buffer.bytes <= 128 << 10);
  assert.ok(buffer.events.length > 0 && buffer.events.length < 32);
  const previous = buffer.dropped;
  stream.observe({...sample(),result:"A".repeat(1_048_577)});
  stream.observe(sample());
  assert.ok(buffer.dropped > previous);
  stream.configure("clear");
  assert.equal(buffer.bytes + buffer.dropped + buffer.events.length,0);
  stream.detach();
  stream.observe(sample());
  assert.equal(buffer.bytes,0);
});

test("trace controls and owner results survive real Wasm workers", async t => {
  const page = await sdkPage(t);
  const facts = await page.evaluate(async () => {
    const {appWorker} = await import("./sdk-host.test.js");
    const {createRegistry} = await import("./sdk.js");
    const {TraceBuffer} = await import("./sdk-trace.js");
    const {connect} = await import("./protocol.js");
    const worker = await appWorker();
    const registry = createRegistry();
    const handle = registry.register({name:"Books",kind:"memory",port:worker.port,trace:true});
    const {trace,source} = handle;
    const grant = registry.enable({app:"trace",origin:location.origin});
    const client = connect(grant.port,grant.ticket);
    const buffer = new TraceBuffer();
    const notices = [];
    const wait = operation => new Promise(resolve => {
      const off = client.subscribe(m => {
        if (m.type === "trace" && m.event.operation === operation) {
          off();
          resolve();
        }
      });
    });
    client.subscribe(message => {
      if (message.type === "trace") {
        if (message.source.id !== source.id) throw Error("Unexpected source");
        buffer.push(message.event);
        notices.push(message.event.operation);
      }
      if (message.type === "close") buffer.clear();
    });
    const run = async () => {
      const read = JSON.parse(await worker.call("execute","RETURN $item AS x",'{"item":"SECRET"}'));
      const bad = JSON.parse(await worker.call("execute","RETURN 'SECRET' +"));
      return [read.rows,bad.error];
    };
    const sync = () => client.read(source,"RETURN 1 AS n");
    try {
      await client.ready;
      const unauthorized = await client.control(source,"resume").catch(e=>e.code);
      const before = await run();
      await sync();
      if (notices.length) throw Error("Trace running without consent");
      const start = wait("start");
      trace.start();
      await start;
      const after = await run();
      await worker.call("begin");
      await worker.call("execute","CREATE (:Book {name:'SECRET'})");
      const busy = await sync().catch(e=>e.code);
      await worker.call("rollback");
      await worker.call("executeScript","RETURN 1 AS x; RETURN 2 AS y");
      await sync();
      const events = structuredClone(buffer.events);
      const pause = wait("pause");
      await client.control(source,"pause");
      await pause;
      await run();
      await sync();
      if (buffer.events.length !== events.length) throw Error("Trace received while paused");
      const resume = wait("resume");
      await client.control(source,"resume");
      await resume;
      const started = wait("start");
      trace.start({text:true});
      await started;
      await run();
      await sync();
      const included = buffer.events.some(e => e.statement?.includes("SECRET"));
      const cleared = wait("clear");
      await client.control(source,"clear");
      await cleared;
      const empty = !buffer.events.length;
      const revoked = wait("revoke");
      trace.revoke();
      await revoked;
      await run();
      await sync();
      return {unauthorized,before,after,busy,events,included,empty,revoked:!buffer.events.length && buffer.consent==="off"};
    } finally {
      registry.dispose();
      await worker.close();
    }
  });
  assert.equal(facts.unauthorized,"denied");
  assert.deepEqual(facts.before,facts.after);
  assert.equal(facts.busy,"busy");
  assert.doesNotMatch(JSON.stringify(facts.events),/SECRET/);
  assert.deepEqual(facts.events.map(e=>[e.origin,e.operation,e.status]),[
    ["app","execute","ok"],["app","execute","failed"],["app","begin","ok"],
    ["app","execute","ok"],["inspector","read","busy"],["app","rollback","ok"],
    ["app","script","ok"],["inspector","read","ok"],
  ]);
  assert.equal(facts.events[3].stats.nodesCreated,1);
  assert.equal(facts.events[3].transaction,"open");
  assert.equal(facts.events[6].rows,2);
  assert.ok(facts.included && facts.empty && facts.revoked);
});
