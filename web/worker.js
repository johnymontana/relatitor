// The only owner of the WASM session, original bytes and OPFS handles (#89).
import init, { Snapshot } from "./dist/engine.js";

import { bounded } from "./response.js";

let current;
let ready;

function checkSize(bytes) {
  const max = Snapshot.max_bytes();
  if (bytes > max) {
    throw new Error("This store is too large for the browser (" + (max >> 20) +
      " MiB maximum). Open it on desktop.");
  }
}

function checkName(name) {
  if (!name || /[/\\\0]/.test(name) || !name.toLowerCase().endsWith(".rl")) {
    throw new Error("Choose a single .rl file with a JSON snapshot.");
  }
}

async function directory(create = false) {
  if (!navigator.storage?.getDirectory) {
    throw new Error("Browser storage is unavailable. Use HTTPS or localhost, or drop a file.");
  }
  const root = await navigator.storage.getDirectory();
  return root.getDirectoryHandle("relatitor", { create });
}

async function listStores() {
  const names = [];
  let folder;
  try {
    folder = await directory();
  } catch (error) {
    if (error.name === "NotFoundError") return names;
    throw error;
  }
  for await (const [name, handle] of folder) {
    if (handle.kind === "file" && name.toLowerCase().endsWith(".rl")) names.push(name);
  }
  return names.sort();
}

async function readStore(name) {
  checkName(name);
  const handle = await (await directory()).getFileHandle(name);
  const input = await handle.createSyncAccessHandle();
  try {
    const size = input.getSize();
    checkSize(size);
    const bytes = new Uint8Array(size);
    if (input.read(bytes, { at: 0 }) !== size) throw new Error("The saved copy is incomplete.");
    return bytes;
  } finally {
    input.close();
  }
}

// Serialize the existence check and creation across tabs on this origin.
// Only an explicit Keep request writes, and only the exact file we opened.
async function keep({ name, bytes }) {
  if (!bytes) throw new Error("This copy is already in browser storage.");
  const folder = await directory(true);
  await navigator.locks.request("relatitor-copy", async () => {
    if ((await listStores()).includes(name)) {
      throw new Error("A copy with this name already exists. Rename the dropped file to keep both.");
    }
    const handle = await folder.getFileHandle(name, { create: true });
    try {
      const output = await handle.createSyncAccessHandle();
      try {
        if (output.write(bytes, { at: 0 }) !== bytes.length) {
          throw new Error("The browser could not save the complete file. Check available space.");
        }
        output.flush();
      } finally {
        output.close();
      }
    } catch (error) {
      await folder.removeEntry(name);
      throw error;
    }
  });
  current.bytes = null;
  return name;
}

function open(name, bytes, stored) {
  // A failed open leaves the previous read-only session in place.
  const session = new Snapshot(bytes);
  current?.session.free();
  current = { name, session, bytes: stored ? null : bytes };
  return { name, version: Snapshot.version(), size: bytes.length, stored };
}

// Preserve 64-bit node ids and integer values across structured clone.
function typed(key, value, context) {
  if (Number.isInteger(value) && !Number.isSafeInteger(value)) {
    if (!context?.source) throw new Error("Update the browser to read large integers exactly.");
    if (/^-?\d+$/.test(context.source)) return BigInt(context.source);
  }
  return value;
}

async function dispatch({ action, file, name, statement, params, parameters }) {
  if (action === "list") return listStores();
  await (ready ??= init());
  if (action === "drop") {
    checkName(file?.name);
    checkSize(file.size);
    return open(file.name, new Uint8Array(await file.arrayBuffer()), false);
  }
  if (action === "stored") return open(name, await readStore(name), true);
  if (!current) throw new Error("Open a .rl file first.");
  if (action === "keep") return keep(current);
  if (action === "wire") return bounded(current.session.run(statement, parameters));
  if (action === "run" || action === "explain") {
    const args = JSON.stringify(params, (_, value) =>
      typeof value === "bigint" ? JSON.rawJSON(value.toString()) : value);
    const result = current.session[action](statement, args);
    return JSON.parse(bounded(result), typed);
  }
  throw new Error("Unknown session request.");
}

let queue = Promise.resolve();
self.onmessage = ({ data }) => {
  // Awaiting an OPFS handle must not let a query overtake its open.
  queue = queue.then(async () => {
    try {
      self.postMessage({ id: data.id, result: await dispatch(data) });
    } catch (error) {
      const fatal = error instanceof WebAssembly.RuntimeError;
      let message = error.message ?? String(error);
      if (fatal) message = "The WebAssembly session stopped. Reload and try a smaller store or query.";
      if (error.name === "QuotaExceededError") message = "Not enough space in browser storage.";
      self.postMessage({ id: data.id, error: message, fatal });
    }
  });
};
