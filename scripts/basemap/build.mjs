// Builds the TopoJSON of each basemap tier from the Natural Earth sources with
// mapshaper (ADR-0055), into scripts/basemap/out/<tier>.json. topo2rbt.mjs
// then writes the shipped RBT1 files from them.
//
// Per tier:
// - every layer of the tier is imported into one mapshaper dataset
//   (`-i combine-files`), so that all layers share one table of arcs and a
//   border two features or two layers share is simplified once;
// - each layer keeps only name, code, kind, pop and mz (tiers.mjs);
// - features with mz at or above the tier's upper zoom are dropped;
// - tiers A and B are simplified with Douglas-Peucker in degrees,
//   `keep-shapes`; tier C is not simplified;
// - coordinates are rounded to the tier's grid, and written unquantized.
//
// Run from anywhere, after fetch.sh --verify and `npm ci --ignore-scripts`:
//   node scripts/basemap/build.mjs
// mapshaper's notes on intersections it could not repair after simplifying
// are printed and written to out/<tier>.log.
import { spawnSync } from "node:child_process";
import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import path from "node:path";

import { TIERS, layersOf } from "./tiers.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, "..", "..");
const source = path.join(root, "assets", "basemap", "source");
const out = path.join(here, "out");
const mapshaper = path.join(here, "node_modules", "mapshaper", "bin", "mapshaper");

function run(args) {
  const r = spawnSync(process.execPath, [mapshaper, ...args], {
    cwd: here,
    encoding: "utf8",
    maxBuffer: 1 << 28,
  });
  if (r.status !== 0) {
    throw new Error(`mapshaper failed (${r.status}):\n${r.stderr}`);
  }
  return r.stdout + r.stderr;
}

export function argsFor(tier, sourceDir, outFile) {
  const layers = layersOf(tier);
  const args = ["-i", ...layers.map((l) => path.join(sourceDir, l.file)), "combine-files"];
  args.push("-rename-layers", layers.map((l) => l.name).join(","));
  for (const l of layers) {
    args.push("-each", l.each, `target=${l.name}`);
    args.push("-filter-fields", l.fields, `target=${l.name}`);
    if (tier.below !== null) {
      args.push("-filter", `mz < ${tier.below}`, `target=${l.name}`);
    }
  }
  if (tier.tolerance !== null) {
    args.push("-simplify", "dp", "planar", `interval=${tier.tolerance}`, "keep-shapes", "target=*");
  }
  args.push(
    "-o",
    outFile,
    "format=topojson",
    "no-quantization",
    `precision=${tier.grid}`,
    "fix-geometry",
    "target=*",
  );
  return args;
}

function main() {
  rmSync(out, { recursive: true, force: true });
  mkdirSync(out, { recursive: true });
  for (const tier of TIERS) {
    const t0 = process.hrtime.bigint();
    const log = run(argsFor(tier, source, path.join(out, `${tier.id}.json`)));
    const secs = Number(process.hrtime.bigint() - t0) / 1e9;
    writeFileSync(path.join(out, `${tier.id}.log`), log);
    for (const line of log.split("\n")) {
      if (/intersection|Repaired|Removed|error|warning/i.test(line)) {
        console.log(`  tier ${tier.id}: ${line.trim()}`);
      }
    }
    console.log(`build: tier ${tier.id} in ${secs.toFixed(1)} s`);
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main();
}
