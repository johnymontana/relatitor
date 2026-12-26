import { test } from "node:test";
import assert from "node:assert/strict";
import { sdkPage } from "./sdk-server.test.js";
import { createRegistry } from "./sdk.js";

// No engine or renderer must be imported just to opt in or register.
test("reject unsupported registrations and duplicate ports",() => {
  const registry = createRegistry();
  const {port1,port2} = new MessageChannel();
  const options = {port:port1,name:"memory",kind:"memory"};
  assert.throws(() => registry.register({...options,port:{}}),{code:"unsupported"});
  const handle = registry.register(options);
  assert.throws(() => registry.register(options),{code:"unsupported"});
  handle.revoke();
  assert.deepEqual(registry.list(),[]);
  registry.dispose();
  assert.throws(() => registry.register(options),{code:"closed"});
  port2.close();
});

test("three owner workers keep transactions, authority, typed values and writes separate",async t => {
  const page = await sdkPage(t);
  const result = await page.evaluate(async () => {
    const {appWorker} = await import("./sdk-host.test.js");
    const {createRegistry} = await import("./sdk.js");
    const {connect} = await import("./protocol.js");
    const registry = createRegistry();
    const app = {app:"Fixture",origin:location.origin};
    const code = action => action.then(() => "unexpected success",e => e.code ?? e.message);
    const apps = await Promise.all([appWorker({deny:"notAllowed"}),appWorker(),appWorker({kind:"opfs",name:"owned"})]);
    const [a,b,c] = apps.map(({port},i) => registry.register({port,name:"same",kind:i===2?"opfs":"memory",explain:i!==1}));
    const seed = "CREATE (:Book {title:'Red Mars'})";
    const count = "MATCH (n) RETURN count(n) AS total";
    const bad = [];
    try {
      for (const [i,worker] of apps.entries()) {
        for (let j=0;j<=i;j++) {
          const created = JSON.parse(await worker.call("execute",seed));
          if (created.error) throw Error(created.error);
        }
      }
      const grant = registry.enable(app);
      const client = connect(grant.port,grant.ticket);
      const sources = await client.ready;
      const total = async s => JSON.parse(await client.read(s,count)).rows[0][0].value;
      const before = await Promise.all(sources.map(total));
      const parameters = '{"i":{"type":"INTEGER","value":9007199254740993}}';
      const wire = await client.read(a.source,"MATCH (n) RETURN n,$i AS i LIMIT 5",parameters);
      const plan = !!JSON.parse(await client.read(a.source,count,"{}",{explain:true})).plan;
      bad.push(await code(client.read(b.source,count,"{}",{explain:true})));
      for (const query of [seed,"CALL db.ontology.drop()","RETURN 1; " + seed,"RETURN +","RETURN 1 AS notAllowed"]) {
        bad.push(await code(client.read(a.source,query,"{}",{readOnly:false})));
      }
      bad.push(await code(client.read(a.source,"RETURN $i",'{"i":123}')));
      const after = await total(a.source);
      const worker = apps[0];
      await worker.call("begin");
      await worker.call("execute",seed);
      const busy = await code(client.read(a.source,count));
      const unaffected = await total(c.source);
      await worker.call("commit");
      const committed = await total(a.source);
      await worker.call("begin");
      await worker.call("execute",seed);
      const hostError = Boolean(JSON.parse(await worker.call("execute","RETURN +")).error);
      const failed = await code(client.read(a.source,count));
      await worker.call("rollback");
      const rolledBack = await total(a.source);
      const events = [];
      client.subscribe(e => events.push(e.type));
      const pending = code(client.read(a.source,count));
      await Promise.resolve();
      registry.unregister(a.source);
      const detached = await pending;
      const port = await worker.call("reconnect");
      const replacement = registry.register({port,name:"same",kind:"memory"});
      const next = registry.enable(app);
      const second = connect(next.port,next.ticket);
      await second.ready;
      const replaced = await code(second.read(a.source,count));
      const controller = new AbortController();
      const cancelled = code(second.read(replacement.source,count,"{}",{signal:controller.signal}));
      controller.abort();
      const current = JSON.parse(await second.read(replacement.source,count)).rows[0][0].value;
      next.revoke();
      registry.dispose();
      const continued = await Promise.all(apps.map(async w => {
        await w.call("execute",seed);
        return JSON.parse(await w.call("execute",count)).rows[0].total;
      }));
      return {before,after,bad,plan,wire,busy,unaffected,committed,hostError,failed,rolledBack,
        detached,events,replaced,cancelled:await cancelled,current,continued};
    } finally {
      registry.dispose();
      await Promise.all(apps.map(w => w.close()));
    }
  });
  assert.deepEqual(result.before,[1,2,3]);
  assert.equal(result.after,1);
  assert.deepEqual(result.bad,["unsupported","failed","failed","failed","failed","denied","denied"]);
  assert.ok(result.plan);
  assert.match(result.wire,/9007199254740993/);
  assert.equal(result.busy,"busy");
  assert.equal(result.unaffected,3);
  assert.equal(result.committed,2);
  assert.ok(result.hostError);
  assert.equal(result.failed,"busy");
  assert.equal(result.rolledBack,2);
  assert.equal(result.detached,"closed");
  assert.deepEqual(result.events,["close"]);
  assert.equal(result.replaced,"denied");
  assert.equal(result.cancelled,"cancelled");
  assert.equal(result.current,2);
  assert.deepEqual(result.continued,[3,3,4]);
});

test("the instance's deadline is restored after inspection",async t => {
  const page = await sdkPage(t);
  const result = await page.evaluate(async () => {
    const {appWorker} = await import("./sdk-host.test.js");
    const {createRegistry} = await import("./sdk.js");
    const {connect} = await import("./protocol.js");
    const worker = await appWorker({timeoutMs:30000,inspectMs:1});
    const registry = createRegistry();
    try {
      const {source} = registry.register({name:"timed",kind:"memory",port:worker.port});
      const {port,ticket} = registry.enable({origin:location.origin,app:"timed"});
      const client = connect(port,ticket);
      await client.ready;
      const query = "UNWIND range(1, 100000) AS x WITH x WHERE x < 0 RETURN count(x) AS n";
      const timeout = await client.read(source,query).catch(e=>e.code);
      const host = JSON.parse(await worker.call("execute",query));
      return {timeout,hostError:host.error};
    } finally {
      registry.dispose();
      await worker.close();
    }
  });
  assert.deepEqual(result,{timeout:"timeout",hostError:null});
});

test("a simulated binding trap retires access and cannot reuse a trapped handle",async t => {
  const page = await sdkPage(t);
  const result = await page.evaluate(async () => {
    const {appWorker} = await import("./sdk-host.test.js");
    const {createRegistry} = await import("./sdk.js");
    const {connect} = await import("./protocol.js");
    const worker = await appWorker({trap:true});
    const registry = createRegistry();
    try {
      const {source} = registry.register({name:"trap",kind:"memory",port:worker.port});
      const {port,ticket} = registry.enable({origin:location.origin,app:"trap"});
      const client = connect(port,ticket);
      await client.ready;
      const code = await client.read(source,"RETURN 1").catch(e=>e.code);
      const rejected = await worker.call("reconnect").then(() => false,() => true);
      return {code,rejected,sources:registry.list().length};
    } finally {
      registry.dispose();
      await worker.close();
    }
  });
  assert.deepEqual(result,{code:"closed",rejected:true,sources:0});
});
