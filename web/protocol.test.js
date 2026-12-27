import assert from "node:assert/strict";
import { test } from "node:test";
import { once } from "node:events";
import { readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { chromium } from "playwright-core";
import { ticket, connect, serve, validate, MAX_BYTES } from "./protocol.js";

const app={app:"Example",origin:"http://localhost:8090"};
const src={id:"mem",generation:1,name:"Example",kind:"memory",capabilities:["read","change"]};
const wire='{"columns":[{"name":"n","type":"NODE"}],"rows":[[{"type":"NODE","value":{"id":9007199254740993,"labels":["A"],"properties":{}}}]],"keptRows":1,"totalRows":1,"truncated":false,"queryKind":"Read","timings":{}}';
function session(t,read,grant=ticket(app)) {
  const {port1,port2}=new MessageChannel();
  const host=serve(port1,grant,{sources:()=>[src],read});
  t.after(()=>{host.close();port2.close();});
  return {host,peer:port2,grant};
}
const frame=(grant,type,data={})=>({v:1,connection:grant.connection,type,...data});

test("One-shot handshake, capabilities, changes, lossless graph and cancellation",async t=>{
  let calls=0;
  const {host,peer,grant}=session(t,async (s,req,signal)=>{
    calls++;
    assert.equal(s.id,src.id);
    if (req.statement==="slow") await once(signal,"abort");
    return wire;
  });
  const client=connect(peer,grant);
  const [s]=await client.ready;
  assert.deepEqual(s,src);
  assert.equal(await client.read(s,"MATCH (n) RETURN n"),wire);
  assert.equal(validate(JSON.parse(JSON.stringify(frame(grant,"result",{request:1,id:s.id,generation:1,wire}))),grant).wire,wire);
  await assert.rejects(client.read(s,"x","{}",{explain:true}),{code:"unsupported"});
  await assert.rejects(client.read({...s,generation:2},"x"));
  assert.equal(calls,1);
  const changed=new Promise(resolve=>client.subscribe(resolve));
  host.change(src,{sequence:1,kind:"commit"});
  assert.equal((await changed).event.sequence,1);
  const ctl=new AbortController();
  const pending=client.read(s,"slow","{}",{signal:ctl.signal});
  await new Promise(resolve=>setImmediate(resolve));
  ctl.abort();
  await assert.rejects(pending,{code:"cancelled"});
  const jobs=Array.from({length:8},()=>client.read(s,"slow"));
  const settled=Promise.allSettled(jobs);
  await assert.rejects(client.read(s,"too many"),{code:"limit"});
  host.close();
  assert.ok((await settled).every(r=>r.reason.code==="closed"));
  assert.throws(()=>connect(peer,grant));
  assert.throws(()=>ticket({...app,origin:"*"}));
});

test("Malformed, misrouted, oversized and replayed frames fail before dispatch",async t=>{
  for (const patch of [{v:2},{type:"write"},{id:"foreign"},{generation:2},{extra:true},
    {parameters:"[]"},{connection:"other"},{statement:"x".repeat(65537)}]) {
    let calls=0;
    const {grant,peer}=session(t,async()=>{calls++;return wire;});
    peer.postMessage(frame(grant,"hello",{ticket:grant}));
    const [welcome]=await once(peer,"message");
    assert.equal(welcome.type,"welcome");
    peer.postMessage({...frame(grant,"read",{id:"mem",generation:1,request:1,statement:"x",parameters:"{}"}),...patch});
    const [end]=await once(peer,"message");
    assert.equal(end.type,"detach");
    assert.equal(calls,0);
  }
  let calls=0;
  const {grant,peer}=session(t,async()=>{calls++;return wire;});
  peer.postMessage(frame(grant,"hello",{ticket:grant}));
  await once(peer,"message");
  const request=frame(grant,"read",{id:"mem",generation:1,request:1,statement:"x",parameters:"{}"});
  peer.postMessage(request);
  await once(peer,"message");
  peer.postMessage(request);
  assert.equal((await once(peer,"message"))[0].type,"detach");
  assert.equal(calls,1);
  assert.throws(()=>validate(frame(grant,"result",{wire:"z".repeat(MAX_BYTES+1),id:"mem",generation:1,request:4}),grant));
});

test("Stale or wrong-source replies cannot satisfy a read with the same request ID",async t=>{
  const second={...src,id:"other"};
  for (const patch of [{connection:ticket(app).connection},{generation:2},{id:second.id}]) {
    const {port1,port2}=new MessageChannel();
    t.after(()=>port2.close());
    const grant=ticket(app);
    const client=connect(port1,grant);
    await once(port2,"message");
    // Even another authorized source with the same label cannot reply.
    port2.postMessage(frame(grant,"welcome",{sources:[src,second]}));
    await client.ready;
    const result=client.read(src,"x");
    const [issued]=await once(port2,"message");
    assert.equal(issued.id,src.id);
    port2.postMessage(frame(grant,"result",{request:issued.request,id:src.id,generation:src.generation,wire,...patch}));
    await assert.rejects(result,{code:"closed"});
    assert.equal(client.sources.length,0);
  }
});

test("Window transfer pins sender and origin on two loopback sites",async t=>{
  const code=await readFile(new URL("./protocol.js",import.meta.url));
  async function loopback(){
    const server=createServer((req,res)=>{
      if(req.url==="/protocol.js") res.writeHead(200,{"Content-Type":"text/javascript"}).end(code);
      else res.writeHead(200,{"Content-Type":"text/html"}).end("<body>Local fixture<script type=module>import {transfer} from './protocol.js'; window.offer=transfer</script></body>");
    });
    server.listen(0,"127.0.0.1");
    await once(server,"listening");
    t.after(()=>server.close());
    return "http://127.0.0.1:"+server.address().port;
  }
  const a=await loopback(),b=await loopback();
  const browser=await chromium.launch(process.env.CHROME_PATH?{executablePath:process.env.CHROME_PATH}:{channel:"chrome"});
  t.after(()=>browser.close());
  const page=await browser.newPage();
  await page.goto(a);
  const requests=await page.evaluate(async ({a,b,src,wire})=>{
    const p=await import("./protocol.js");
    const frame=async url=>{
      const child=document.createElement("iframe");
      const loaded=new Promise(resolve=>child.onload=resolve);
      child.src=url; document.body.append(child); await loaded; return child.contentWindow;
    };
    const wrong=await frame(b),right=await frame(a);
    const grant=p.ticket({app:"Local",origin:a});
    let calls=0;
    const accepted=new Promise(resolve=>p.receivePort(right,a,resolve));
    for (const [source,origin] of [[wrong,b],[wrong,a],[right,b]]) {
      window.dispatchEvent(new MessageEvent("message",{source,origin,data:{type:"relatitor-port",ticket:grant},ports:[new MessageChannel().port1]}));
    }
    const channel=new MessageChannel();
    const host=p.serve(channel.port1,grant,{sources:()=>[src],read:async()=>{calls++;return wire;}});
    right.offer(window,a,{ticket:right.structuredClone(grant),port:channel.port2});
    const incoming=await accepted;
    const client=p.connect(incoming.port,incoming.ticket);
    const [s]=await client.ready;
    const result=await client.read(s,"x");
    host.close();
    return {calls,result};
  },{a,b,src,wire});
  assert.deepEqual(requests,{calls:1,result:wire});
});

test("JSON-only relay preserves i64s and expires both peers",async t=>{
  const grant=ticket({...app,ttl:500});
  const {peer}=session(t,async()=>wire,grant);
  const {port1,port2}=new MessageChannel();
  for (const [from,to] of [[port1,peer],[peer,port1]]) {
    from.onmessage=({data})=>to.postMessage(JSON.parse(JSON.stringify(data)));
  }
  t.after(()=>port1.close());
  const client=connect(port2,grant);
  const end=new Promise(resolve=>client.subscribe(resolve));
  await client.ready;
  assert.equal(await client.read(src,"x"),wire);
  assert.equal((await end).type,"close");
  await assert.rejects(client.read(src,"x"),{code:"closed"});
});
