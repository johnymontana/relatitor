// Converts mapshaper's TopoJSON into an RBT1 file, version 1 (ADR-0055).
//
// A port of the converter of spike #46 (spikes/basemap-format/reader/src/
// write.rs and topojson.rs) that writes the same bytes for the same input.
// The layout, as the spike's reader (rbt.rs) documents it:
//
//   magic "RBT1", version u8 (1)
//   grid  f64 little-endian: the coordinate step in degrees; a coordinate is
//         (lon + 180) / grid and (lat + 90) / grid, rounded to an integer
//   strings: count, then each as byte length and UTF-8 bytes
//   arcs: count, then each as a point count and that many (dx, dy) pairs;
//         deltas run on from the previous point, across arcs
//   layers: count, then each:
//     name (string index), kind u8 (0 point, 1 line, 2 polygon)
//     columns: count, then each as name (string index) and type u8
//              (0 string, 1 integer, 2 tenths)
//     features: count, then each feature's geometry:
//       point:   count, then (dx, dy) pairs running on through the layer
//       line:    part count; each part: arc count, then arc references
//       polygon: polygon count; each: ring count; each ring: arc count, refs
//       An arc reference r means arc r forwards, or arc !r (that is -r - 1)
//       backwards; each is stored as the difference from the layer's
//       previous reference.
//     then each column's value for every feature: 0 is null; otherwise a
//     string index + 1, zigzag(integer) + 1, or zigzag(round(value * 10)) + 1
//
// All numbers are LEB128 varints; signed ones are zigzag encoded. Integers
// that can pass 2^53 go through BigInt.
//
// Order is fixed so that the output is deterministic: layers in the order
// asked for (or in byte order of name); arcs numbered in the order the layers first use them; strings in
// the order first met (each layer's name, then its column names in byte order,
// each followed by that column's string values in feature order); columns in
// byte order of their names.
//
//   node scripts/basemap/topo2rbt.mjs <topo.json> <out.rbt> <grid> [layers]
// layers is a comma-separated list; layers the file does not have are skipped.
import { readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import path from "node:path";

export const MAGIC = "RBT1";
export const VERSION = 1;
export const COLUMN = { Str: 0, Int: 1, Tenths: 2 };
export const KIND = { Point: 0, Line: 1, Polygon: 2 };

/** A growable byte buffer with the varint writers. */
export class Bytes {
  constructor() {
    this.buf = new Uint8Array(1 << 16);
    this.len = 0;
  }

  reserve(n) {
    if (this.len + n <= this.buf.length) return;
    let size = this.buf.length * 2;
    while (size < this.len + n) size *= 2;
    const next = new Uint8Array(size);
    next.set(this.buf.subarray(0, this.len));
    this.buf = next;
  }

  byte(b) {
    this.reserve(1);
    this.buf[this.len++] = b;
  }

  raw(bytes) {
    this.reserve(bytes.length);
    this.buf.set(bytes, this.len);
    this.len += bytes.length;
  }

  /** An unsigned LEB128 varint: a non-negative safe integer or a BigInt below 2^64. */
  u(v) {
    if (typeof v === "number" && Number.isSafeInteger(v) && v >= 0 && v < 0x80000000) {
      this.reserve(5);
      while (v >= 0x80) {
        this.buf[this.len++] = (v & 0x7f) | 0x80;
        v >>>= 7;
      }
      this.buf[this.len++] = v;
      return;
    }
    let b = BigInt.asUintN(64, BigInt(v));
    if (BigInt(v) < 0n || BigInt(v) !== b) throw new Error(`varint out of range: ${v}`);
    this.reserve(10);
    while (b >= 0x80n) {
      this.buf[this.len++] = Number(b & 0x7fn) | 0x80;
      b >>= 7n;
    }
    this.buf[this.len++] = Number(b);
  }

  /** A signed integer, zigzag encoded. */
  i(v) {
    this.u(zigzag(v));
  }

  bytes() {
    return this.buf.slice(0, this.len);
  }
}

/** Zigzag of a signed 64-bit integer, so that small negatives stay short. */
export function zigzag(v) {
  if (typeof v === "number" && Number.isSafeInteger(v) && Math.abs(v) < 0x40000000) {
    return v >= 0 ? v * 2 : -v * 2 - 1;
  }
  const b = BigInt.asIntN(64, BigInt(v));
  return b >= 0n ? b << 1n : (-b << 1n) - 1n;
}

/** Rounds half away from zero, as Rust's f64::round does. */
export function roundHalfAway(x) {
  const t = Math.trunc(x);
  const f = x - t;
  if (f >= 0.5) return t + 1;
  if (f <= -0.5) return t - 1;
  return t === 0 ? 0 : t;
}

/** Rust's `f as i64` for the finite values a TopoJSON file holds. */
function toI64(f) {
  const t = Math.trunc(f);
  return Number.isSafeInteger(t) ? t : BigInt(t);
}

const isNull = (v) => v === null || v === undefined;
const asNumber = (v) => (typeof v === "number" ? v : null);

/** A value's text in a string column; null and the empty string are null. */
export function valueText(v) {
  if (isNull(v)) return null;
  if (typeof v === "string") return v === "" ? null : v;
  if (typeof v === "number") {
    // serde_json prints a number written as an integer as its digits. Any
    // other number is refused rather than risk printing it unlike ryu.
    if (Number.isInteger(v) && Math.abs(v) <= Number.MAX_SAFE_INTEGER) return String(v);
    throw new Error(`a non-integer number in a string column is not supported: ${v}`);
  }
  if (typeof v === "boolean") return String(v);
  throw new Error(`unsupported value in a string column: ${JSON.stringify(v)}`);
}

export function columnType(name, values) {
  if (name === "mz") return COLUMN.Tenths;
  const allInt = values.every((v) => isNull(v) || (asNumber(v) !== null && v % 1 === 0));
  const any = values.some((v) => !isNull(v));
  return any && allInt ? COLUMN.Int : COLUMN.Str;
}

function xy(v) {
  if (!Array.isArray(v)) throw new Error("position is not an array");
  const [a, b] = v;
  if (typeof a !== "number" || typeof b !== "number") throw new Error("position is not two numbers");
  return [a, b];
}

function transformOf(topo) {
  const t = topo.transform;
  if (isNull(t)) return null;
  return { scale: xy(t.scale), translate: xy(t.translate) };
}

/** Every arc in absolute coordinates (degrees). */
function arcsOf(topo, tf) {
  if (!Array.isArray(topo.arcs)) throw new Error("no arcs");
  return topo.arcs.map((arc) => {
    if (!Array.isArray(arc)) throw new Error("arc is not an array");
    let x = 0;
    let y = 0;
    return arc.map((p) => {
      const [a, b] = xy(p);
      if (tf === null) return [a, b];
      // Quantized arcs are delta encoded.
      x += a;
      y += b;
      return [x * tf.scale[0] + tf.translate[0], y * tf.scale[1] + tf.translate[1]];
    });
  });
}

function point(tf, v) {
  const [a, b] = xy(v);
  if (tf === null) return [a, b];
  return [a * tf.scale[0] + tf.translate[0], b * tf.scale[1] + tf.translate[1]];
}

function arcRefs(v) {
  if (!Array.isArray(v)) throw new Error("arc list is not an array");
  return v.map((r) => {
    if (!Number.isSafeInteger(r)) throw new Error("arc reference is not an integer");
    return r;
  });
}

function refLists(v) {
  if (!Array.isArray(v)) throw new Error("bad arcs");
  return v.map(arcRefs);
}

function kindOf(type) {
  switch (type) {
    case "Point":
    case "MultiPoint":
      return KIND.Point;
    case "LineString":
    case "MultiLineString":
      return KIND.Line;
    case "Polygon":
    case "MultiPolygon":
      return KIND.Polygon;
    default:
      return null;
  }
}

function geometry(tf, g) {
  const type = typeof g.type === "string" ? g.type : "";
  switch (type) {
    case "Point":
      return { points: [point(tf, g.coordinates)] };
    case "MultiPoint":
      if (!Array.isArray(g.coordinates)) throw new Error("bad MultiPoint");
      return { points: g.coordinates.map((p) => point(tf, p)) };
    case "LineString":
      return { lines: [arcRefs(g.arcs)] };
    case "MultiLineString":
      return { lines: refLists(g.arcs) };
    case "Polygon":
      return { polygons: [refLists(g.arcs)] };
    case "MultiPolygon":
      if (!Array.isArray(g.arcs)) throw new Error("bad MultiPolygon");
      return { polygons: g.arcs.map(refLists) };
    default:
      return {};
  }
}

const byteOrder = (a, b) => Buffer.compare(Buffer.from(a, "utf8"), Buffer.from(b, "utf8"));

function quantize(p, grid) {
  return [roundHalfAway((p[0] + 180) / grid), roundHalfAway((p[1] + 90) / grid)];
}

/**
 * Converts a parsed TopoJSON document. `layers` is the list of layers to
 * write, in order; every layer of the file, in byte order of name, when
 * omitted.
 * Returns the bytes and a report of where they went.
 */
export function convert(topo, { grid, layers }) {
  if (typeof grid !== "number" || !(grid > 0)) throw new Error("grid must be a positive number");
  const tf = transformOf(topo);
  const arcs = arcsOf(topo, tf);
  const objects = topo.objects;
  if (objects === null || typeof objects !== "object") throw new Error("no objects");
  // With no list, every layer in byte order of its name, as the spike's
  // converter takes them from serde_json's sorted map.
  const names = layers ?? Object.keys(objects).sort(byteOrder);

  // Geometry of each layer, and the arcs they use, numbered in the order
  // first used so that references stay close together.
  const remap = new Map();
  const order = [];
  const useArc = (r) => {
    const old = r >= 0 ? r : -r - 1;
    let n = remap.get(old);
    if (n === undefined) {
      if (old >= arcs.length) throw new Error(`arc reference ${r} is out of range`);
      n = order.length;
      order.push(old);
      remap.set(old, n);
    }
    return r >= 0 ? n : -n - 1;
  };
  const parsed = [];
  for (const lname of names) {
    const obj = Object.hasOwn(objects, lname) ? objects[lname] : undefined;
    if (obj === undefined) throw new Error(`no layer ${lname}`);
    if (!Array.isArray(obj.geometries)) throw new Error("layer has no geometries");
    let kind = null;
    const geoms = [];
    const props = [];
    for (const g of obj.geometries) {
      kind ??= kindOf(typeof g.type === "string" ? g.type : "");
      const geom = geometry(tf, g);
      if (geom.lines) geom.lines = geom.lines.map((part) => part.map(useArc));
      if (geom.polygons) geom.polygons = geom.polygons.map((rings) => rings.map((ring) => ring.map(useArc)));
      geoms.push(geom);
      props.push(g.properties);
    }
    parsed.push({ name: lname, kind: kind ?? KIND.Polygon, geoms, props });
  }

  const out = new Bytes();
  const report = { headerAndStrings: 0, arcs: 0, arcCount: 0, pointCount: 0, layers: [], total: 0 };
  out.raw(Buffer.from(MAGIC, "ascii"));
  out.byte(VERSION);
  const g = Buffer.alloc(8);
  g.writeDoubleLE(grid);
  out.raw(g);

  // Strings: layer names, column names, string values.
  const list = [];
  const index = new Map();
  const id = (s) => {
    let i = index.get(s);
    if (i === undefined) {
      i = list.length;
      list.push(s);
      index.set(s, i);
    }
    return i;
  };
  const isObject = (p) => p !== null && typeof p === "object" && !Array.isArray(p);
  for (const layer of parsed) {
    id(layer.name);
    const keys = new Set();
    for (const p of layer.props) {
      if (isObject(p)) for (const k of Object.keys(p)) keys.add(k);
    }
    layer.columns = [];
    for (const k of [...keys].sort(byteOrder)) {
      const vals = layer.props.map((p) => (isObject(p) && Object.hasOwn(p, k) ? p[k] : null));
      const ty = columnType(k, vals);
      id(k);
      if (ty === COLUMN.Str) {
        for (const v of vals) {
          const s = valueText(v);
          if (s !== null) id(s);
        }
      }
      layer.columns.push({ name: k, ty, vals });
    }
  }
  out.u(list.length);
  for (const s of list) {
    const b = Buffer.from(s, "utf8");
    out.u(b.length);
    out.raw(b);
  }
  report.headerAndStrings = out.len;

  // Arcs, quantized, with repeated points dropped.
  let start = out.len;
  out.u(order.length);
  let px = 0;
  let py = 0;
  for (const old of order) {
    const q = [];
    for (const p of arcs[old]) {
      const [x, y] = quantize(p, grid);
      const last = q[q.length - 1];
      if (last === undefined || last[0] !== x || last[1] !== y) q.push([x, y]);
    }
    if (q.length === 1) q.push(q[0]);
    out.u(q.length);
    for (const [x, y] of q) {
      out.i(x - px);
      out.i(y - py);
      px = x;
      py = y;
    }
    report.pointCount += q.length;
  }
  report.arcCount = order.length;
  report.arcs = out.len - start;

  // Layers.
  out.u(parsed.length);
  for (const layer of parsed) {
    start = out.len;
    out.u(id(layer.name));
    out.byte(layer.kind);
    out.u(layer.columns.length);
    for (const c of layer.columns) {
      out.u(id(c.name));
      out.byte(c.ty);
    }
    out.u(layer.geoms.length);
    let prev = 0;
    let lx = 0;
    let ly = 0;
    const putRefs = (refs) => {
      out.u(refs.length);
      for (const r of refs) {
        out.i(r - prev);
        prev = r;
      }
    };
    for (const geom of layer.geoms) {
      if (layer.kind === KIND.Point && geom.points) {
        out.u(geom.points.length);
        for (const p of geom.points) {
          const [x, y] = quantize(p, grid);
          out.i(x - lx);
          out.i(y - ly);
          lx = x;
          ly = y;
        }
      } else if (layer.kind === KIND.Line && geom.lines) {
        out.u(geom.lines.length);
        for (const part of geom.lines) putRefs(part);
      } else if (layer.kind === KIND.Polygon && geom.polygons) {
        out.u(geom.polygons.length);
        for (const rings of geom.polygons) {
          out.u(rings.length);
          for (const ring of rings) putRefs(ring);
        }
      } else if (!geom.points && !geom.lines && !geom.polygons) {
        out.u(0);
      } else {
        throw new Error(`layer ${layer.name} mixes geometry kinds`);
      }
    }
    for (const c of layer.columns) {
      for (const v of c.vals) {
        let raw = 0;
        if (c.ty === COLUMN.Str) {
          const s = valueText(v);
          raw = s === null ? 0 : id(s) + 1;
        } else {
          const f = asNumber(v);
          if (f !== null) {
            const n = c.ty === COLUMN.Int ? toI64(f) : roundHalfAway(f * 10);
            const z = zigzag(n);
            raw = typeof z === "bigint" ? z + 1n : z + 1;
          }
        }
        out.u(raw);
      }
    }
    report.layers.push({ name: layer.name, features: layer.geoms.length, bytes: out.len - start });
  }
  report.total = out.len;
  return { bytes: out.bytes(), report };
}

function main(argv) {
  if (argv.length < 3 || argv.length > 4) {
    console.error("usage: topo2rbt.mjs <topo.json> <out.rbt> <grid> [layers]");
    process.exit(2);
  }
  const [input, output, gridText, layerText] = argv;
  const topo = JSON.parse(readFileSync(input, "utf8"));
  const grid = Number(gridText);
  let layers;
  if (layerText !== undefined) {
    // Skip layers this tier does not have (roads in A, counties in A and B).
    layers = layerText.split(",").filter((l) => l !== "" && Object.hasOwn(topo.objects ?? {}, l));
  }
  const { bytes, report } = convert(topo, { grid, layers });
  writeFileSync(output, bytes);
  console.log(
    `${output}: ${report.total} bytes; strings ${report.headerAndStrings}, arcs ${report.arcs} ` +
      `(${report.arcCount} arcs, ${report.pointCount} points)`,
  );
  for (const l of report.layers) {
    console.log(`  ${l.name}: ${l.features} features, ${l.bytes} bytes of references and attributes`);
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main(process.argv.slice(2));
}
