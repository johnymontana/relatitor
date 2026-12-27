// One stream per registered worker. Neither the execution wrapper nor the
// app-page relay keeps query history. Only the consenting client buffers it.
const stats = {
  nodes_created:"nodesCreated", nodes_deleted:"nodesDeleted",
  relationships_created:"relationshipsCreated", relationships_deleted:"relationshipsDeleted",
  properties_set:"propertiesSet",
};
const encoder = new TextEncoder();
const size = event => encoder.encode(JSON.stringify(event)).length;
const control = new Set(["start","revoke","pause","resume","clear"]);
const failure = error => ["busy","denied","limit","timeout"].includes(error?.code)
  ? error.code : "failed";

function describe(event,record,options) {
  const {operation,result,error,origin,statement} = record;
  if (options.text && statement) event.statement = statement.slice(0,4096);
  if (error) {
    event.status = failure(error);
    return;
  }
  if (!["execute","executeScript","read","explain"].includes(operation)) return;

  const envelopes = operation === "executeScript" ? result : [result];
  let remaining = 1 << 20;
  for (const wire of envelopes) {
    // Never parse unbounded app output for instrumentation. This limit is
    // separate from the read transfer cap. Missing observations create gaps.
    if (wire.length > remaining || (remaining -= encoder.encode(wire).length) < 0) {
      throw Error("Envelope over trace budget");
    }
    const raw = JSON.parse(wire);
    if (raw.error) {
      event.status = /timed out|TimedOut/i.test(raw.error) ? "timeout" : "failed";
      continue;
    }
    // Eligibility comes from the owner, never a prefix test on Cypher.
    if (operation==="execute" && raw.queryType==="r" || operation==="read") event.readOnly=true;
    event.rows += origin === "app" ? raw.rows.length : raw.totalRows;
    for (const [key,name] of Object.entries(stats)) {
      const n = raw.stats?.[key];
      if (Number.isSafeInteger(n) && n >= 0) {
        event.stats ??= {};
        event.stats[name] = (event.stats[name] ?? 0) + n;
      }
    }
    if (options.diagnostics) {
      // No parameter map, returned rows, raw exception or notification. A
      // plan can contain literals and needs its own sensitive-data opt-in.
      const detail = {};
      for (const field of ["elapsed_ms","parse_ms","plan_ms","execute_ms","result_generation_ms"]) {
        if (Number.isFinite(raw[field])) detail[field] = raw[field];
      }
      if (raw.plan) detail.plan = raw.plan;
      if (Object.keys(detail).length) event.diagnostic = JSON.stringify(detail).slice(0,4096);
    }
  }
}

// The worker sends directly, never awaiting a subscriber. Track only byte
// counts until the app page acknowledges receipt or reports downstream loss.
export function workerTrace(send) {
  let options, paused, sequence, dropped, pendingBytes;
  const pending = new Map();
  function detach() {
    options = null;
    pending.clear();
    paused = false;
    sequence = dropped = pendingBytes = 0;
  }
  detach();
  function ack(id,accepted) {
    if (!pending.has(id)) return;
    pendingBytes -= pending.get(id);
    pending.delete(id);
    if (!accepted) dropped++;
  }
  function publish(operation,record) {
    const event = {
      sequence:++sequence, at:Date.now(), operation, origin:record?.origin ?? "app",
      transaction:record?.transaction ?? "none", status:"ok", rows:0, dropped,
      durationMs:record ? Math.max(0,Math.round(performance.now() - record.started)) : 0,
      consent:!options ? "off" : options.diagnostics ? "diagnostics" : options.text ? "text" : "metadata",
    };
    try {
      if (record && pending.size >= 32) { dropped++; return; }
      if (record) describe(event,record,options);
      const bytes = size(event);
      if (record && pendingBytes + bytes > (64 << 10)) { dropped++; return; }
      send(event);
      dropped = 0;
      if (record) {
        pending.set(sequence,bytes);
        pendingBytes += bytes;
      }
    } catch { dropped++; }
  }
  return {
    ack, detach,
    configure(action,consent) {
      if (action === "start") { options = consent; paused = false; }
      if (action === "pause") paused = true;
      if (action === "resume") paused = false;
      if (action === "revoke") options = null;
      if (action === "revoke" || action === "clear" || action === "start") {
        pending.clear();
        pendingBytes = dropped = 0;
      }
      publish(action);
    },
    observe(record) {
      if (options && !paused) publish(record.operation === "executeScript" ? "script" : record.operation,record);
    },
  };
}

// The app alone grants consent. A panel may suspend or clear that grant,
// but cannot enable a trace, escalate its scope or undo a host suspension.
export function traceAuthority(send) {
  let allowed, started, options, hostPaused;
  function reset() {
    allowed = started = hostPaused = false;
    options = null;
  }
  reset();
  const deny = () => { throw Object.assign(Error("Trace not authorized"),{code:"denied"}); };
  function start({text=false,diagnostics=false}={}) {
    if (!allowed || typeof text !== "boolean" || typeof diagnostics !== "boolean") deny();
    options = {text,diagnostics};
    hostPaused = false;
    if (started) send("start",options);
  }
  function control(action,host=false) {
    if (!options || (!host && hostPaused && action === "resume")) deny();
    if (action === "pause" && host) hostPaused = true;
    if (action === "resume" && host) hostPaused = false;
    if (action === "revoke") options = null;
    if (started) send(action);
  }
  return {
    reset, control,
    enable() { allowed = true; },
    activate() {
      started = true;
      if (options) {
        send("start",options);
        if (hostPaused) send("pause");
      }
    },
    host:Object.freeze({
      start, pause:() => control("pause",true), resume:() => control("resume",true),
      clear:() => control("clear",true), revoke:() => { if (options) control("revoke",true); },
    }),
  };
}

// Pass only validated trace events from ONE registration. On connection
// loss call clear() and discard the buffer. Controls are not query rows.
export class TraceBuffer {
  constructor() { this.clear(); }
  clear() {
    this.events = [];
    this.sequence = this.bytes = this.dropped = 0;
    this.paused = false;
    this.consent = "off";
  }
  push(event) {
    if (event.sequence <= this.sequence) return;
    const gap = event.sequence - this.sequence - 1;
    if (["clear","start","revoke"].includes(event.operation)) {
      const suspended = this.paused;
      this.clear();
      this.paused = suspended && event.operation === "clear";
    } else {
      this.dropped += Math.max(event.dropped,gap);
    }
    this.sequence = event.sequence;
    this.consent = event.consent;
    if (event.operation === "pause" || event.operation === "resume") this.paused = event.operation === "pause";
    if (control.has(event.operation) || this.paused || this.consent === "off") return;
    this.events.push(event);
    this.bytes += size(event);
    while (this.events.length > 128 || this.bytes > (128 << 10)) {
      this.bytes -= size(this.events.shift());
      this.dropped++;
    }
  }
}
