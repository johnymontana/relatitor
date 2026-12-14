// Writes manifest.json beside the tier files: the source, the mapshaper
// version, and per tier its file, bytes, SHA-256, grid, tolerance, arcs and
// points, and per layer the feature count, the bytes of the layer's own
// section (its arc references, points and attributes; the arcs it shares
// with other layers are counted once, in the tier), and the count at each
// integer zoom the tier serves (features whose min_zoom is at or below that
// zoom; a missing min_zoom counts as 0). Polygon layers also list unresolved
// intersections. Everything is read back from the tier files themselves.
//
//   node scripts/basemap/manifest.mjs [DIR]      DIR defaults to assets/basemap
//
// The output has no timestamp or path, so the same tiers give the same bytes.
import { createHash } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import path from "node:path";
import mapshaper from "mapshaper";

import { read } from "./rbt-read.mjs";
import { KIND } from "./topo2rbt.mjs";
import { SOURCE_REPOSITORY, SOURCE_TAG, TIERS } from "./tiers.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, "..", "..");

export function mapshaperVersion() {
  const pkg = JSON.parse(readFileSync(path.join(here, "node_modules", "mapshaper", "package.json"), "utf8"));
  return pkg.version;
}

// Maximum unresolved intersections in each shipped polygon layer (#356).
// Keep the limits independent of the generated manifest. See docs/design/basemap.md.
const MAX_INTERSECTIONS = {
  A: { countries: 19, admin1: 10, lakes: 0 },
  B: { countries: 5, admin1: 2, lakes: 6 },
  C: { countries: 12, admin1: 16, admin2: 3, lakes: 14 },
};

function polygonIntersections(tier, layer, arcs, limit) {
  const { name, kind, ringsByArc } = layer;
  if (kind !== KIND.Polygon) throw new Error(`tier ${tier.id}: expected polygons in ${name}`);
  // Use the simplifier's own test on the final grid, once per shared arc.
  // Filtering here keeps both segments in this layer, including for T touches.
  const { findSegmentIntersections, findArcIdFromVertexId } = mapshaper.internal;
  const hits = findSegmentIntersections(arcs, { arcFilter: (id) => ringsByArc.has(id) });
  if (hits.length > limit) {
    throw new Error(`tier ${tier.id} ${name}: intersection count ${hits.length} exceeds limit ${limit}`);
  }
  const starts = arcs.getVertexData().ii;
  const rings = (segment) => ringsByArc.get(findArcIdFromVertexId(segment[0], starts));
  return hits.map(({ x, y, a, b }) => {
    const self = rings(a).some((ring) => rings(b).includes(ring));
    // mapshaper repeats the vertex index when the hit is at a segment end.
    const touch = a[0] === a[1] || b[0] === b[1];
    const type = touch ? "touch" : "crossing";
    const description = self ? `self-${type}` : `${type} between rings`;
    return `${description} ${(x * tier.grid - 180).toFixed(6)}, ${(y * tier.grid - 90).toFixed(6)}`;
  });
}

/** The manifest entry of one tier, from its bytes. */
export function tierEntry(tier, bytes) {
  const decoded = read(bytes);
  if (decoded.grid !== tier.grid) {
    throw new Error(`tier ${tier.id}: grid ${decoded.grid}, expected ${tier.grid}`);
  }
  const arcs = new mapshaper.internal.ArcCollection(decoded.lengths, decoded.xs, decoded.ys);
  const layers = decoded.layers.map((l) => {
    const mz = l.columns.find((c) => c.name === "mz");
    const zooms = mz ? mz.values.map((v) => v ?? 0) : new Array(l.features).fill(0);
    const byZoom = {};
    for (const z of tier.zooms) byZoom[String(z)] = zooms.filter((m) => m <= z).length;
    const entry = { name: l.name, features: l.features, bytes: l.bytes, features_by_zoom: byZoom };
    const limit = MAX_INTERSECTIONS[tier.id][l.name];
    if (limit !== undefined) {
      const locations = polygonIntersections(tier, l, arcs, limit);
      entry.intersections = locations.length;
      entry.intersection_locations = locations;
    }
    return entry;
  });
  return {
    tier: tier.id,
    file: tier.file,
    bytes: bytes.length,
    sha256: createHash("sha256").update(bytes).digest("hex"),
    from_zoom: tier.zooms[0],
    below_zoom: tier.below,
    grid_degrees: tier.grid,
    tolerance_degrees: tier.tolerance,
    arcs: decoded.arcCount,
    points: decoded.pointCount,
    layers,
  };
}

export function manifest(dir, version = mapshaperVersion()) {
  const tiers = TIERS.map((t) => tierEntry(t, readFileSync(path.join(dir, t.file))));
  return {
    format: "RBT1",
    format_version: 1,
    source: {
      name: "Natural Earth",
      scale: "1:10m",
      repository: SOURCE_REPOSITORY,
      tag: SOURCE_TAG,
      licence: "Public domain",
      credit: "Made with Natural Earth",
    },
    mapshaper: version,
    total_bytes: tiers.reduce((n, t) => n + t.bytes, 0),
    tiers,
  };
}

function main() {
  const dir = path.resolve(process.argv[2] ?? path.join(root, "assets", "basemap"));
  const m = manifest(dir);
  writeFileSync(path.join(dir, "manifest.json"), `${JSON.stringify(m, null, 2)}\n`);
  for (const t of m.tiers) {
    console.log(`manifest: ${t.file} ${t.bytes} bytes, ${t.arcs} arcs, ${t.points} points`);
    for (const l of t.layers) {
      const z = Object.entries(l.features_by_zoom)
        .map(([k, v]) => `z${k} ${v}`)
        .join(", ");
      const checks = l.intersections === undefined ? "" : `, ${l.intersections} intersections`;
      console.log(`  ${l.name}: ${l.features} features${checks}; ${z}`);
    }
  }
  console.log(`manifest: total ${m.total_bytes} bytes`);
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main();
}
