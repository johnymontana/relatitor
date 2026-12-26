// Metadata only. Never open an engine or create an entry while browsing.
export const validName = name => typeof name === "string" && /^[A-Za-z0-9_-]{1,64}$/.test(name);
export const files = ["catalog", ...Array.from({length: 64}, (_, i) => "slot-" + String(i).padStart(2, "0"))];

export async function storage() {
  if (!navigator.storage?.getDirectory) {
    throw new Error("Browser storage is unavailable. Use HTTPS or localhost, or drop a file.");
  }
  return navigator.storage.getDirectory();
}

async function directory(root, name) {
  try { return await root.getDirectoryHandle(name); }
  catch (error) {
    if (error.name !== "NotFoundError") throw error;
  }
}

async function describe(kind, name, handle) {
  const candidate = { kind, name, handle };
  try {
    if (kind === "opfs") {
      const found = new Set();
      for await (const [key, entry] of handle) if (entry.kind === "file") found.add(key);
      const missing = files.find(key => !found.has(key));
      if (missing) throw new Error("Incomplete Relate database. Missing " + missing + ".");
    }
    const file = kind === "opfs" ? await handle.getFileHandle("catalog") : handle;
    const { size, lastModified } = await file.getFile();
    if (size === 0) throw new Error("Empty or incomplete " + (kind === "opfs" ? "catalog." : "copy."));
    Object.assign(candidate, { file, size, lastModified });
  } catch (error) {
    candidate.error = error.message || "Storage metadata is unavailable.";
  }
  return candidate;
}

export async function discover() {
  const root = await storage();
  const stores = [];
  for (const [kind, folder] of [["copy", "relatitor"], ["opfs", "relate"]]) {
    const dir = await directory(root, folder);
    if (!dir) continue;
    for await (const [name, handle] of dir) {
      if (kind === "copy" ? handle.kind === "file" && /\.rl$/i.test(name)
        : handle.kind === "directory" && validName(name)) {
        stores.push(await describe(kind, name, handle));
      }
    }
  }
  return stores.sort((a, b) => a.name.localeCompare(b.name));
}

export async function verify(candidate) {
  const { kind, name, handle, file, size, lastModified, error } = candidate;
  if (error) throw new Error(error);
  if (kind === "opfs" ? !validName(name) : kind !== "copy" || !/\.rl$/i.test(name)) {
    throw new Error("Invalid storage selection.");
  }
  const parent = await (await storage()).getDirectoryHandle(kind === "opfs" ? "relate" : "relatitor");
  const entry = await (kind === "opfs" ? parent.getDirectoryHandle(name) : parent.getFileHandle(name));
  const selected = kind === "opfs" ? await entry.getFileHandle("catalog") : entry;
  const info = await selected.getFile();
  if (!await entry.isSameEntry(handle) || !await selected.isSameEntry(file) ||
      size !== info.size || lastModified !== info.lastModified) {
    throw new Error("Storage entry changed. Refresh Fleet and select it again.");
  }
  return entry;
}
