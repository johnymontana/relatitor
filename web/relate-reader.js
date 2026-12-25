// Worker-only. Import this module only for sources using the published binding.
import init, { RelateDb } from "./dist/relate/relate.js";
import { isWasmTrap } from "./dist/relate/trap.js";
import { binding_params, binding_result } from "./dist/engine.js";
import { bounded } from "./response.js";

const limits = Object.freeze({
  safeMode: true, expressionMemoryLimit: 16 << 20, logicalGraphSizeLimit: 128 << 20,
});

import { select, release } from "./dist/relate/snippets/relate-wasm-790feba5c64d2149/js/opfs.js";

export async function openReader(candidate) {
  await init();
  select(candidate);
  try {
    return reader(await RelateDb.open("opfs://" + candidate.name, true, undefined, limits));
  } catch (error) {
    release();
    if (isWasmTrap(error)) throw new WebAssembly.RuntimeError("Relate open trapped.");
    throw error;
  }
}

// Takes ownership. Only the two read operations and disposal cross this boundary.
export function reader(db) {
  function query(statement, parameters, explain) {
    if (!db) throw new Error("The Relate worker has stopped. Reopen this database.");
    try {
      const params = binding_params(parameters);
      db.setStatementTimeout(30000);
      // execute accepts exactly one statement. classify plans without executing.
      const envelope = explain ? db.classify(statement, params)
        : db.execute(statement, params, { readOnly: true });
      return bounded(binding_result(bounded(envelope), explain));
    } catch (cause) {
      if (isWasmTrap(cause)) {
        db = null;
        throw new WebAssembly.RuntimeError("The Relate engine trapped. Reopen this database.");
      }
      const message = cause.message ?? String(cause);
      if (/TimedOut|timed out/i.test(message)) throw new Error("Query timed out. Try a narrower read.");
      throw new Error(message);
    }
  }
  return Object.freeze({
    run: (statement, parameters) => query(statement, parameters, false),
    explain: (statement, parameters) => query(statement, parameters, true),
    free() { db?.free(); db = null; },
  });
}
