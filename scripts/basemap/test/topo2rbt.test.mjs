// Tests of the RBT1 converter and the read-back used by the manifest. They
// use the committed tiers without any downloads. Run with `npm test` in scripts/basemap.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

import { manifest, tierEntry } from "../manifest.mjs";
import { read, unzigzag } from "../rbt-read.mjs";
import { Bytes, COLUMN, KIND, columnType, convert, roundHalfAway, valueText, zigzag } from "../topo2rbt.mjs";
import { TIERS } from "../tiers.mjs";

const sample = () => JSON.parse(readFileSync(new URL("./sample.topo.json", import.meta.url), "utf8"));
const hex = (bytes) => Buffer.from(bytes).toString("hex");

// Written by the converter of spike #46 (spikes/basemap-format/reader,
// `basemap-format-spike convert test/sample.topo.json out.rbt 0.0001`, and
// `... 0.001 dots,shapes`), so that this port is held to the same bytes.
const SPIKE_ALL =
  "52425431012d431cebe2361a3f1004646f747304666c61670474727565046b696e640f41646d696e2d30206361706974616c026d7a04" +
  "6e616d65084e657720596f726b045a6fc3ab03706f70056c696e65730673686170657304636f646503414243013705456d7074790403" +
  "d00fd00fe09ab703e0bddb01dfe4ce01f7ba860103cfe80c88dc18a09c010000a09c010300009f9c0100009f9c010200000000030000" +
  "05010003000502060009010201c0b28101f0c59f0102d8995d80fb09f78103c09c03000305002300080981a29511000a010105020201" +
  "010002010102040201000b02040c00050206000901030101020202020102090201010a000e0f0033008301090010190600";
const SPIKE_TWO =
  "5242543101fca9f1d24d62503f0f04646f747304666c61670474727565046b696e640f41646d696e2d30206361706974616c026d7a04" +
  "6e616d65084e657720596f726b045a6fc3ab03706f700673686170657304636f646503414243013705456d7074790303c0fc15a0fe0a" +
  "d00f0000d00f030000cf0f0000cf0f020000000002000005010003000502060009010201a0f80c98fa0f02fca809c07fcb26a0290003" +
  "05002300080981a29511000a02040b000502060009010301010200020201020502010106000d0e003300830109000f190600";

test("writes the spike converter's bytes for every layer", () => {
  const { bytes } = convert(sample(), { grid: 0.0001 });
  assert.equal(hex(bytes), SPIKE_ALL);
});

test("writes the spike converter's bytes for chosen layers in a chosen order", () => {
  const { bytes } = convert(sample(), { grid: 0.001, layers: ["dots", "shapes"] });
  assert.equal(hex(bytes), SPIKE_TWO);
});

test("the same input gives the same bytes", () => {
  const a = convert(sample(), { grid: 0.0001 }).bytes;
  const b = convert(sample(), { grid: 0.0001 }).bytes;
  assert.deepEqual(a, b);
});

test("reads back what it wrote", () => {
  const { bytes, report } = convert(sample(), { grid: 0.0001, layers: ["shapes", "lines", "dots"] });
  const r = read(bytes);
  assert.equal(r.version, 1);
  assert.equal(r.grid, 0.0001);
  assert.equal(r.arcCount, 4);
  assert.equal(r.pointCount, report.pointCount);
  assert.deepEqual(
    r.layers.map((l) => [l.name, l.kind, l.features]),
    [
      ["shapes", KIND.Polygon, 3],
      ["lines", KIND.Line, 2],
      ["dots", KIND.Point, 2],
    ],
  );
  assert.deepEqual(
    r.layers.map((l) => l.bytes),
    report.layers.map((l) => l.bytes),
  );
  const shapes = Object.fromEntries(r.layers[0].columns.map((c) => [c.name, c.values]));
  assert.deepEqual(Object.keys(shapes), ["code", "mz", "name", "pop"]);
  assert.deepEqual(shapes.code, ["ABC", "7", null]);
  assert.deepEqual(shapes.mz, [2.5, null, 6.5]);
  assert.deepEqual(shapes.name, ["Zoë", null, "Empty"]);
  assert.deepEqual(shapes.pop, [12, -3, null]);
  const dots = Object.fromEntries(r.layers[2].columns.map((c) => [c.name, c.values]));
  assert.deepEqual(dots.flag, [null, "true"]);
  assert.deepEqual(dots.pop, [18000000, null]);
  assert.deepEqual(dots.mz, [1.7, null]);
  const lines = r.layers[1].columns;
  assert.deepEqual(lines.map((c) => c.name), ["mz"]);
  assert.deepEqual(lines[0].values, [0, null]);
});

test("an arc reduced to one point by rounding keeps two", () => {
  const { bytes, report } = convert(sample(), { grid: 0.001, layers: ["shapes"] });
  // Arc 2 runs from (0, 0) to (0.00001, 0.00002): one point at 0.001.
  assert.equal(report.arcCount, 3);
  assert.equal(read(bytes).pointCount, 3 + 3 + 2);
});

test("a layer that is not in the file is refused", () => {
  assert.throws(() => convert(sample(), { grid: 0.001, layers: ["roads"] }), /no layer roads/);
});

test("a layer that mixes geometry kinds is refused", () => {
  const t = sample();
  t.objects.lines.geometries.push({ type: "Point", coordinates: [0, 0] });
  assert.throws(() => convert(t, { grid: 0.001, layers: ["lines"] }), /mixes geometry kinds/);
});

test("an arc reference out of range is refused", () => {
  const t = sample();
  t.objects.lines.geometries[0].arcs = [9];
  assert.throws(() => convert(t, { grid: 0.001, layers: ["lines"] }), /out of range/);
});

test("a fractional number in a string column is refused", () => {
  assert.throws(() => valueText(2.5), /non-integer/);
  assert.equal(valueText(7), "7");
  assert.equal(valueText(""), null);
  assert.equal(valueText(null), null);
});

test("column types follow the spike's rules", () => {
  assert.equal(columnType("mz", ["a"]), COLUMN.Tenths);
  assert.equal(columnType("pop", [1, null, -2]), COLUMN.Int);
  assert.equal(columnType("pop", [null, null]), COLUMN.Str);
  assert.equal(columnType("pop", [1, 2.5]), COLUMN.Str);
  assert.equal(columnType("code", [1, "x"]), COLUMN.Str);
});

test("zigzag and LEB128 match the spike's varints", () => {
  for (const [v, z] of [
    [0, 0],
    [-1, 1],
    [1, 2],
    [-64, 127],
    [63, 126],
    [2 ** 40, 2 ** 41],
    [-(2n ** 63n), 2n ** 64n - 1n],
    [2n ** 63n - 1n, 2n ** 64n - 2n],
  ]) {
    assert.equal(BigInt(zigzag(v)), BigInt(z), `zigzag(${v})`);
    assert.equal(BigInt(unzigzag(z)), BigInt(v), `unzigzag(${z})`);
  }
  const b = new Bytes();
  b.u(0);
  b.u(127);
  b.u(128);
  b.u(300);
  b.u(2n ** 64n - 1n);
  assert.equal(hex(b.bytes()), "007f8001ac02ffffffffffffffffff01");
  assert.throws(() => new Bytes().u(-1), /out of range/);
  assert.throws(() => new Bytes().u(2n ** 64n), /out of range/);
});

test("rounding is half away from zero, as Rust's", () => {
  assert.equal(roundHalfAway(2.5), 3);
  assert.equal(roundHalfAway(-2.5), -3);
  assert.equal(roundHalfAway(-2.4), -2);
  assert.equal(roundHalfAway(0.49999999999999994), 0);
  assert.equal(Object.is(roundHalfAway(-0.2), 0), true);
});

test("the reader refuses a damaged file", () => {
  const { bytes } = convert(sample(), { grid: 0.0001 });
  assert.throws(() => read(bytes.subarray(0, bytes.length - 1)), /truncated|bad/);
  const extra = new Uint8Array([...bytes, 0]);
  assert.throws(() => read(extra), /trailing/);
  const magic = Uint8Array.from(bytes);
  magic[0] = 0x58;
  assert.throws(() => read(magic), /not an RBT1/);
  const version = Uint8Array.from(bytes);
  version[4] = 2;
  assert.throws(() => read(version), /version 2/);
});

test("the manifest counts features at or below each zoom of the tier", () => {
  const tier = { ...TIERS[0], grid: 0.0001 };
  const { bytes } = convert(sample(), { grid: 0.0001, layers: ["shapes", "lines", "dots"] });
  const e = tierEntry(tier, bytes);
  assert.equal(e.bytes, bytes.length);
  assert.match(e.sha256, /^[0-9a-f]{64}$/);
  assert.deepEqual(
    e.layers.map((l) => [l.name, l.features, l.features_by_zoom]),
    [
      // mz 2.5, null (0), 6.5
      ["shapes", 3, { 0: 1, 1: 1, 2: 1 }],
      // mz 0.04 (stored in tenths: 0), null (0)
      ["lines", 2, { 0: 2, 1: 2, 2: 2 }],
      // mz 1.7, null (0)
      ["dots", 2, { 0: 1, 1: 1, 2: 2 }],
    ],
  );
  assert.throws(() => tierEntry(TIERS[0], bytes), /grid/);
});

test("the tiers follow ADR-0055", () => {
  assert.deepEqual(
    TIERS.map((t) => [t.id, t.below, t.tolerance, t.grid, t.skip]),
    [
      ["A", 3, 0.044, 0.001, ["roads", "admin2"]],
      ["B", 6, 0.0055, 0.0001, ["admin2"]],
      ["C", null, null, 0.0001, []],
    ],
  );
});

test("the polygon check counts shared arcs once and leaves other layers out", () => {
  const tier = TIERS[0];
  const topo = {
    arcs: [
      [[0, 0], [2, 2], [0, 2]],
      [[0, 0], [2, 0], [0, 2]],
      [[1, -1], [3, -1], [3, 3], [1, 3], [1, -1]],
      [[-1, 0.5], [4, 0.5]],
    ],
    objects: {
      // One bow tie, also referenced backwards.
      countries: { geometries: [{ type: "Polygon", arcs: [[0, -2]] }, { type: "Polygon", arcs: [[1, -1]] }] },
      lakes: { geometries: [{ type: "Polygon", arcs: [[2]] }] },
      rivers: { geometries: [{ type: "LineString", arcs: [3] }] },
    },
  };
  const { bytes } = convert(topo, { grid: tier.grid });
  const [polygons, , lines] = read(bytes).layers;
  assert.deepEqual([...polygons.ringsByArc.values()], [[0, 1], [0, 1]]);
  assert.equal(lines.ringsByArc.size, 0);
  const [countries, lakes, rivers] = tierEntry(tier, bytes).layers;
  assert.equal(countries.intersections, 1);
  assert.deepEqual(countries.intersection_locations, ["self-crossing 1.000000, 1.000000"]);
  assert.equal(lakes.intersections, 0);
  assert.deepEqual(lakes.intersection_locations, []);
  assert.equal(rivers.intersections, undefined);
});

test("the manifest distinguishes a touch on the final grid from crossings between rings", () => {
  const tier = TIERS[0];
  const topo = {
    arcs: [
      // Rounding to tier A's grid puts the vertex at (1, 0) on the bottom edge.
      [[0, 0], [2, 0], [2, 2], [1, 0.0001], [0, 2], [0, 0]],
      [[4, 0], [6, 0], [6, 2], [4, 2], [4, 0]],
      [[5, 1], [7, 1], [7, 3], [5, 3], [5, 1]],
    ],
    objects: { admin1: { geometries: [{ type: "MultiPolygon", arcs: [[[0]], [[1]], [[2]]] }] } },
  };
  const { bytes } = convert(topo, { grid: tier.grid });
  const [layer] = tierEntry(tier, bytes).layers;
  assert.equal(layer.intersections, 3);
  assert.deepEqual(layer.intersection_locations.sort(), [
    "crossing between rings 5.000000, 2.000000",
    "crossing between rings 6.000000, 1.000000",
    "self-touch 1.000000, 0.000000",
  ]);
});

test("a polygon layer above its tier's intersection limit stops the build", () => {
  const topo = {
    arcs: [[[0, 0], [2, 2], [0, 2], [2, 0], [0, 0]]],
    objects: { lakes: { geometries: [{ type: "Polygon", arcs: [[0]] }] } },
  };
  const tier = TIERS[0];
  const { bytes } = convert(topo, { grid: tier.grid });
  assert.throws(() => tierEntry(tier, bytes), /tier A lakes: intersection count 1 exceeds limit 0/);
});

test("the shipped tiers reproduce the manifest including the remaining intersections", () => {
  const dir = new URL("../../../assets/basemap/", import.meta.url);
  const recorded = JSON.parse(readFileSync(new URL("manifest.json", dir), "utf8"));
  assert.deepEqual(manifest(fileURLToPath(dir)), recorded);
});
