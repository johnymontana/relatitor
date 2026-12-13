// Writes each tier's RBT1 file from its TopoJSON in scripts/basemap/out/,
// with the grid and layer order of tiers.mjs.
//
//   node scripts/basemap/convert.mjs [DIR]      DIR defaults to assets/basemap
import { readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import path from "node:path";

import { convert } from "./topo2rbt.mjs";
import { TIERS, layersOf } from "./tiers.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, "..", "..");
const dir = path.resolve(process.argv[2] ?? path.join(root, "assets", "basemap"));

for (const tier of TIERS) {
  const topo = JSON.parse(readFileSync(path.join(here, "out", `${tier.id}.json`), "utf8"));
  const layers = layersOf(tier).map((l) => l.name);
  const { bytes, report } = convert(topo, { grid: tier.grid, layers });
  writeFileSync(path.join(dir, tier.file), bytes);
  console.log(
    `convert: ${tier.file} ${report.total} bytes; strings ${report.headerAndStrings}, ` +
      `arcs ${report.arcs} (${report.arcCount} arcs, ${report.pointCount} points)`,
  );
  for (const l of report.layers) {
    console.log(`  ${l.name}: ${l.features} features, ${l.bytes} bytes of references and attributes`);
  }
}
