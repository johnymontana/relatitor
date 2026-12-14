// Derive the alternate names for the exact tier-C features that ship.
// Usage: node scripts/basemap/aliases.mjs [destination] [source directory]
// Only the two DBF tables already pinned by #47 are read. No downloads.
import { createHash } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { read } from "./rbt-read.mjs";

const dest = process.argv[2] ?? fileURLToPath(new URL("../../assets/basemap", import.meta.url));
const source = process.argv[3] ?? resolve(dest, "source");
const hashes = new Map(readFileSync(new URL("SHA256SUMS", import.meta.url), "utf8")
  .trim().split(/\r?\n/).map(line => line.split(/\s+/).reverse()));
const tier = read(readFileSync(resolve(dest, "tier-c.rbt")));

// Fixed-width Natural Earth dBase records, with UTF-8 names.
function rows(file, key) {
  const path = "10m_cultural/ne_10m_" + file + ".dbf";
  const bytes = readFileSync(resolve(source, path));
  if (createHash("sha256").update(bytes).digest("hex") !== hashes.get(path)) {
    throw new Error("Unverified Natural Earth table " + path);
  }
  const n = bytes.readUInt32LE(4);
  const start = bytes.readUInt16LE(8);
  const length = bytes.readUInt16LE(10);
  const fields = [];
  for (let pos = 32; bytes[pos] !== 13; pos += 32) {
    const name = bytes.toString("ascii", pos, pos + 11).split("\0")[0].toLowerCase();
    fields.push([name, bytes[pos + 16]]);
  }
  const result = new Map();
  for (let i = 0; i < n; i++) {
    let pos = start + i * length + 1;
    const data = {};
    for (const [field, width] of fields) {
      data[field] = bytes.toString("utf8", pos, pos + width).split("\0")[0].trim();
      pos += width;
    }
    result.set(data[key], data);
  }
  return result;
}

const lines = [];
function aliases(level, file, key, fields) {
  const source = rows(file, key);
  const { columns } = tier.layers.find(l => l.name === level);
  const codes = columns.find(c => c.name === "code").values;
  const names = columns.find(c => c.name === "name").values;
  codes.forEach((code, i) => {
    const row = source.get(code);
    if (!row || row.name !== (names[i] ?? "")) throw new Error("Name mismatch for " + code);
    const columns = level === "countries" ?
      [...fields, ...Object.keys(row).filter(k => /^name_[a-z]{2}$/.test(k) || k === "name_zht")] : fields;
    const other = new Set(columns.flatMap(k => row[k].split("|"))
      .map(s => s.trim()).filter(s => s && s !== "-99" && s !== row.name));
    if (!row.name) return;
    if (row.postal?.length === 1) other.delete(row.postal);
    const values = [level, String(i), row.name, ...other];
    if (values.some(s => /[\r\n\t\uFFFD]/u.test(s))) throw new Error("Invalid name for " + code);
    lines.push(values.join("\t"));
  });
}

aliases("countries", "admin_0_countries", "adm0_a3",
  ["name_alt", "name_long", "name_en", "name_ciawf", "formal_en", "abbrev", "adm0_a3", "postal"]);
aliases("admin1", "admin_1_states_provinces", "adm1_code",
  ["name_alt", "name_local", "name_en", "woe_name", "gn_name"]);
writeFileSync(resolve(dest, "aliases.tsv"), lines.join("\n") + "\n");
