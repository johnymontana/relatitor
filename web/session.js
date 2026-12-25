// One dedicated worker per browser session. Values in parameters and results
// use the core's tagged Value format, including nodes and relationships.
export class Session {
  #worker = new Worker(new URL("./worker.js", import.meta.url), { type: "module" });
  #next = 0;
  #pending = new Map();

  constructor(onFatal) {
    const fail = message => {
      this.close(message);
      onFatal?.(message);
    };
    this.#worker.onmessage = ({ data }) => {
      const job = this.#pending.get(data.id);
      this.#pending.delete(data.id);
      if (data.fatal) fail(data.error);
      if (data.error) job?.reject(new Error(data.error));
      else job?.resolve(data.result);
    };
    this.#worker.onerror = () => fail("The browser engine could not start. Reload the page.");
    this.#worker.onmessageerror = () => fail("The browser could not receive the query result.");
  }

  #send(action, fields = {}) {
    return new Promise((resolve, reject) => {
      if (!this.#worker) throw new Error("This session is closed.");
      const id = ++this.#next;
      this.#worker.postMessage({ id, action, ...fields });
      this.#pending.set(id, { resolve, reject });
    });
  }

  open(file) { return this.#send("drop", { file }); }
  discover() { return this.#send("discover"); }
  openCandidate(candidate) { return this.#send("candidate", { candidate }); }
  list() { return this.#send("list"); }
  openStored(name) { return this.#send("stored", { name }); }
  keep() { return this.#send("keep"); }
  run(statement, params = {}) { return this.#send("run", { statement, params }); }
  // The GPUI client decodes ResultSet directly in Rust. Keep its typed
  // JSON intact, including integer ids beyond JavaScript's safe range.
  runWire(statement, parameters = "{}") { return this.#send("wire", { statement, parameters }); }
  explain(statement, params = {}) { return this.#send("explain", { statement, params }); }

  close(message = "This session is closed.") {
    this.#worker?.terminate();
    this.#worker = null;
    for (const job of this.#pending.values()) job.reject(new Error(message));
    this.#pending.clear();
  }
}

// Pair each completion with the ticket issued before dispatch, including
// failures. The worker's typed result remains a string even over JSON-only
// transports so its integer values never pass through JS numbers.
export class SnapshotReads {
  #run = 0;
  constructor(source, emit) {
    this.source = Object.freeze({ ...source });
    this.emit = emit;
  }

  beginRun() {
    const run = ++this.#run;
    let request = 0;
    return async (operation, read) => {
      const ticket = { source: this.source, run, request: ++request, operation };
      this.emit("begin", JSON.stringify(ticket));
      const started = performance.now();
      let outcome;
      try {
        outcome = { rows: await read() };
      } catch (error) {
        outcome = { error: error.message || String(error) };
      }
      const elapsedMs = Math.round(performance.now() - started);
      this.emit("reply", JSON.stringify({ ticket, elapsedMs, outcome }));
      return !("error" in outcome);
    };
  }
}
