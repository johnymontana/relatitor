// Reads an RBT1 file (layout in topo2rbt.mjs) far enough to count what it
// holds: strings, arcs, points, and each layer's features and column values.
// The manifest is written from what this reads back, not from the TopoJSON,
// so it describes the shipped bytes. Not the app's reader, which is Rust in
// the core (#357).
import { COLUMN, KIND, MAGIC } from "./topo2rbt.mjs";

class Cursor {
  constructor(bytes) {
    this.b = bytes;
    this.pos = 0;
  }

  byte() {
    if (this.pos >= this.b.length) throw new Error("truncated");
    return this.b[this.pos++];
  }

  take(n) {
    if (n > this.b.length - this.pos) throw new Error("truncated");
    const s = this.b.subarray(this.pos, this.pos + n);
    this.pos += n;
    return s;
  }

  /** An unsigned varint, as a Number when safe and a BigInt otherwise. */
  u() {
    // Fast path: up to four bytes fit a Number exactly.
    let small = 0;
    for (let k = 0; k < 4; k++) {
      const b = this.byte();
      small += (b & 0x7f) * 2 ** (7 * k);
      if ((b & 0x80) === 0) return small;
    }
    this.pos -= 4;
    let v = 0n;
    let shift = 0n;
    for (;;) {
      const b = this.byte();
      if (shift >= 64n) throw new Error("varint too long");
      v |= BigInt(b & 0x7f) << shift;
      if ((b & 0x80) === 0) break;
      shift += 7n;
    }
    return v <= BigInt(Number.MAX_SAFE_INTEGER) ? Number(v) : v;
  }

  /** A count that must fit in what is left. */
  count() {
    const n = this.u();
    if (typeof n !== "number" || n > this.b.length - this.pos) throw new Error("bad count");
    return n;
  }

  i() {
    return unzigzag(this.u());
  }
}

export function unzigzag(u) {
  const b = BigInt(u);
  const v = (b >> 1n) ^ -(b & 1n);
  return v >= BigInt(Number.MIN_SAFE_INTEGER) && v <= BigInt(Number.MAX_SAFE_INTEGER) ? Number(v) : v;
}

/** Decodes a stored column value: null, a string, an integer or a number. */
function value(ty, raw, strings) {
  if (raw === 0) return null;
  const n = typeof raw === "bigint" ? raw - 1n : raw - 1;
  if (ty === COLUMN.Str) {
    const s = strings[Number(n)];
    if (s === undefined) throw new Error("bad string index");
    return s;
  }
  const v = unzigzag(n);
  return ty === COLUMN.Tenths ? Number(v) / 10 : v;
}

export function read(bytes) {
  const c = new Cursor(bytes);
  if (Buffer.from(c.take(4)).toString("ascii") !== MAGIC) throw new Error("not an RBT1 file");
  const version = c.byte();
  if (version !== 1) throw new Error(`unknown version ${version}`);
  const grid = Buffer.from(c.take(8)).readDoubleLE(0);
  const strings = [];
  const decoder = new TextDecoder("utf-8", { fatal: true });
  for (let n = c.count(); n > 0; n--) strings.push(decoder.decode(c.take(c.count())));
  const arcCount = c.count();
  // Keep the integer grid for intersection checks. Deltas run across arcs.
  const lengths = [];
  const xs = [];
  const ys = [];
  let x = 0;
  let y = 0;
  for (let a = 0; a < arcCount; a++) {
    const n = c.count();
    lengths.push(n);
    for (let k = 0; k < n; k++) {
      x += c.i();
      y += c.i();
      xs.push(x);
      ys.push(y);
    }
  }
  const str = (i) => {
    if (strings[i] === undefined) throw new Error("bad string index");
    return strings[i];
  };
  const layers = [];
  for (let n = c.count(); n > 0; n--) {
    const start = c.pos;
    const name = str(c.u());
    const kind = c.byte();
    if (kind > KIND.Polygon) throw new Error("bad layer kind");
    const columns = [];
    for (let k = c.count(); k > 0; k--) {
      const cname = str(c.u());
      const ty = c.byte();
      if (ty > 2) throw new Error("bad column type");
      columns.push({ name: cname, ty, values: [] });
    }
    const features = c.count();
    // Either direction of a shared arc belongs to the same set of rings.
    const ringsByArc = new Map();
    let ring = 0;
    let prev = 0;
    // Every part shares the layer's delta stream, including reversed arcs.
    const arc = () => {
      prev += c.i();
      const a = prev >= 0 ? prev : -prev - 1;
      if (a >= arcCount) throw new Error("arc reference out of range");
      return a;
    };
    for (let f = 0; f < features; f++) {
      const parts = c.count();
      for (let p = 0; p < parts; p++) {
        if (kind === KIND.Point) {
          c.u();
          c.u();
        } else if (kind === KIND.Line) {
          for (let k = c.count(); k > 0; k--) arc();
        } else {
          for (let r = c.count(); r > 0; r--) {
            for (let k = c.count(); k > 0; k--) {
              const a = arc();
              if (!ringsByArc.has(a)) ringsByArc.set(a, []);
              ringsByArc.get(a).push(ring);
            }
            ring++;
          }
        }
      }
    }
    for (const col of columns) {
      for (let f = 0; f < features; f++) col.values.push(value(col.ty, c.u(), strings));
    }
    layers.push({ name, kind, features, columns, ringsByArc, bytes: c.pos - start });
  }
  if (c.pos !== bytes.length) throw new Error("trailing bytes");
  return { version, grid, strings, arcCount, pointCount: xs.length, lengths, xs, ys, layers };
}
