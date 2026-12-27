// Live inspection v1. A capability travels on a dedicated port. Values that
// include i64s cross even JSON-only hops as opaque UTF-8 JSON strings.
export const MAX_BYTES = 8 << 20;
const now = () => Date.now();
const maxTTL = 30 * 60_000;
const codes = {
  busy:"The application is busy or in a transaction.", unsupported:"Capability unavailable.",
  denied:"The application denied inspection.", timeout:"Inspection timed out. Narrow the read.",
  failed:"Application read failed.", closed:"Inspection disconnected. Authorize again.",
  limit:"Inspection limit reached. Narrow the read or retry.", cancelled:"Inspection cancelled.",
};
const failure = code => Object.assign(new Error(codes[code]),{code});
const check = ok => { if (!ok) throw failure("denied"); };
const uint = n => Number.isSafeInteger(n) && n >= 0;
const positive = n => uint(n) && n > 0;
const str = (s,n=128) => typeof s === "string" && s.length > 0 && s.length <= n;
const plain = o => !!o && typeof o === "object" && Object.getPrototypeOf(o) === Object.prototype;
function shape(o,keys,optional=[]) {
  check(plain(o) && keys.every(k => Object.hasOwn(o,k)) &&
    Object.keys(o).every(k => keys.includes(k) || optional.includes(k)));
}
function bound(s,n) {
  if (typeof s !== "string" || s.length>n || new TextEncoder().encode(s).length>n) throw failure("limit");
}
export function validTicket(t) {
  try {
    shape(t,["v","connection","app","origin","tab","frame","document","expires"]);
    const url = new URL(t.origin);
    return t.v===1 && str(t.connection) && str(t.app) && str(t.document) && uint(t.tab) && t.frame===0 &&
      ["http:","https:"].includes(url.protocol) && url.origin===t.origin &&
      positive(t.expires) && t.expires>now() && t.expires<=now()+maxTTL;
  } catch { return false; }
}
export function ticket({app,origin,tab=0,frame=0,document=crypto.randomUUID(),ttl=300_000}) {
  const t = {v:1,app,origin,tab,frame,document,connection:crypto.randomUUID(),expires:now()+ttl};
  check(positive(ttl) && ttl<=maxTTL && validTicket(t));
  return Object.freeze(t);
}

const caps = ["read","explain","safe","change","trace"];
function source(s) {
  shape(s,["id","generation","name","kind","capabilities"]);
  check(str(s.id) && positive(s.generation) && str(s.name,256) && ["memory","opfs"].includes(s.kind));
  const c=s.capabilities;
  check(Array.isArray(c) && c.includes("read") && c.every(x=>caps.includes(x)) && new Set(c).size===c.length);
  return Object.freeze({...s,capabilities:Object.freeze([...c])});
}
function roster(list) {
  check(Array.isArray(list) && list.length<=8 && new Set(list.map(s=>s.id)).size===list.length);
  return Object.freeze(list.map(source));
}
function trace(e) {
  shape(e,["sequence","at","durationMs","rows","dropped","origin","transaction","operation","status","consent"],
    ["statement","diagnostic","stats","readOnly"]);
  check(positive(e.sequence) && e.at<=8640000000000000 && [e.at,e.durationMs,e.rows,e.dropped].every(uint));
  check(["app","inspector"].includes(e.origin) && ["none","open","failed"].includes(e.transaction));
  check(["read","explain","execute","script","begin","commit","rollback","reset","start","pause","clear","resume","revoke"].includes(e.operation));
  check(["ok","failed","busy","timeout","denied","limit"].includes(e.status));
  check(["off","metadata","text","diagnostics"].includes(e.consent));
  if ("readOnly" in e) check(e.readOnly===true && ["read","execute"].includes(e.operation));
  if ("statement" in e) check(["text","diagnostics"].includes(e.consent) && str(e.statement,4096));
  if ("diagnostic" in e) check(e.consent==="diagnostics" && str(e.diagnostic,4096));
  if ("stats" in e) {
    shape(e.stats,[],["nodesCreated","nodesDeleted","relationshipsCreated","relationshipsDeleted","propertiesSet"]);
    check(Object.values(e.stats).every(uint));
  }
}
function result(wire) {
  bound(wire,MAX_BYTES);
  const r=JSON.parse(wire);
  // Never reserialize the parsed value. Rust validates nested typed values.
  shape(r,["columns","rows","keptRows","totalRows","truncated","queryKind","timings"],["notifications","plan"]);
  check(Array.isArray(r.columns) && r.columns.every(c=>typeof c.name==="string" && typeof c.type==="string"));
  check(Array.isArray(r.rows) && r.rows.length===r.keptRows && uint(r.totalRows) && r.totalRows>=r.keptRows &&
    r.truncated===(r.keptRows<r.totalRows) && r.rows.every(row=>Array.isArray(row) &&
      row.length===r.columns.length && row.every(v=>plain(v) && str(v.type))));
}
const fields = {
  hello:["ticket"], welcome:["sources"], detach:[], ack:["delivery"], cancel:["request"],
  read:["statement","parameters"], explain:["statement","parameters"], control:["action"],
  result:["wire"], error:["code"], change:["delivery","event"], trace:["delivery","event"],
};
export function validate(m,t) {
  check(validTicket(t) && plain(m) && m.v===1 && m.connection===t.connection &&
    str(m.type) && Object.hasOwn(fields,m.type));
  const keys=["v","connection","type",...fields[m.type]];
  if (["read","explain","control","result","error","change","trace"].includes(m.type)) {
    keys.push("id","generation");
    check(str(m.id) && positive(m.generation));
    if (!keys.includes("delivery")) keys.push("request");
  }
  shape(m,keys);
  for (const key of ["request","delivery"]) if (key in m) check(positive(m[key]));
  switch (m.type) {
    case "hello":
      check(validTicket(m.ticket) && Object.keys(t).every(k=>m.ticket[k]===t[k]));
      break;
    case "welcome": roster(m.sources); break;
    case "read": case "explain":
      bound(m.statement,65536);
      bound(m.parameters,262144);
      check(m.statement.trim() && plain(JSON.parse(m.parameters)));
      break;
    case "control": check(["pause","resume","clear"].includes(m.action)); break;
    case "result": if (m.wire!==null) result(m.wire); break;
    case "error": check(str(m.code) && Object.hasOwn(codes,m.code)); break;
    case "change":
      shape(m.event,["sequence","kind"],["bookmark"]);
      check(positive(m.event.sequence) && ["commit","unknown","reset"].includes(m.event.kind) &&
        (!("bookmark" in m.event) || str(m.event.bookmark,1024)));
      break;
    case "trace": trace(m.event); break;
  }
  bound(JSON.stringify(m),MAX_BYTES);
  return m;
}

// Connections are one-shot per role, including across close/reconnect.
const used = {host:new Map(), client:new Map()};
function channel(role,port,t,receive,cleanup) {
  const seen = used[role];
  for (const [key,end] of seen) if (end<=now()) seen.delete(key);
  check(validTicket(t) && !seen.has(t.connection) && seen.size<1024);
  seen.set(t.connection,t.expires);
  let closed=false;
  const expire=setTimeout(close,t.expires-now());
  function send(type,payload={}) {
    if (closed) throw failure("closed");
    port.postMessage(validate({v:1,connection:t.connection,type,...payload},t));
  }
  function close() {
    if (closed) return;
    try { send("detach"); } catch { /* expired or lost */ }
    closed=true;
    clearTimeout(expire);
    globalThis.removeEventListener?.("pagehide",close);
    port.removeEventListener("close",close);
    port.onmessage=port.onmessageerror=null;
    port.close();
    cleanup();
  }
  globalThis.addEventListener?.("pagehide",close);
  port.addEventListener("close",close);
  port.onmessageerror=close;
  port.onmessage=({data})=>{
    try {
      const m=validate(data,t);
      if (m.type==="detach") close();
      else receive(m);
    } catch { close(); }
  };
  return {send,close};
}

const ref = ({id,generation})=>({id,generation});
const same = (a,b)=>a.id===b.id && a.generation===b.generation;
function member(list,m) {
  const s=list.find(s=>same(s,m));
  check(s);
  return s;
}
function limiter() {
  const times=[];
  return ()=>{
    while (times.length && times[0]<=now()-1000) times.shift();
    if (times.length>=120) throw failure("limit");
    times.push(now());
  };
}
export function serve(port,grant,owner) {
  const t=Object.freeze({...grant});
  const active=new Map(), deliveries=new Set(), admit=limiter();
  let sources, last=0, delivery=0;
  const {send,close}=channel("host",port,t,receive,()=>{
    for (const ctl of active.values()) ctl.abort();
    active.clear();
    sources=null;
    owner.onClose?.("closed");
  });
  function receive(m) {
    if (!sources) {
      check(m.type==="hello");
      sources=roster(owner.sources());
      send("welcome",{sources});
      return;
    }
    if (m.type==="ack") { check(deliveries.delete(m.delivery)); return; }
    if (m.type==="cancel") { active.get(m.request)?.abort(); return; }
    check(["read","explain","control"].includes(m.type) && m.request>last);
    admit();
    last=m.request;
    const s=member(sources,m);
    const reply={...ref(s),request:last};
    if (!s.capabilities.includes(m.type==="control"?"trace":m.type)) {
      send("error",{...reply,code:"unsupported"});
      return;
    }
    if (active.size>=8) { send("error",{...reply,code:"limit"}); return; }
    const ctl=new AbortController();
    active.set(last,ctl);
    void execute(s,m,reply,ctl.signal);
  }
  async function execute(s,m,reply,signal) {
    try {
      let wire=null;
      if (m.type==="control") {
        if (!owner.control) throw failure("unsupported");
        await owner.control(s,m.action);
      } else {
        wire=await owner.read(s,{op:m.type,statement:m.statement,parameters:m.parameters},signal);
        check(typeof wire==="string");
      }
      if (!signal.aborted) send("result",{...reply,wire});
    } catch (e) {
      if (!signal.aborted) {
        const code=typeof e?.code==="string" && Object.hasOwn(codes,e.code) ? e.code : "failed";
        try { send("error",{...reply,code}); } catch { close(); }
      }
    } finally { active.delete(m.request); }
  }
  function publish(type,s,event) {
    if (!sources || !sources.some(x=>same(x,s) && x.capabilities.includes(type))) return false;
    if (deliveries.size>=64 && !["clear","pause","resume","revoke","start"].includes(event.operation)) return false;
    if (deliveries.size>=72) { close(); return false; }
    try {
      send(type,{...ref(s),event,delivery:++delivery});
      deliveries.add(delivery);
      return true;
    } catch { close(); return false; }
  }
  return {close,change:(s,e)=>publish("change",s,e),trace:(s,e)=>publish("trace",s,e)};
}

export function connect(port,grant) {
  const t=Object.freeze({...grant});
  const pending=new Map(), listeners=new Set(), admit=limiter();
  let sources, serial=0, delivered=0, closed=false, resolveReady,rejectReady;
  const ready=new Promise((resolve,reject)=>{resolveReady=resolve;rejectReady=reject;});
  const {send,close}=channel("client",port,t,receive,()=>{
    closed=true;
    sources=null;
    clearTimeout(deadline);
    rejectReady(failure("closed"));
    for (const task of pending.values()) task.finish(failure("closed"));
    notify({type:"close"});
    listeners.clear();
  });
  const deadline=setTimeout(close,10000);
  function notify(message) {
    for (const callback of listeners) {
      try { callback(message); } catch { /* isolate subscribers */ }
    }
  }
  function receive(m) {
    if (!sources) {
      check(m.type==="welcome");
      sources=roster(m.sources);
      clearTimeout(deadline);
      resolveReady(sources);
      return;
    }
    const s=member(sources,m);
    if (m.type==="trace" || m.type==="change") {
      check(s.capabilities.includes(m.type) && m.delivery>delivered);
      delivered=m.delivery;
      send("ack",{delivery:delivered});
      notify({type:m.type,source:s,event:m.event});
      return;
    }
    check(["result","error"].includes(m.type) && m.request<=serial);
    const task=pending.get(m.request);
    if (!task) return; // A cancelled or already settled request can never be reused.
    check(same(s,task.source));
    if (m.type==="error") task.finish(failure(m.code));
    else {
      check(task.control===(m.wire===null));
      task.finish(null,m.wire);
    }
  }
  async function request(s,op,body,signal) {
    await ready;
    if (closed) throw failure("closed");
    if (signal?.aborted) throw failure("cancelled");
    const source=member(sources,s);
    if (pending.size>=8) throw failure("limit");
    admit();
    const id=++serial;
    return new Promise((resolve,reject)=>{
      function finish(err,value) {
        clearTimeout(timer);
        signal?.removeEventListener("abort",abort);
        pending.delete(id);
        if (err) reject(err);
        else resolve(value);
      }
      function cancel(code) {
        finish(failure(code));
        try { send("cancel",{request:id}); } catch { close(); }
      }
      const abort=()=>cancel("cancelled");
      const timer=setTimeout(()=>cancel("timeout"),35000);
      signal?.addEventListener("abort",abort,{once:true});
      pending.set(id,{source,finish,control:op==="control"});
      try { send(op,{...ref(s),request:id,...body}); }
      catch (error) { finish(error); }
    });
  }
  send("hello",{ticket:t});
  return {
    ready,close,get sources(){return sources??[];},
    read:(s,statement,parameters="{}",{signal,explain=false}={})=>
      request(s,explain?"explain":"read",{statement,parameters},signal),
    control:(s,action)=>request(s,"control",{action}),
    subscribe(fn){listeners.add(fn);return ()=>listeners.delete(fn);},
  };
}

// Only a one-use port transfer can be received on Window. Never accept
// operations from a global listener. Pin both the window and its origin.
export function transfer(peer,origin,{ticket,port}) {
  check(validTicket(ticket) && origin===location.origin && origin!=="null");
  peer.postMessage({type:"relatitor-port",ticket},origin,[port]);
}
export function receivePort(peer,origin,accept) {
  check(origin===location.origin && origin!=="null");
  const cancel=()=>removeEventListener("message",receive);
  function receive(e) {
    if (e.source!==peer || e.origin!==origin || e.data?.type!=="relatitor-port" ||
        e.ports.length!==1 || !validTicket(e.data.ticket) || Object.keys(e.data).length!==2) return;
    cancel();
    accept({ticket:e.data.ticket,port:e.ports[0]});
  }
  addEventListener("message",receive);
  return cancel;
}
