// A transport limit, independent of engine memory and display row limits.
const maxBytes = 8 << 20;
export function bounded(text) {
  if (text.length > maxBytes || new TextEncoder().encode(text).length > maxBytes) {
    throw new Error("Response exceeds 8 MiB. Select fewer columns or limit the query.");
  }
  return text;
}
