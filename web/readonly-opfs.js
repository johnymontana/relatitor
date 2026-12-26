// Local implementation of the Relate 1.6.0 wasm-bindgen storage imports.
// Packaged at the pinned snippet URL. No path creates, truncates or writes.
// A worker owns one reader. Never reuse handle IDs across sessions.
import { files, verify } from "../../../../../storage.js";

const handles = new Map();
let next = 0;
let selection;

export function select(candidate) {
  if (handles.size || selection) throw new Error("Close the existing OPFS reader first.");
  selection = candidate;
}

export function release() {
  selection = undefined;
  for (const id of handles.keys()) slotClose(id);
}

export async function prepareOpfs(name) {
  const input = selection;
  selection = undefined;
  if (!input || input.kind !== "opfs" || name !== input.name) throw new Error("Invalid database selection.");
  const ids = [];
  try {
    const directory = await verify(input);
    for (const path of files) {
      const file = await directory.getFileHandle(path);
      const handle = await file.createSyncAccessHandle({ mode: "read-only" });
      const id = next++;
      handles.set(id, handle);
      ids.push(id);
    }
    await verify(input);
    return { catalog: ids[0], slots: ids.slice(1) };
  } catch (error) {
    release();
    if (["NoModificationAllowedError", "InvalidStateError"].includes(error.name)) {
      throw new Error("Database busy. Close its writer and retry, or ask the owning app about live registration.");
    }
    throw error;
  }
}

export function slotSize(id) { return handles.get(id).getSize(); }
export function slotRead(id, memory, ptr, len, at) {
  return handles.get(id).read(new Uint8Array(memory.buffer, ptr, len), { at });
}
export function slotClose(id) {
  const handle = handles.get(id);
  handles.delete(id);
  handle?.close();
}
export function slotWrite() { throw new Error("Read-only OPFS reader."); }
export const slotTruncate = slotWrite;
export const slotFlush = slotWrite;
