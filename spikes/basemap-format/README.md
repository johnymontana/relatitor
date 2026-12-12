# Basemap tier format spike (issue #46)

Compares formats for the three basemap tiers (ADR-0021, ADR-0022), and simplification with and without a topology step. The outcome is decided in [ADR-0055](../../docs/adr/ADR/0055-basemap-tier-format.md) and recorded in [docs/design/basemap.md](../../docs/design/basemap.md).

This is a spike. It is not part of the app or the workspace, and its code is not the build pipeline (#47) or the renderer (#48).

## What is here

```
files.tsv            the 40 approved Natural Earth files (path, bytes), from the v5.1.2 tag
SHA256SUMS           their SHA-256, written on the first fetch, checked on every later one
package.json         mapshaper, pinned; package-lock.json beside it
scripts/fetch.sh     downloads the 40 files into source/ and checks sizes and checksums
scripts/build.mjs    builds every tier in every candidate format with mapshaper, into out/
scripts/gaps.mjs     the sliver measure, topology against per feature
scripts/sizes.mjs    the size tables
scripts/info.sh      mapshaper's summary of each source layer
scripts/run-all.sh   all of the above, the converter, the timings and the captures
reader/              Rust: the custom format's converter and reader, the other readers, the drawing proxy
```

`source/` (the downloads), `out/` (everything built), `node_modules/`, `reader/target/` and `evidence/*.png` are git-ignored. No Natural Earth data is committed. The downloads are untrusted data: they are read, never run.

## How to run

Needs Node and npm, Rust 1.100.1 (the `rust-toolchain.toml` here), and about 1 GB of disk for the sources, outputs and build.

```sh
cd spikes/basemap-format
npm ci --ignore-scripts
scripts/run-all.sh        # or scripts/run-all.sh 11 for 11 timing runs (default 9)
```

`scripts/fetch.sh` downloads only the 40 files in `files.tsv`, from the natural-earth-vector repository at tag v5.1.2, over HTTPS. A file whose size differs from the table (a Git LFS pointer, for example) is deleted and reported, and the script fails. A file whose SHA-256 differs from `SHA256SUMS` stops it.

The Rust crate builds from its own folder (`cd reader && cargo test`, `cargo build --release`). Its `Cargo.toml` has an empty `[workspace]` table so that cargo does not take it for part of the root workspace, and it has its own `Cargo.lock`.

## The candidates

| | Format | Written by | Read by | Reader code | Reader dependencies |
|---|---|---|---|---|---|
| (a) | GeoJSON, one file per layer, gzipped (the trial's format) | mapshaper | `reader/src/geojson.rs` | 82 lines, plus three small helpers from `topojson.rs` | serde_json, flate2 |
| (b) | TopoJSON, one file per tier, quantized, raw and gzipped | mapshaper | `reader/src/topojson.rs` | 168 lines | serde_json, flate2 |
| (c) | RBT1, the spike's own binary format, one file per tier | `reader/src/write.rs` (316 lines) from mapshaper's TopoJSON | `reader/src/rbt.rs` | 569 lines with `varint.rs` and `model.rs`, 60 of them unit tests; the round-trip tests are in `lib.rs` | none (std only) |
| (d) | FlatGeobuf, one file per layer | mapshaper | not built | | the `flatgeobuf` crate 7.1.1: flatbuffers, geozero, geo-traits, byteorder, fallible-streaming-iterator, log, tempfile, and an HTTP client by default |
| (d) | GeoParquet, one file per layer | mapshaper | not built | | the `parquet` and `arrow` crates (60.2.0 is already in the app's tree through the engine, but heavy); not added here |

Line counts are `wc -l` of the files after `cargo fmt`, comments and tests included. The model (`model.rs`, 66 lines) is shared by every reader.

RBT1 (layout in `reader/src/rbt.rs`): one file per tier; one table of arcs shared by every layer of the tier, so a border two countries or two layers share is stored once; coordinates on a fixed grid in degrees, as zigzag varint deltas; rings and lines as lists of arc references; a string table; per-layer columns for `name`, `code`, `kind`, `pop` and `mz` (min_zoom in tenths).

## Method

- **Tiers** (ADR-0022): A for zooms below 3, B for 3 to below 6, C for 6 and above. A tier holds every feature whose `min_zoom` is below its upper zoom. Roads are drawn from zoom 5, so tier A has none. Counties all have `min_zoom` 6.5 or more, so only tier C has them.
- **Layers**: countries (admin 0), admin 1 polygons, admin 1 lines, counties (admin 2), lakes, rivers, roads, populated places, with the fields `name`, `code`, `kind`, `pop` and `mz` only.
- **Simplification**: mapshaper 0.8.22, `-simplify dp planar interval=<tolerance> keep-shapes`, which is Douglas-Peucker in degrees like the trial's `ogr2ogr -simplify`. Tier A at 0.044 degrees, tier B at 0.0055, tier C not simplified. All layers of a tier are imported together (`-i combine-files`), so they share one set of arcs and a shared border is simplified once, the same way for both neighbours and for both layers.
- **Grid**: every candidate is rounded to the same grid, 0.001 degrees for A, 0.0001 for B and C (about 11 m, below what 1:10m data resolves). Tier C was also measured at 0.00001.
- **Load**: read the file(s) from disk, gunzip if gzipped, decode into one in-memory model (`reader/src/model.rs`), so that every format ends in the same place. For RBT1 the time to the topology (arcs and references) is also shown; the rest is joining arcs into rings.
- **Draw** (a proxy, the renderer does not exist): Web Mercator projection, culling by each feature's bounding box and `min_zoom`, building paths with tiny-skia, then optionally filling and stroking them with tiny-skia on the CPU, at 1440 by 900 pixels. GPUI will draw differently; the proxy shows how much geometry a view touches. It draws countries, lakes, rivers, counties, admin 1 lines, roads from zoom 5 and places; admin 1 polygons are for shading and are not drawn.
- **Timings**: release build, median of 11 runs, on the owner's Mac (Apple silicon), on 12 Dec 2026.

## Results

### Sizes (MB, 10^6 bytes)

| Candidate | Tier A | Tier B | Tier C | Total |
|---|---|---|---|---|
| (a) GeoJSON | 1.70 | 17.24 | 74.77 | 93.71 |
| (a) GeoJSON, gzipped | 0.55 | 4.91 | 20.61 | 26.06 |
| (b) TopoJSON | 0.85 | 8.57 | 31.30 | 40.72 |
| (b) TopoJSON, gzipped | 0.30 | 2.50 | 8.47 | 11.26 |
| **(c) RBT1** | **0.26** | **2.37** | **8.44** | **11.08** |
| (c) RBT1, gzipped | 0.21 | 1.81 | 6.10 | 8.11 |
| (d) FlatGeobuf | 1.68 | 14.94 | 65.40 | 82.02 |
| (d) GeoParquet | 1.20 | 9.84 | 45.22 | 56.26 |

The trial's figure is 24.2 MB of gzipped GeoJSON. Rebuilt here the same way, with every layer above and the 0.0001 degree grid, it is 26.06 MB; the trial's exact layer set and precision were not recorded. RBT1 is 11.08 MB uncompressed, 46% of the trial figure.

Per layer. For RBT1 a layer's own size depends on which arcs it shares, so two figures are given: the layer alone (with only the arcs it uses), and what it adds to the tier (the tier's size minus the tier without it). Tier C at 0.0001 degrees, bytes:

| Layer | GeoJSON gzipped, tier A / B / C (MB) | RBT1 alone, tier C | RBT1 adds to tier C |
|---|---|---|---|
| countries | 0.39 / 1.73 / 3.27 | 1,683,361 | 63,553 |
| admin 1 polygons | 0.10 / 1.23 / 7.28 | 3,235,606 | 262,069 |
| admin 1 lines | 0.02 / 0.32 / 2.43 | 1,490,609 | 171,581 |
| counties | - / - / 0.79 | 460,241 | 315,805 |
| lakes | 0.02 / 0.33 / 0.93 | 532,719 | 533,511 |
| rivers | 0.02 / 0.41 / 1.62 | 902,220 | 901,323 |
| roads | - / 0.87 / 4.14 | 3,001,409 | 3,057,998 |
| places | 0.00 / 0.03 / 0.15 | 168,093 | 178,389 |

Countries and admin 1 share almost every edge: alone, countries are 1.68 MB, but they add 0.06 MB to a tier that already has admin 1. Tables for tiers A and B, for FlatGeobuf and GeoParquet per layer, and for tier C at 0.00001 degrees are in `out/sizes.md` and `out/layer-sizes.txt` after a run. Tier C at 0.00001 degrees is 9.65 MB in RBT1 (1.2 MB more than at 0.0001).

### Admin 1: polygons or lines

Whole tier C in RBT1, at 0.0001 degrees:

| Admin 1 in tier C | Size |
|---|---|
| Lines only | 8,154,116 bytes |
| Polygons and Natural Earth's lines | 8,444,973 bytes |
| Polygons, and lines derived from the polygons' shared edges instead | 8,382,248 bytes |

With shared arcs, full-detail admin 1 polygons add 0.29 MB to tier C (3.6%), against 7.3 MB as gzipped GeoJSON in the trial. Shipping them now costs little and spares a format change when region shading arrives. Natural Earth's own lines layer is kept, because each line carries its own `min_zoom`; deriving lines from the polygons would save only 0.06 MB.

### Load (ms, median of 11)

| Tier | (a) GeoJSON gz | (b) TopoJSON | (b) TopoJSON gz | (c) RBT1 | (c) RBT1 gz |
|---|---|---|---|---|---|
| A | 12.1 | 6.1 | 8.6 | 1.1 | 1.9 |
| B | 116.4 | 54.7 | 75.9 | 8.2 | 15.6 |
| C | 485.2 | 206.4 | 284.3 | 40.4 | 62.3 |

RBT1 reaches the topology in 0.8, 5.5 and 20.2 ms for tiers A, B and C; the rest is joining arcs into rings. Timings move by about 10% between runs of the whole script (an earlier run gave 35.5 ms for RBT1 tier C and 537 ms for GeoJSON); the order of the formats did not change. The vertex counts after loading agree within 0.03% between formats (3,542,168 to 3,542,927 in tier C): rounding drops a few repeated points differently.

### Draw proxy (ms, median of 11, 1440 by 900)

| View | Tier | Features | Vertices | Project, cull, build paths | And rasterize |
|---|---|---|---|---|---|
| World, zoom 2.5 | A | 804 | 145,527 | 1.57 | 21.97 |
| Europe, zoom 5 | B | 2,343 | 218,820 | 2.59 | 21.03 |
| New York, zoom 8 | C | 1,034 | 298,448 | 3.52 | 15.49 |
| Paris, zoom 8 | C | 519 | 223,453 | 2.69 | 10.25 |

The proxy draws from the decoded model, so it is the same for every format. Rasterizing is tiny-skia on one CPU core, not GPUI.

### Topology against per feature, tier A

`scripts/gaps.mjs`, admin 0 countries, at 0.044 degrees. Overlap is the sum of the countries' areas minus the area of their union. Narrow gaps is the area that mapshaper's `-dissolve gap-width=20km` fills in the union. Full detail is the baseline: its narrow gaps are real water between countries.

| Variant | Overlap km² | Narrow gaps km² | Gaps over the baseline km² | Gaps filled |
|---|---|---|---|---|
| Full detail | 0.0 | 23.6 | 0.0 | 4 |
| Topology, shared borders once | -110.1 | 35.4 | 11.8 | 21 |
| Per feature (`no-topology`) | 10,195.4 | 14,809.7 | 14,786.1 | 853 |

Per-feature simplification opens 853 slivers and overlaps 10,195 km² between neighbours. With the topology step there are none between neighbours: the extra 11.8 km² of narrow gaps are coastal inlets and straits that simplification narrowed below 20 km. The negative overlap is a residual of the measure, not an overlap; it most likely comes from rings that cross themselves after simplification, and was not investigated further.

Evidence, written by `scripts/run-all.sh` to `evidence/` (git-ignored, not committed): `tier-a-slivers-alps.png` shows Switzerland, Austria and northern Italy at zoom 7 with tier A countries filled half transparent, per feature on the left and with the topology step on the right. On the left, white slivers and darker overlaps run along the Swiss, Austrian and Italian borders; on the right the borders are single lines with no white or darker strips. `tier-a-slivers-europe.png` shows the same at zoom 5. `world-tier-a.png` and `new-york-z8-tier-c.png` are the drawing proxy's output for the world and zoom 8 views.

## What was not measured

- Drawing in GPUI. The draw figures are a CPU proxy.
- FlatGeobuf and GeoParquet load times: their readers were not built, by design. Their sizes alone rule them out.
- A shared arc table across tiers. Each tier is a separate file, as the trial's tiers were.
- Memory use after loading.
- Visvalingam simplification (mapshaper's default). The trial's Douglas-Peucker tolerances were kept so that the figures compare.
- mapshaper reports intersections it could not repair after simplifying (463 in tier A, 9,909 in tier B, counted over all layers of the tier). Where they lie was not checked: line layers such as roads and rivers cross each other by nature, and crossings in polygon rings could affect shading. To be checked by the build pipeline (#47).
- Windows and Linux. The spike ran on macOS only.
