import { createRegistry } from "./sdk.js";
import { mount } from "../embed/embed.js";
const el=id=>document.getElementById(id);
const state=message=>{el("state").textContent=message;};
const registry=createRegistry(), workers=new Map();
const store="relatitor_play_"+crypto.randomUUID();
let inspector, pending=false, busy=false, closed=false, committed=false;

async function launch(name,kind="memory") {
  const worker=new Worker("./owner.js",{type:"module"});
  const send=op=>new Promise((resolve,reject)=>{
    const {port1,port2}=new MessageChannel();
    const fail=()=>finish(true);
    const timeout=setTimeout(fail,35000);
    function finish(error,value) {
      clearTimeout(timeout);
      worker.removeEventListener("error",fail);
      port1.close();
      if (error) reject(Error(name+" unavailable. Check storage and reload."));
      else resolve(value);
    }
    worker.addEventListener("error",fail);
    port1.onmessage=e=>finish(e.data.error,e.data.value);
    worker.postMessage({op,name,kind,store},[port2]);
  });
  workers.set(name,{worker,send});
  const port=await send("open");
  const handle=registry.register({name,kind,port});
  workers.get(name).handle=handle;
}
async function stop(name) {
  const entry=workers.get(name);
  if (!entry) return;
  entry.handle?.revoke();
  try { await entry.send("dispose"); }
  finally { entry.worker.terminate(); workers.delete(name); }
}
function revoke() {
  inspector?.dispose();
  inspector=null;
}
function controls() {
  const disabled={stage:pending||committed,commit:!pending,rollback:!pending,
    retrieve:!workers.has("Conversation"),disconnect:!workers.has("Conversation"),
    enable:!!inspector,close:!inspector};
  for (const button of document.querySelectorAll("button")) {
    button.disabled=busy||closed||!!disabled[button.id];
  }
}
async function action(task) {
  if (busy || closed) return;
  busy=true;
  controls();
  try { state(await task()); }
  catch (error) { state(error.message); }
  finally { busy=false; controls(); }
}
const actions={
  async enable() {
    const connection=registry.enable({app:"Launch review",origin:location.origin});
    inspector=mount({container:el("inspector"),assets:"../embed/viewer/",connection});
    try { await inspector.ready; }
    catch (e) { revoke(); throw e; }
    inspector.focus();
    return "Review the registered workers in Fleet. Each read is independent.";
  },
  close() { revoke(); return "Access revoked. The app still owns its workers."; },
  async stage() {
    await workers.get("Memory").send("stage");
    pending=true;
    return "Change staged. Memory is busy until you commit or roll back.";
  },
  async commit() {
    await workers.get("Memory").send("commit");
    pending=false;
    committed=true;
    return "Committed Friday. Read Memory again to see the change.";
  },
  async rollback() {
    await workers.get("Memory").send("rollback");
    pending=false;
    return "Rolled back. Memory still says Thursday.";
  },
  async retrieve() {
    const row=await workers.get("Knowledge").send("retrieve");
    const number=await workers.get("Conversation").send("record");
    el("conversation").textContent=(3+number)+" nodes · In memory";
    return "Retrieval "+number+" used "+row.evidence+" · "+row.day;
  },
  async disconnect() {
    revoke();
    await stop("Conversation");
    el("conversation").textContent="Disconnected";
    return "Conversation closed. Enable again to inspect Memory and Knowledge.";
  },
  async reset() {
    revoke();
    for (const {send} of workers.values()) await send("reset");
    if (!workers.has("Conversation")) await launch("Conversation");
    pending=committed=false;
    el("conversation").textContent="4 nodes · In memory";
    return "Restored the three demo stores.";
  },
  async cleanup() {
    revoke();
    for (const name of [...workers.keys()]) await stop(name);
    registry.dispose();
    const root=await navigator.storage.getDirectory();
    const base=await root.getDirectoryHandle("relate");
    await base.removeEntry(store,{recursive:true});
    closed=true;
    return "Demo workers closed and demo store removed. Reload to start again.";
  },
};
for (const [id,task] of Object.entries(actions)) el(id).onclick=()=>action(task);
addEventListener("pagehide",()=>{revoke();registry.dispose();for(const {worker} of workers.values()) worker.terminate();});
action(async()=>{
  await launch("Memory");
  await launch("Knowledge","opfs");
  await launch("Conversation");
  return "Inspection off. Three workers ready. Demo OPFS store "+store;
});
