# Basemap tiers

The basemap the Map lens draws, in three tiers (ADR-0021, ADR-0022, ADR-0055). Built by the pipeline in `scripts/basemap/` (issue #47). The renderer (#48) and the core reader (#357) read them; neither is part of this folder.

| File | Zooms | Features | Simplified at | Grid | Bytes |
|---|---|---|---|---|---|
| `tier-a.rbt` | below 3 | `min_zoom` below 3; no roads, no counties | 0.044 degrees | 0.001 degrees | 258,073 |
| `tier-b.rbt` | 3 to below 6 | `min_zoom` below 6; no counties | 0.0055 degrees | 0.0001 degrees | 2,373,927 |
| `tier-c.rbt` | 6 and above | all | full detail | 0.0001 degrees | 8,441,075 |

Total 11,073,075 bytes. `manifest.json` gives each tier's bytes and SHA-256, and per layer the feature count, the bytes of the layer's own section, and the features at or below each integer zoom the tier serves. Each polygon layer also records the count and locations of unresolved intersections on its final grid. See [polygon intersections](../../docs/design/basemap.md#polygon-intersections-356) for the build limits and effects on shading.

## Format

RBT1, version 1: one uncompressed binary file per tier, with one table of arcs shared by every layer of the tier, coordinates on the tier's grid as zigzag varint deltas, and per-layer columns `name`, `code`, `kind`, `pop` and `mz` (Natural Earth's `min_zoom`, in tenths). The layout is written out at the top of `scripts/basemap/topo2rbt.mjs` and in the spike's reader (`spikes/basemap-format/reader/src/rbt.rs`). The files are binary: `.gitattributes` marks `*.rbt` so (#357), and git takes them for binary from their content in any case.

Layers: `countries` (admin 0, `code` is `ADM0_A3`), `admin1` (polygons, `code` is `adm1_code`, whose first three letters are the country's `ADM0_A3`), `admin1_lines`, `admin2` (US counties, `code` is `FIPS`; tier C only), `lakes`, `rivers`, `roads` (`kind` is the road type; tiers B and C), and `places` (`kind` is `featurecla`, `pop` is `pop_max`).

## Source

- Natural Earth, 1:10m cultural and physical vectors, from the natural-earth-vector repository at tag v5.1.2: the 40 shapefile parts listed in `scripts/basemap/files.tsv`, each checked against `scripts/basemap/SHA256SUMS`. The owner approved the list on issue #46.
- Natural Earth data is in the public domain. No permission or attribution is required. The app credits it with "Made with Natural Earth" (ADR-0021), in the About section.
- The downloads are not in the repository. They go to `assets/basemap/source/`, which git ignores.

## Place names

`aliases.tsv` (#97) is derived from the same public-domain Natural Earth v5.1.2 data. Every row gives a layer, its zero-based tier C feature number, its primary name and any alternate names, separated by tabs. Only named countries and states or provinces are included. The reader checks the primary name against the indexed feature. The RBT1 format and tier files are unchanged.

`scripts/basemap/aliases.mjs` verifies the SHA-256 of both source tables against `scripts/basemap/SHA256SUMS` and joins their records to the committed tier C features by `ADM0_A3` or `adm1_code`. Countries use the alternate, long, English, CIA World Factbook, formal, abbreviated, three-letter, postal and translated names. States use the alternate, local, English, WOE and GeoNames fields. The script splits vertical-bar aliases and removes blanks, repeats and missing codes. Regenerate only the name table with `node scripts/basemap/aliases.mjs` after fetching the sources.

## Rebuilding

Needs Node (CI uses 22) and about 400 MB of disk: 168 MB of sources, 58 MB of intermediate TopoJSON in `scripts/basemap/out/`, and mapshaper in `scripts/basemap/node_modules/`.

```sh
(cd scripts/basemap && npm ci --ignore-scripts)
scripts/basemap/fetch.sh             # downloads the 40 files that are missing, then checks every one
scripts/basemap/fetch.sh --verify    # checks the files present; downloads nothing
scripts/basemap/build-all.sh         # verify, build with mapshaper, convert, write the manifest
```

`build-all.sh` downloads nothing and stops if a source file is missing or does not match its checksum. The same sources give the same bytes: two runs from a clean `scripts/basemap/out/` write identical tiers and manifest. `build-all.sh DIR` writes into another folder, for comparing.
