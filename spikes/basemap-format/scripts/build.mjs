// Builds the three basemap tiers from the Natural Earth sources in every
// candidate format, with mapshaper, into out/.
//
//   out/topo-raw/<T>.json     unquantized TopoJSON rounded to the tier's grid,
//                             the input of the custom format's converter
//   out/geojson/<T>/<layer>.json(.gz)   candidate (a), the trial's format
//   out/topojson/<T>.json(.gz)          candidate (b), quantized TopoJSON
//   out/fgb/<T>/<layer>.fgb             candidate (d), FlatGeobuf (size only)
//   out/parquet/<T>/<layer>.parquet     candidate (d), GeoParquet (size only)
//
// Candidate (c), the custom binary format, is written from out/topo-raw by the
// Rust converter: see scripts/run-all.sh.
//
// All layers of a tier are imported into one mapshaper dataset
// (combine-files), so every layer shares one arc table and a border that two
// layers share (a country edge and a state edge) is simplified once.
//
// Run from the spike folder after scripts/fetch.sh and npm ci:
//   node scripts/build.mjs [--per-feature]
// --per-feature imports with no-topology instead, for comparison; it writes
// out/per-feature/... and only the GeoJSON and raw TopoJSON outputs.
import { spawnSync } from "node:child_process";
import { mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { gzipSync } from "node:zlib";
import { fileURLToPath } from "node:url";
import path from "node:path";

const spike = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const mapshaper = path.join(spike, "node_modules", ".bin", "mapshaper");
const perFeature = process.argv.includes("--per-feature");
const outRoot = perFeature ? path.join("out", "per-feature") : "out";

// The layers, their Natural Earth file, and the fields each keeps, renamed to
// one lower-case schema: name, code, mz (min_zoom), kind, pop.
export const LAYERS = [
  {
    name: "countries",
    file: "10m_cultural/ne_10m_admin_0_countries.shp",
    each: "name=NAME, code=ADM0_A3, mz=MIN_ZOOM",
    fields: "name,code,mz",
  },
  {
    name: "admin1",
    file: "10m_cultural/ne_10m_admin_1_states_provinces.shp",
    each: "name=name, code=adm1_code, mz=min_zoom",
    fields: "name,code,mz",
  },
  {
    name: "admin1_lines",
    file: "10m_cultural/ne_10m_admin_1_states_provinces_lines.shp",
    each: "mz=MIN_ZOOM",
    fields: "mz",
  },
  {
    name: "admin2",
    file: "10m_cultural/ne_10m_admin_2_counties.shp",
    each: "name=NAME, code=FIPS, mz=MIN_ZOOM",
    fields: "name,code,mz",
  },
  {
    name: "lakes",
    file: "10m_physical/ne_10m_lakes.shp",
    each: "name=name, mz=min_zoom",
    fields: "name,mz",
  },
  {
    name: "rivers",
    file: "10m_physical/ne_10m_rivers_lake_centerlines.shp",
    each: "name=name, mz=min_zoom",
    fields: "name,mz",
  },
  {
    name: "roads",
    file: "10m_cultural/ne_10m_roads.shp",
    each: "kind=type, mz=min_zoom",
    fields: "kind,mz",
  },
  {
    name: "places",
    file: "10m_cultural/ne_10m_populated_places_simple.shp",
    each: "name=name, kind=featurecla, pop=pop_max, mz=min_zoom",
    fields: "name,kind,pop,mz",
  },
];

// Tiers per ADR-0022: they change at zoom 3 and zoom 6. A tier holds every
// feature whose min_zoom is below the tier's upper zoom. Roads are drawn from
// zoom 5, so tier A has none. Counties all have min_zoom 6.5 or more, so
// only tier C has them (FlatGeobuf cannot write an empty layer).
//
// grid is the coordinate step, in degrees, of every candidate: a tenth of the
// tolerance or finer, and 0.0001 (about 11 m) for the unsimplified tier C.
// rawGrid is the step of the raw TopoJSON the custom format is converted
// from; for tier C it is finer, so that the converter can also measure tier C
// at 0.00001 (scripts/run-all.sh, out/layer-sizes.txt).
export const TIERS = [
  { id: "A", zooms: "0 to 3", below: 3, tolerance: 0.044, grid: 0.001, rawGrid: 0.001, skip: ["roads", "admin2"] },
  { id: "B", zooms: "3 to 6", below: 6, tolerance: 0.0055, grid: 0.0001, rawGrid: 0.0001, skip: ["admin2"] },
  { id: "C", zooms: "6 and above", below: null, tolerance: null, grid: 0.0001, rawGrid: 0.00001, skip: [] },
];

function ms(args) {
  const r = spawnSync(mapshaper, args, { cwd: spike, encoding: "utf8", maxBuffer: 1 << 28 });
  if (r.status !== 0) {
    throw new Error(`mapshaper failed (${r.status}):\n${r.stderr}`);
  }
  return r.stdout + r.stderr;
}

function gzipDir(dir) {
  for (const f of readdirSync(dir)) {
    if (f.endsWith(".gz")) continue;
    const p = path.join(dir, f);
    writeFileSync(`${p}.gz`, gzipSync(readFileSync(p), { level: 9 }));
  }
}

function gzipFile(p) {
  writeFileSync(`${p}.gz`, gzipSync(readFileSync(p), { level: 9 }));
}

function buildTier(tier) {
  const layers = LAYERS.filter((l) => !tier.skip.includes(l.name));
  const args = ["-i", ...layers.map((l) => path.join("source", l.file)), "combine-files"];
  if (perFeature) args.push("no-topology");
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
  // Admin-1 lines derived from the admin-1 polygons: edges shared by two
  // states of one country, shown when both states are. They reuse the
  // polygons' arcs, so in a topological format they cost only arc references.
  // Written only to the raw TopoJSON, for the custom format's variants.
  if (!perFeature) {
    args.push(
      "-lines",
      "where=!!(A && B) && A.code.slice(0,3) == B.code.slice(0,3)",
      "each=mz = Math.max(A.mz, B.mz)",
      "+",
      "name=admin1_inner",
      "target=admin1",
    );
  }
  // The candidates carry the Natural Earth layers only, so they compare like
  // with like.
  const ne = `target=${layers.map((l) => l.name).join(",")}`;
  const grid = String(tier.grid);
  const quantization = String(Math.round(360 / tier.grid));
  const raw = path.join(outRoot, "topo-raw");
  const geo = path.join(outRoot, "geojson", tier.id);
  mkdirSync(raw, { recursive: true });
  mkdirSync(geo, { recursive: true });
  args.push(
    "-o", path.join(raw, `${tier.id}.json`), "format=topojson", "no-quantization", `precision=${tier.rawGrid}`, "fix-geometry", "target=*",
    "-o", `${geo}/`, "format=geojson", `precision=${grid}`, "extension=.json", ne,
  );
  if (!perFeature) {
    const topo = path.join(outRoot, "topojson");
    const fgb = path.join(outRoot, "fgb", tier.id);
    const pq = path.join(outRoot, "parquet", tier.id);
    for (const d of [topo, fgb, pq]) mkdirSync(d, { recursive: true });
    args.push(
      "-o", path.join(topo, `${tier.id}.json`), "format=topojson", `quantization=${quantization}`, ne,
      "-o", `${fgb}/`, "format=flatgeobuf", ne,
      "-o", `${pq}/`, "format=geoparquet", ne,
    );
  }
  const t0 = process.hrtime.bigint();
  const log = ms(args);
  const secs = Number(process.hrtime.bigint() - t0) / 1e9;
  for (const line of log.split("\n")) {
    if (/simplify|Repaired|Removed|error|warning/i.test(line)) console.log(`  ${tier.id}: ${line.trim()}`);
  }
  gzipDir(geo);
  if (!perFeature) gzipFile(path.join(outRoot, "topojson", `${tier.id}.json`));
  console.log(`tier ${tier.id}: built in ${secs.toFixed(1)} s`);
}

rmSync(outRoot === "out" ? path.join("out", "geojson") : outRoot, { recursive: true, force: true });
for (const t of TIERS) buildTier(t);
