// Static viewer only. The host initializes viewer.js once, before opening
// any sources. Its Wasm catalog reducer shares the desktop schema decoders.
import { CatalogReader } from "./dist/viewer.js";

export class Catalog {
  #session;
  #source;
  #reader;
  #refresh;

  constructor(session) {
    this.#session = session;
    this.#source = Object.freeze({ ...session.source });
    this.#reader = new CatalogReader(JSON.stringify(this.#source));
  }

  #check() {
    const current = this.#session?.source;
    if (!current || current.id !== this.#source.id || current.generation !== this.#source.generation) {
      throw new Error("This catalog source is no longer open.");
    }
  }

  // Each statement uses the same guarded runWire as Query and yields to
  // the pool. A failed schema procedure does not discard any other facts.
  async refresh(options) {
    this.#check();
    const request = this.#refresh = Symbol();
    for (const [field, statement] of JSON.parse(this.#reader.summary())) {
      let rows, failure;
      try {
        rows = await this.#session.runWire(statement,"{}",options);
      } catch (error) {
        if (error.code === "busy" || (options?.current && !options.current())) throw error;
        failure = error.message || String(error);
      }
      this.#check();
      if (this.#refresh !== request) throw new Error("A newer refresh superseded this one.");
      this.#reader.observe(JSON.stringify(this.#source), JSON.stringify(field),
        BigInt(Date.now()), rows, failure);
    }
    return JSON.parse(this.#reader.result());
  }

  async #read(request) {
    this.#check();
    let plan;
    try {
      plan = JSON.parse(this.#reader.lookup(JSON.stringify(request)));
    } catch (error) {
      throw new Error(String(error));
    }
    const rows = await this.#session.runWire(plan.statement, plan.parameters);
    this.#check();
    return { source: this.#source, observedAt: Date.now(), coverage: plan.coverage, rows };
  }

  sample() { return this.#read("sample"); }
  inspect(element) { return this.#read({ inspect: element }); }
  neighbors(element) { return this.#read({ neighbors: element }); }

  // A reader borrows its session. Close the reader before releasing the
  // owning pool handle so pending replies cannot update this source.
  close() {
    this.#session = null;
    this.#reader?.free();
    this.#reader = null;
  }
}
