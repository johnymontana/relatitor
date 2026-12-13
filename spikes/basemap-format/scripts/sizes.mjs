// Prints the size of every candidate, per tier and in total, and per layer
// for the formats written one file per layer. Reads out/ after
// scripts/run-all.sh has built it. Sizes in bytes and MB (10^6 bytes).
import { existsSync, readdirSync, statSync } from "node:fs";
import { fileURLToPath } from "node:url";
import path from "node:path";

const spike = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const out = path.join(spike, "out");
const tiers = ["A", "B", "C"];
const size = (p) => (existsSync(p) ? statSync(p).size : 0);
const dirSum = (d, suffix) =>
  existsSync(d) ? readdirSync(d).filter((f) => f.endsWith(suffix)).reduce((s, f) => s + size(path.join(d, f)), 0) : 0;
const mb = (b) => (b / 1e6).toFixed(2);

const candidates = [
  ["(a) GeoJSON", (t) => dirSum(path.join(out, "geojson", t), ".json")],
  ["(a) GeoJSON, gzipped", (t) => dirSum(path.join(out, "geojson", t), ".json.gz")],
  ["(b) TopoJSON", (t) => size(path.join(out, "topojson", `${t}.json`))],
  ["(b) TopoJSON, gzipped", (t) => size(path.join(out, "topojson", `${t}.json.gz`))],
  ["(c) RBT1", (t) => size(path.join(out, "rbt", `${t}.rbt`))],
  ["(c) RBT1, gzipped", (t) => size(path.join(out, "rbt", `${t}.rbt.gz`))],
  ["(d) FlatGeobuf", (t) => dirSum(path.join(out, "fgb", t), ".fgb")],
  ["(d) GeoParquet", (t) => dirSum(path.join(out, "parquet", t), ".parquet")],
];

console.log("candidate | tier A MB | tier B MB | tier C MB | total MB");
console.log("---|---|---|---|---");
for (const [label, f] of candidates) {
  const s = tiers.map(f);
  console.log(`${label} | ${s.map(mb).join(" | ")} | ${mb(s.reduce((a, b) => a + b, 0))}`);
}

const layers = ["countries", "admin1", "admin1_lines", "admin2", "lakes", "rivers", "roads", "places"];
for (const [label, dir, suffix] of [
  ["(a) GeoJSON, gzipped", "geojson", ".json.gz"],
  ["(d) FlatGeobuf", "fgb", ".fgb"],
  ["(d) GeoParquet", "parquet", ".parquet"],
]) {
  console.log(`\n${label}, per layer, MB`);
  console.log(`layer | ${tiers.join(" | ")}`);
  console.log(`---|${tiers.map(() => "---").join("|")}`);
  for (const l of layers) {
    console.log(`${l} | ${tiers.map((t) => mb(size(path.join(out, dir, t, `${l}${suffix}`)))).join(" | ")}`);
  }
}
