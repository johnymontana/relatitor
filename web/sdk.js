import { createChanges } from "./sdk-changes.js";
// Development-only, no engine or renderer imports. The app initializes the
// pinned binding and supplies Rust's wire adapters in its dedicated worker.
import { ticket, serve } from "./protocol.js";
import { traceAuthority, workerTrace } from "./sdk-trace.js";

const encoder = new TextEncoder();
const fail = code => Object.assign(Error("Inspection " + code), {code});
const settings = Object.freeze({
  safeMode:true, expressionMemoryLimit:16 << 20, logicalGraphSizeLimit:128 << 20,
});
const duration = n => Number.isSafeInteger(n) && n >= 1 && n <= 30000;
const validKind = kind => kind === "memory" || kind === "opfs";
const within = (v,n) => typeof v === "string" && v.length <= n && encoder.encode(v).length <= n;
const bounded = value => {
  if (!within(value,8 << 20)) throw fail("limit");
  return value;
};

// A single private bridge per owner, scoped again by grant on each attach.
// Schedule reads one at a time. Cancellation can remove waiting work, never
// preempt a synchronous Wasm call or terminate the application's worker.
function ownerBridge(inspect, kind) {
  const {port1:port,port2:remote} = new MessageChannel();
  const queue = new Map();
  let active, timer, closed = false;
  const emit = (type,event) => {
    if (active) port.postMessage({type,event,grant:active});
  };
  let revision = 0;
  const trace = workerTrace(event => port.postMessage({type:"trace",event,grant:active,revision}));
  const observers = [];
  let changes;
  observers.push({observe:record => changes?.observe(record)});

  function deactivate() {
    active = null;
    trace.detach();
    queue.clear();
    changes = null;
    clearTimeout(timer);
    timer = null;
  }
  function close() {
    if (closed) return;
    closed = true;
    deactivate();
    port.postMessage({type:"closed"});
    port.close();
  }
  function schedule() {
    if (!queue.size || timer) return;
    timer = setTimeout(() => {
      timer = null;
      const item = queue.values().next().value;
      if (!item) return;
      const {id,grant,request,expires} = item;
      queue.delete(id);
      try {
        if (Date.now() >= expires) throw fail("timeout");
        const wire = inspect(request,expires);
        if (Date.now() >= expires) throw fail("timeout");
        port.postMessage({id,grant,wire});
      } catch (error) {
        if (!closed) port.postMessage({id,grant,code:error.code || "failed"});
      }
      schedule();
    },0);
  }
  port.onmessageerror = close;
  port.addEventListener("close",close);
  port.onmessage = ({data}) => {
    if (closed || !data?.grant) return;
    if (data.type === "activate") {
      if (data.kind !== kind) return close();
      deactivate();
      active = data.grant;
      if (data.changes) changes = createChanges(event => emit("change",event));
      return;
    }
    if (data.grant !== active) return;
    if (data.type === "detach") return deactivate();
    if (data.type === "trace-control") {
      revision = data.revision;
      return trace.configure(data.action,data.consent);
    }
    if (data.type === "trace-ack") return trace.ack(data.id,data.accepted);
    if (data.type === "cancel") return void queue.delete(data.id);
    if (data.type !== "inspect" || queue.size >= 8 || !Number.isSafeInteger(data.expires)) return close();
    queue.set(data.id,data);
    schedule();
  };
  return {
    remote, close,
    observe(record) {
      if (!active) return;
      trace.observe(record);
      for (const observer of observers) {
        // Instrumentation must never change the app's result or exception.
        try { observer.observe(record); } catch {}
      }
    },
  };
}

// Own creation instead of accepting an arbitrary, potentially busy handle.
// There is no getter for the database. All methods execute synchronously
// inside a serialized turn, even if policy code enqueues another host call.
export async function createOwner({
  RelateDb,binding_params,binding_result,isWasmTrap,kind,name,
  timeoutMs=30000,inspectMs=timeoutMs,allow=() => true,
}) {
  if (typeof DedicatedWorkerGlobalScope === "undefined" || !(globalThis instanceof DedicatedWorkerGlobalScope) ||
      !validKind(kind) || !duration(timeoutMs) || !duration(inspectMs) || inspectMs > timeoutMs ||
      ![RelateDb,binding_params,binding_result,isWasmTrap,allow].every(f => typeof f === "function") ||
      (kind === "opfs" && !/^[A-Za-z0-9_-]{1,64}$/.test(name ?? ""))) {
    throw fail("unsupported");
  }
  const methods = ["begin","commit","rollback","executeScript","execute","classify","setStatementTimeout","reset","free"];
  if (!methods.every(k => typeof RelateDb.prototype[k] === "function")) throw fail("unsupported");
  let db = kind === "memory" ? new RelateDb(false,undefined,settings)
    : await RelateDb.open("opfs://" + name,false,undefined,settings);
  let transaction = "none", bridge;
  function lost() {
    db = null;
    bridge?.close();
  }
  function deadline(ms) {
    try { db.setStatementTimeout(ms); }
    catch (error) {
      // The owner can no longer guarantee a deadline. Never reuse a trap.
      if (!isWasmTrap(error)) db.free();
      lost();
      throw error;
    }
  }
  deadline(timeoutMs);

  function run(origin,operation,statement,task,readOnly=false) {
    if (!db) throw fail("closed");
    const before = transaction, started = performance.now();
    let result, error;
    try {
      result = task();
      return result;
    } catch (cause) {
      error = cause;
      if (isWasmTrap(cause)) lost();
      else if (origin === "app" && transaction !== "none") transaction = "failed";
      throw cause;
    } finally {
      bridge?.observe({origin,operation,statement,transaction:before,started,result,error,readOnly});
    }
  }
  function inspect(request,expires) {
    const {op,statement,parameters} = request;
    return run("inspector",op,statement,() => {
      if (transaction !== "none") throw fail("busy");
      if (!["read","explain"].includes(op) || Object.keys(request).some(k => !["op","statement","parameters"].includes(k)) ||
          !within(statement,65536) || !within(parameters,262144)) throw fail("denied");
      let params;
      try { params = binding_params(parameters); } catch { throw fail("denied"); }
      if (allow(Object.freeze({op,statement,parameters})) !== true) throw fail("denied");
      const remaining = expires - Date.now();
      if (remaining <= 0) throw fail("timeout");
      deadline(Math.min(inspectMs,remaining));
      try {
        const explain = op === "explain";
        const envelope = explain ? db.classify(statement,params)
          : db.execute(statement,params,{readOnly:true});
        return bounded(binding_result(bounded(envelope),explain));
      } catch (error) {
        if (isWasmTrap(error)) {
          lost();
          throw fail("closed");
        }
        if (error?.code === "limit") throw error;
        throw fail(/TimedOut|timed out/i.test(String(error)) ? "timeout" : "failed");
      } finally {
        if (db) deadline(timeoutMs);
      }
    });
  }

  let tail = Promise.resolve();
  function app(operation, ...args) {
    const result = tail.then(() => run("app",operation,args[0],() => {
      const value = db[operation](...args);
      if (operation === "begin") transaction = "open";
      if (["commit","rollback","reset"].includes(operation)) transaction = "none";
      if (operation === "reset") deadline(timeoutMs);
      if (transaction === "open" && (operation === "execute" || operation === "executeScript")) {
        const envelopes = operation === "execute" ? [value] : value;
        if (envelopes.some(wire => JSON.parse(wire).error)) transaction = "failed";
      }
      return value;
    },operation === "execute" && args[2]?.readOnly === true));
    tail = result.catch(() => {});
    return result;
  }

  return Object.freeze({
    execute:(statement,params) => app("execute",statement,params),
    read:(statement,params) => app("execute",statement,params,{readOnly:true}),
    executeScript:(statement,params) => app("executeScript",statement,params),
    begin:() => app("begin"), commit:() => app("commit"), rollback:() => app("rollback"),
    reset:() => app("reset"),
    connect() {
      if (!db) throw fail("closed");
      bridge?.close();
      bridge = ownerBridge(inspect,kind);
      return bridge.remote;
    },
    async dispose() {
      // Enqueue disposal in the same order as host calls.
      tail = tail.then(() => {
        const handle = db;
        lost();
        handle?.free();
      });
      await tail;
    },
  });
}

// This port is private to the trusted app and its own worker. The external
// port is separately authenticated and validated by protocol.js.
function registration(port, source, unregister) {
  let revision = 0;
  const trace = source.capabilities.includes("trace") ? traceAuthority((action,consent) => {
    port.postMessage({type:"trace-control",grant:grant.connection,action,consent,revision:++revision});
  }) : null;

  const pending = new Map();
  let serial = 0, grant, connection;
  let retry;

  // Keep only the latest invalidation while the port's delivery window
  // is full. A sequence gap is surfaced explicitly by the viewer.
  function publish(event) {
    clearTimeout(retry);
    if (connection && !connection.change(source,event)) {
      retry = setTimeout(() => publish(event),100);
    }
  }

  function read(request,signal) {
    if (!grant || signal.aborted) throw fail("cancelled");
    const expires = Math.min(grant.expires,Date.now()+30000);
    const id = ++serial;
    return new Promise((resolve,reject) => {
      const cancel = () => finish("cancelled");
      const timer = setTimeout(() => finish("timeout"),expires-Date.now());
      const finish = (code,wire) => {
        if (!pending.delete(id)) return;
        clearTimeout(timer);
        signal.removeEventListener("abort",cancel);
        if (!code && Date.now() >= expires) code = "timeout";
        if (code === "timeout" || code === "cancelled") {
          port.postMessage({type:"cancel",grant:grant.connection,id});
        }
        if (code) reject(fail(code)); else resolve(wire);
      };
      pending.set(id,finish);
      signal.addEventListener("abort",cancel,{once:true});
      port.postMessage({type:"inspect",grant:grant.connection,id,request,expires});
    });
  }

  port.addEventListener("close",unregister);
  port.onmessageerror = unregister;
  port.onmessage = ({data}) => {
    if (data?.type === "closed") return unregister();
    if (!grant || data?.grant !== grant.connection) return;
    if (data.type === "trace") {
      const accepted = data.revision === revision && connection.trace(source,data.event);
      if (grant) port.postMessage({type:"trace-ack",grant:grant.connection,id:data.event.sequence,accepted});
      return;
    }
    if (data.type === "change") {
      if (source.capabilities.includes("change")) publish(data.event);
      return;
    }
    pending.get(data.id)?.(data.code,data.wire);
  };

  function detach() {
    trace?.reset();
    if (!grant) return;
    for (const finish of pending.values()) finish("closed");
    port.postMessage({type:"detach",grant:grant.connection});
    clearTimeout(retry);
    grant = connection = null;
  }
  return {
    source, read, detach, trace,
    activate(next,server) {
      grant = next;
      connection = server;
      port.postMessage({type:"activate",grant:grant.connection,kind:source.kind,changes:source.capabilities.includes("change")});
    },
    dispose() {
      detach();
      port.removeEventListener("close",unregister);
      port.onmessage = port.onmessageerror = null;
      port.close();
    },
  };
}

const claimed = new WeakSet();
export function createRegistry() {
  const entries = new Map();
  const list = () => Array.from(entries.values(),entry => entry.source);
  let disposed = false, generation = 0, current;

  function unregister(source) {
    const entry = entries.get(source.id);
    if (!entry || entry.source.generation !== source.generation) return;
    current?.close();
    entries.delete(source.id);
    entry.dispose();
  }

  function register({name,kind,port,explain=true,changes=false,trace=false}) {
    if (disposed) throw fail("closed");
    if (entries.size >= 8) throw fail("limit");
    if (!validKind(kind) || !within(name,256) || !name.trim() ||
        !(port instanceof MessagePort) || claimed.has(port)) throw fail("unsupported");
    const capabilities = ["read","safe"];
    if (changes === true) capabilities.push("change");
    if (explain) capabilities.push("explain");
    if (trace === true) capabilities.push("trace");
    const source = Object.freeze({id:crypto.randomUUID(),generation:++generation,
      name,kind,capabilities:Object.freeze(capabilities)});
    claimed.add(port);
    const revoke = () => unregister(source);
    const entry = registration(port,source,revoke);
    entries.set(source.id,entry);
    return Object.freeze({source,revoke,trace:entry.trace?.host});
  }

  function enable(options) {
    if (disposed) throw fail("closed");
    if (!entries.size) throw fail("denied");
    const grant = ticket(options);
    current?.close();
    const roster = Array.from(entries.values());
    const {port1,port2} = new MessageChannel();
    const server = serve(port1,grant,{
      sources() {
        for (const entry of roster) {
          entry.activate(grant,server);
          entry.trace?.activate();
        }
        return roster.map(entry => entry.source);
      },
      read:(source,request,signal) => entries.get(source.id).read(request,signal),
      control:(source,action) => entries.get(source.id).trace.control(action),
      onClose() {
        if (current !== server) return;
        for (const entry of roster) entry.detach();
        current = null;
      },
    });
    current = server;
    for (const entry of roster) entry.trace?.enable();
    return Object.freeze({ticket:grant,port:port2,revoke:server.close});
  }

  return Object.freeze({
    enable, register, list, unregister,
    dispose() {
      disposed = true;
      current?.close();
      for (const entry of entries.values()) entry.dispose();
      entries.clear();
    },
  });
}
