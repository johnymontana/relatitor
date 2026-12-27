// Query across coordinates worker reads. Only the portable Rust reducer runs
// here. Sessions, limits and read-only enforcement stay with the owners.
import init, { QueryAcross } from "./dist/engine.js";

let ready;

export function stringifyWire(value) {
  return JSON.stringify(value, (_, item) =>
    typeof item === "bigint" ? JSON.rawJSON(item.toString()) : item);
}

export function parseWire(text) { return JSON.parse(text, exact); }

function exact(_, value, context) {
  if (Number.isInteger(value) && !Number.isSafeInteger(value)) {
    if (!context?.source) throw new Error("Update the browser to read large integers exactly.");
    if (/^-?\d+$/.test(context.source)) return BigInt(context.source);
  }
  return value;
}

function failure(error) {
  const message = error?.message ?? String(error);
  if (/timed? ?out|stopped after \d+ ms/i.test(message)) return "timeout";
  if (/\b(locked|busy)\b/i.test(message)) return "locked";
  if (/^Response exceeds /i.test(message)) return "limit";
  if (/session is closed|snapshot is closed|engine could not start|session stopped/i.test(message)) {
    return "disconnected";
  }
  return "failed";
}

// resolve(source) must return the *same* pool handle while this incarnation
// is available. Never use a database name to look up a replacement.
export async function startAcross({ targets, resolve, statement, parameters = "{}", onProgress }) {
  const reviewed = Object.freeze(targets.map(({ source, label }) =>
    Object.freeze({ source: Object.freeze({ ...source }), label })));
  await (ready ??= init());
  let run, bytes = 0;
  try {
    run = new QueryAcross(JSON.stringify(reviewed), statement, parameters);
  } catch (error) {
    throw new Error(String(error));
  }
  const text = run.statement();
  const wire = run.wire();
  const controller = new AbortController();
  const started = new Map();
  const { promise: done, resolve: finish, reject } = Promise.withResolvers();

  function current(source) {
    try {
      const handle = resolve(source);
      return handle?.source.id === source.id && handle.source.generation === source.generation
        ? handle : null;
    } catch {
      return null;
    }
  }

  async function read(index) {
    const { source } = reviewed[index];
    started.set(index, performance.now());
    let handle;
    let kind;
    let payload;
    try {
      handle = current(source);
      if (!handle) throw new Error("This snapshot is closed.");
      payload = await handle.runWire(text, wire, {
        signal: controller.signal,
        current: () => current(source) === handle,
      });
      kind = "rows";
    } catch (error) {
      kind = failure(error);
      payload = String(error?.message ?? error).slice(0, 4096);
    }
    // Stop has released the reducer. The worker can finish its bounded read
    // in the background without disrupting a later query on that session.
    if (!run) return;
    const stillCurrent = handle && current(source) === handle;
    run.settle(index, JSON.stringify(stillCurrent ? source : null),
      Math.round(performance.now() - started.get(index)), kind, payload);
    started.delete(index);
    pump();
  }

  function release() {
    run?.free();
    run = null;
    controller.abort();
  }

  function failed(error) {
    release();
    reject(error);
  }

  function pump() {
    if (!run) return;
    for (let i = run.claim(); i !== undefined; i = run.claim()) {
      // A failure before the first await must not recurse into this loop.
      Promise.resolve().then(() => run && read(i)).catch(failed);
    }
    const raw = run.report();
    const report = parseWire(raw);
    if (run.complete()) {
      const encoder = new TextEncoder();
      bytes = encoder.encode(raw).length + encoder.encode(statement).length + encoder.encode(parameters).length;
      release();
      finish(report);
    } else {
      onProgress?.(report);
    }
  }

  function stop() {
    if (!run) return;
    for (const [index, time] of started) {
      run.settle(index, JSON.stringify(reviewed[index].source),
        Math.round(performance.now() - time), "stopped", "");
    }
    run.stop();
    pump();
  }

  try {
    pump();
  } catch (error) {
    release();
    throw error;
  }
  return Object.freeze({ targets: reviewed, statement: text, parameters, done, stop, get bytes() { return bytes; } });
}
