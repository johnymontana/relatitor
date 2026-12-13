// Measures the slivers that simplification opens between admin-0 neighbours,
// at the tier A tolerance, with and without a topology step.
//
// Metric, for each variant of the countries layer:
//   overlap = sum of the countries' areas - area of their union
//   gaps    = area of the union with gaps narrower than GAP_WIDTH filled
//             - area of the union without gap filling
// Areas are mapshaper's spherical areas in square metres, printed in km².
// The full-detail layer is the baseline: its "gaps" are real narrow water
// (straits, rivers between countries), so what matters is the excess over it.
//
// Run from the spike folder after scripts/fetch.sh: node scripts/gaps.mjs
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import path from "node:path";

const spike = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const mapshaper = path.join(spike, "node_modules", ".bin", "mapshaper");
const countries = path.join("source", "10m_cultural", "ne_10m_admin_0_countries.shp");
const TOLERANCE = "0.044"; // degrees, tier A (ADR-0022)
const GAP_WIDTH = "20km";

function run(label, importFlags, simplify) {
  const args = ["-i", countries, ...importFlags, "name=c"];
  if (simplify) {
    args.push("-simplify", "dp", "planar", `interval=${TOLERANCE}`, "keep-shapes");
  }
  args.push(
    "-each", "a=this.area", "-calc", "sum(a)",
    "-dissolve", "allow-overlaps", "+", "name=u", "target=c",
    "-each", "a=this.area", "target=u", "-calc", "sum(a)", "target=u",
    "-dissolve", `gap-width=${GAP_WIDTH}`, "+", "name=g", "target=c",
    "-each", "a=this.area", "target=g", "-calc", "sum(a)", "target=g",
  );
  // mapshaper writes its messages to stderr.
  const r = spawnSync(mapshaper, args, { cwd: spike, encoding: "utf8" });
  if (r.status !== 0) throw new Error(`${label}: mapshaper failed:\n${r.stderr}`);
  return parse(label, r.stdout + r.stderr);
}

function parse(label, out) {
  const sums = [...out.matchAll(/sum\(a\):\s+([0-9.e+]+)/g)].map((m) => Number(m[1]));
  const slivers = out.match(/Removed ([0-9,]+) of ([0-9,]+) slivers/);
  if (sums.length !== 3) throw new Error(`${label}: unexpected mapshaper output:\n${out}`);
  const [total, union, filled] = sums;
  return {
    label,
    overlapKm2: (total - union) / 1e6,
    gapKm2: (filled - union) / 1e6,
    sliversFilled: slivers ? Number(slivers[1].replace(/,/g, "")) : 0,
  };
}

const rows = [
  run("full detail (baseline)", [], false),
  run("tier A, topology (shared borders once)", [], true),
  run("tier A, per feature (no-topology)", ["no-topology"], true),
];
const base = rows[0];
console.log(`gap width ${GAP_WIDTH}, tolerance ${TOLERANCE} degrees, Douglas-Peucker planar`);
console.log("variant | overlap km² | narrow gaps km² | gaps over baseline km² | slivers filled");
for (const r of rows) {
  console.log(
    `${r.label} | ${r.overlapKm2.toFixed(1)} | ${r.gapKm2.toFixed(1)} | ${(r.gapKm2 - base.gapKm2).toFixed(1)} | ${r.sliversFilled}`,
  );
}
