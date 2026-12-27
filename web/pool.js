// One fair scheduler. Only owned snapshots have worker Sessions. An app
// lends a read callback and retains exclusive control over its workers.
import { Session } from "./session.js";

const fileLimit = 32 << 20;
const defaults = {
  residents: 4,
  concurrent: 3,
  bytes: 64 << 20,
  // The engine has its own 30s deadline. This catches a hung worker or
  // missing response and includes startup and message transfer.
  timeoutMs: 60000,
};

export class SnapshotPool {
  #limits;
  #next = 0;
  #entries = new Map();
  #waiting = [];
  #busy = 0;
  #borrowed = 0;
  #reserved = 0;
  #disposed = false;

  constructor(limits = {}) {
    this.#limits = { ...defaults, ...limits };
    if (Object.values(this.#limits).some(n => !Number.isSafeInteger(n) || n < 1) ||
        this.#limits.concurrent > 3) throw new Error("Invalid snapshot pool limits.");
  }

  get usage() {
    return { residents: this.#entries.size - this.#borrowed, busy: this.#busy, bytes: this.#reserved };
  }

  #reserve(bytes, borrowed = false) {
    if (this.#disposed) throw new Error("The viewer has closed.");
    if (!Number.isSafeInteger(bytes) || bytes < 0) throw new Error("Invalid snapshot size.");
    if (bytes > fileLimit) throw new Error("Choose a JSON snapshot up to 32 MiB.");
    if (borrowed && this.#borrowed >= 8) throw Error("Close a live tab before attaching more sources.");
    if ((!borrowed && this.usage.residents >= this.#limits.residents) ||
        this.#reserved + bytes > this.#limits.bytes) {
      throw new Error("Snapshot capacity reached. Close a database and retry.");
    }
    if (this.#next >= 0xffffffff) throw new Error("Source identities exhausted. Reload the page.");
    const source = Object.freeze({ id: ++this.#next, generation: 1 });
    if (borrowed) this.#borrowed++;
    const entry = { source, bytes, borrowed, queue: [], active: null, session: null };
    this.#reserved += bytes;
    this.#entries.set(source, entry);
    return entry;
  }

  // Saved copies have unknown size until their worker checks OPFS. Reserve
  // the maximum up front and return unused capacity as soon as it opens.
  open(input) {
    const stored = typeof input === "string";
    const candidate = input.kind === "opfs" || input.kind === "copy";
    // Named stores use a resident slot but no snapshot input buffer.
    const entry = this.#reserve(stored ? fileLimit : input.kind === "opfs" ? 0 : input.size);
    const ready = this.#enqueue(entry, async session => {
      const info = await (candidate ? session.openCandidate(input)
        : stored ? session.openStored(input) : session.open(input));
      if (this.#entries.has(entry.source)) {
        this.#reserved -= entry.bytes - info.size;
        entry.bytes = info.size;
      }
      return info;
    }, true);
    return Object.freeze({
      source: entry.source,
      ready,
      run: (statement, params) => this.#enqueue(entry, s => s.run(statement, params)),
      runWire: (statement, parameters, { signal, current } = {}) => this.#enqueue(entry, s => {
        // This job may have waited behind another query on the same worker.
        if (current && !current()) throw new Error("This snapshot is closed.");
        return s.runWire(statement, parameters);
      }, false, signal),
      keep: () => this.#enqueue(entry, s => s.keep()),
      close: () => this.#release(entry),
    });
  }

  // Abort detaches only this proxy. Even a timeout cannot terminate the
  // host's worker or interrupt another consumer on the same application.
  borrow(name, read) {
    const entry = this.#reserve(0,true);
    const stop = new AbortController();
    entry.session = {close:() => stop.abort()};
    return Object.freeze({
      source:entry.source,
      ready:Promise.resolve({name,version:"1.6",live:true}),
      runWire:(statement,parameters = "{}",{signal,current,explain} = {}) => this.#enqueue(entry, () => {
        if (current && !current()) throw Error("Disconnected.");
        return read(statement,parameters,{
          signal:signal ? AbortSignal.any([signal,stop.signal]) : stop.signal,explain,
        });
      },false,signal),
      close:() => this.#release(entry,"App disconnected."),
    });
  }

  discover() { return this.#metadata(session => session.discover()); }
  list() { return this.#metadata(session => session.list()); }

  async #metadata(read) {
    // A transient worker lists filenames without opening an engine. Reuse
    // a resident worker when possible so listing also respects the cap.
    const existing = Array.from(this.#entries.values()).find(e => !e.borrowed);
    const entry = existing ?? this.#reserve(0);
    try {
      return await this.#enqueue(entry, read);
    } finally {
      if (!existing) this.#release(entry);
    }
  }

  #enqueue(entry, work, opening = false, signal) {
    if (!this.#entries.has(entry.source)) return Promise.reject(new Error("This snapshot is closed."));
    return new Promise((resolve, reject) => {
      const job = { work, opening, resolve, reject };
      if (signal) {
        signal.throwIfAborted();
        const cancel = () => {
          entry.queue.splice(entry.queue.indexOf(job), 1);
          if (!entry.queue.length) this.#waiting = this.#waiting.filter(e => e !== entry);
          reject(signal.reason);
        };
        signal.addEventListener("abort", cancel, { once: true });
        job.detach = () => signal.removeEventListener("abort", cancel);
      }
      entry.queue.push(job);
      if (!entry.active && entry.queue.length === 1) this.#waiting.push(entry);
      this.#drain();
    });
  }

  // Each ready source gets one turn before moving to the back of the
  // queue. Never post a second operation to a busy worker.
  #drain() {
    while (!this.#disposed && this.#waiting.length && this.#busy < this.#limits.concurrent) {
      const entry = this.#waiting.shift();
      const job = entry.queue.shift();
      job.detach?.();
      entry.active = job;
      this.#busy++;
      job.timer = setTimeout(() => this.#release(entry, entry.borrowed ? "App timed out. Close and attach again." : "Worker timed out. Reopen the snapshot."),
        this.#limits.timeoutMs);
      this.#execute(entry, job);
    }
  }

  async #execute(entry, job) {
    try {
      entry.session ??= new Session(message => this.#release(entry, message));
      const result = await job.work(entry.session);
      if (entry.active === job) job.resolve(result);
    } catch (error) {
      if (entry.active !== job) return;
      job.reject(error);
      if (job.opening || !entry.session) this.#release(entry, error.message);
    } finally {
      if (entry.active === job) {
        this.#finish(entry);
        if (entry.queue.length) this.#waiting.push(entry);
        this.#drain();
      }
    }
  }

  #finish(entry) {
    clearTimeout(entry.active.timer);
    entry.active = null;
    this.#busy--;
  }

  #release(entry, message = "This snapshot is closed.") {
    if (!this.#entries.delete(entry.source)) return;
    if (entry.borrowed) this.#borrowed--;
    this.#reserved -= entry.bytes;
    this.#waiting = this.#waiting.filter(other => other !== entry);
    const error = new Error(message);
    if (entry.active) {
      entry.active.reject(error);
      this.#finish(entry);
    }
    for (const job of entry.queue.splice(0)) {
      job.detach?.();
      job.reject(error);
    }
    entry.session?.close(message);
    entry.session = null;
    this.#drain();
  }

  close() {
    this.#disposed = true;
    for (const entry of this.#entries.values()) this.#release(entry);
  }
}
