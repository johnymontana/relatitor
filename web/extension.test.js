import assert from "node:assert/strict";
import test from "node:test";
import { chromium } from "playwright-core";
import { fixture,loopback } from "./extension-fixture.test.js";
import { install, identity } from "./extension/route.js";
import { ticket } from "./protocol.js";

const origin = "http://127.0.0.1:4521";
const sender = {documentId:"d",documentLifecycle:"active",frameId:0,tab:{id:42},origin,url:origin+"/app"};

function event() {
  let listener;
  return {addListener(fn){listener = fn;}, emit(...args){listener(...args);}};
}

function router() {
  const runtime = {id:"id", getURL:path => "chrome-extension://id/"+path,
    onConnect:event(), onConnectExternal:event()};
  const tabs = {onUpdated:event(),onRemoved:event()};
  install(runtime,tabs);
  function port(external, source) {
    const p = {sender:source,name:external?"relatitor-app-v1":"relatitor-panel-v1",
      closed:false, sent:[], onDisconnect:event(),onMessage:event(),
      postMessage(m){ this.sent.push(m); },disconnect(){ this.closed=true; }};
    (external ? runtime.onConnectExternal : runtime.onConnect).emit(p);
    return p;
  }
  const app = () => port(true,sender);
  const panel = () => {
    const p = port(false,{id:"id",url:runtime.getURL("extension/panel.html")});
    p.onMessage.emit({op:"inspect",tab:42});
    return p;
  };
  return {app,panel,tabs};
}

test("Only an active top-level loopback sender can offer the inspected tab", () => {
  assert.deepEqual(identity(sender),{origin,tab:42,document:"d",frame:0});
  for (const override of [{frameId:1},{documentLifecycle:"cached"},{id:"another-extension"},
    {url:origin+"/",origin:"http://localhost"},{url:"chrome://settings",origin:"chrome://settings"},
    {url:"http://elsewhere.test/",origin:"http://elsewhere.test"}]) {
    assert.throws(() => identity({...sender,...override}));
  }
  const {app,panel} = router();
  const forged = app(), waiting = panel();
  forged.onMessage.emit({op:"offer",nonce:forged.sent[0].nonce,
    ticket:ticket({origin,app:"Agent",tab:7,document:"d"})});
  assert(forged.closed);
  assert.deepEqual(waiting.sent,[{op:"missing"}]);
});

test("Route rejects stale, oversized and wrong-direction frames before forwarding", () => {
  for (const invalid of [{type:"result"},{type:"write"},{statement:"x".repeat(65537)},
    {connection:"old"},{tab:55}]) {
    const {app,panel} = router();
    const p=panel(), a=app(), nonce=a.sent[0].nonce;
    const grant=ticket({app:"Agent",origin,tab:42,document:"d"});
    a.onMessage.emit({op:"offer",nonce,ticket:grant});
    p.onMessage.emit({op:"connect",nonce});
    assert.equal(p.sent.at(-1).ticket,grant);
    p.onMessage.emit({v:1,type:"read",connection:grant.connection,statement:"RETURN 1",
      parameters:"{}",id:"a",generation:1,request:1,...invalid});
    assert(a.closed && p.closed);
    assert.deepEqual(a.sent.map(m=>m.op),["identify","accepted"]);
    const replay=app();
    replay.onMessage.emit({op:"offer",nonce:replay.sent[0].nonce,ticket:grant});
    assert(replay.closed);
  }
});

test("Unpacked MV3 routes only the inspected tab, drops revoked data and denies subframes",{timeout:90000},async t => {
  const {host,panel,instrument,enable,extensionId} = await fixture(t);
  const a=await host(), b=await host();
  assert.notEqual(a.tab,b.tab);
  const left=await panel(a.tab),right=await panel(b.tab,"dark");
  const available = page => page.getByText(/Review the application/).waitFor();
  const missing = page => page.getByText(/No enabled app/).waitFor();
  const connect = page => page.getByRole("button",{name:"Connect",exact:true}).press("Enter");
  await Promise.all([missing(left),missing(right)]);
  await instrument(a.page,[["Memory","CREATE (:Book {name:'Earth'})"]]);
  await instrument(b.page,[["Memory","CREATE (:Book {name:'Mars'})"]]);
  await enable(a.page);
  await available(left);
  await missing(right);
  await enable(b.page);
  await available(right);
  await connect(left);
  await connect(right);
  for (const page of [left,right]) await page.getByText("Memory · memory",{exact:true}).waitFor();
  await a.page.evaluate(() => link.revoke());
  await left.getByText(/Disconnected/).waitFor();
  assert.equal(await left.locator("#inspector").innerText(),"");
  assert.match(await right.locator("#inspector").innerText(),/Memory/);
  // Exercise the same bridge API in the disconnected extension page, using
  // Chrome's real runtime. Nothing like this hook exists in the package.
  await enable(a.page);
  const observed = await left.evaluate(async () => {
    const {listen} = await import("./bridge.js");
    const {connect} = await import("../protocol.js");
    return new Promise((resolve,reject) => {
      const route = listen(chrome.devtools.inspectedWindow.tabId,{
        available:() => route.connect(),missing:() => reject(Error("missing offer")),
        ended:() => reject(Error("early disconnect")),
        async opened({port,ticket}) {
          try {
            const client = connect(port,ticket);
            const [source] = await client.ready;
            resolve(await client.read(source,"MATCH (b:Book) RETURN b.name AS name LIMIT 5"));
            client.close();
          } catch (error) { reject(error); }
        },
      });
    });
  });
  assert.match(observed,/Earth/);
  assert.doesNotMatch(observed,/Mars/);
  await b.page.reload();
  await right.getByText(/Disconnected/).waitFor();
  const frame = await b.page.evaluateHandle(async () => {
    const iframe=document.createElement("iframe");
    iframe.src="/";
    document.body.append(iframe);
    await new Promise(resolve => iframe.onload=resolve);
    return iframe;
  });
  const child = await frame.asElement().contentFrame();
  const reply = await child.evaluate(id => new Promise(resolve => {
    const port=chrome.runtime.connect(id,{name:"relatitor-app-v1"});
    port.onMessage.addListener(() => resolve("accepted"));
    port.onDisconnect.addListener(() => {void chrome.runtime.lastError;resolve("rejected");});
  }),extensionId);
  assert.equal(reply,"rejected");
  await a.page.evaluate(() => owners[0].call("execute","CREATE (:After)"));
});

test("Loopback JSON transport exercises both ends and the real SDK worker",{timeout:45000},async t => {
  const origin = await loopback(t);
  const browser = await chromium.launch(process.env.CHROME_PATH ?
    {executablePath:process.env.CHROME_PATH} : {channel:"chromium"});
  t.after(() => browser.close());
  const page = await browser.newPage();
  await page.goto(origin);
  const result = await page.evaluate(async () => {
    const {install} = await import("/extension/route.js");
    const {listen} = await import("/extension/bridge.js");
    const {connectDevTools} = await import("/devtools.js");
    const {connect} = await import("/protocol.js");
    const {appWorker} = await import("/sdk-host.test.js");
    const {createRegistry} = await import("/sdk.js");
    function event() {
      const listeners = [];
      return {addListener:fn=>listeners.push(fn),emit:value=>listeners.forEach(fn=>fn(value))};
    }
    // Simulate only Chrome's JSON transport. Keep SDK, grants, protocol,
    // sender checks, bridge and the application worker on production paths.
    const runtime = {id:"a".repeat(32),getURL:p=>location.origin+"/"+p,
      onConnect:event(),onConnectExternal:event(),
      connect(name,external) {
        const a = {onMessage:event(),onDisconnect:event()};
        const b = {onMessage:event(),onDisconnect:event(),name:(external??name).name,
          sender:external ?
            {tab:{id:31},frameId:0,documentId:"demo",documentLifecycle:"active",origin:location.origin,url:location.href} :
            {id:runtime.id,url:runtime.getURL("extension/panel.html")}};
        let dead = false;
        for (const [from,to] of [[a,b],[b,a]]) {
          from.postMessage = m => {
            const body = JSON.stringify(m);
            queueMicrotask(() => { if (!dead) to.onMessage.emit(JSON.parse(body)); });
          };
          from.disconnect = () => {
            if (dead) return;
            dead = true;
            queueMicrotask(() => to.onDisconnect.emit());
          };
        }
        (external ? runtime.onConnectExternal : runtime.onConnect).emit(b);
        return a;
      },
    };
    Object.defineProperty(window.chrome,"runtime",{value:runtime});
    const removed = event();
    install(runtime,{onRemoved:removed,onUpdated:event()});
    const owner = await appWorker();
    const registry = createRegistry();
    try {
      await owner.call("execute","CREATE (:Book {name:'Earth'})");
      registry.register({port:owner.port,name:"Memory",kind:"memory"});
      const host = connectDevTools({registry,app:"Loopback",extensionId:runtime.id});
      await host.ready;
      let client;
      const seen = await new Promise((resolve,reject) => {
        const route = listen(31,{
          available:() => route.connect(), missing:() => reject(Error("missing offer")),
          ended:() => reject(Error("early disconnect")),
          async opened({port,ticket}) {
            try {
              client = connect(port,ticket);
              const [source] = await client.ready;
              resolve(await client.read(source,"MATCH (b:Book) RETURN b.name AS name LIMIT 5"));
            } catch (error) { reject(error); }
          },
        });
      });
      const lost = new Promise(resolve => client.subscribe(e => {if (e.type === "close") resolve();}));
      removed.emit(31);
      await Promise.race([Promise.all([host.closed,lost]),
        new Promise((_,reject)=>setTimeout(()=>reject(Error("Failed teardown")),3000))]);
      await owner.call("execute","CREATE (:After)");
      return {seen,remaining:client.sources.length};
    } finally { registry.dispose(); await owner.close(); }
  });
  assert.match(result.seen,/Earth/);
  assert.equal(result.remaining,0);
});
