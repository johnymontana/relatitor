// A transport limit, independent of engine memory and display row limits.
const maxBytes = 8 << 20;
export function measured(text,limit = maxBytes) {
  const size = text.length > limit ? Infinity : new TextEncoder().encode(text).length;
  if (size > limit) {
    if (limit !== maxBytes) throw Error("Response exceeds budget. Select fewer columns or limit the query.");
    throw new Error("Response exceeds 8 MiB. Select fewer columns or limit the query.");
  }
  return size;
}

export function bounded(text) {
  measured(text);
  return text;
}

// Charge serialized data, including alignment cells and input drafts. These
// are retention budgets for payloads, not estimates of JS object sizes.
export function remember(candidates,limit = 24 << 20) {
  const kept = [];
  for (const item of new Set(candidates)) {
    if (!item) continue;
    if (item.bytes > limit) {
      if (!kept.length) throw Error("Result history full. Select fewer columns, rows or databases.");
      continue;
    }
    kept.push(item);
    limit -= item.bytes;
    if (kept.length === 3) break;
  }
  return kept;
}
