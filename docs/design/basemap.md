# Basemap

The Map lens draws a basemap that ships inside the app. Decisions: ADR-0021 (source and layers), ADR-0022 (defaults), ADR-0023 (area search), ADR-0024 (dots, shading, lines), ADR-0025 (places that are areas).

Everything on this page was measured on 11 Dec 2026 from the Natural Earth 1:10m downloads, versions 5.0.0 to 5.1.2.

## Before the basemap: a locator in M1

Decided by the owner on 11 Dec 2026. In M1 a point value shows a locator dot on a tiny built-in world outline, in a table cell or the inspector. The outline is a small simplified file derived from Natural Earth (public domain). The typed-values issue (#26) adds it once the owner approves the source download. The full basemap described below still arrives in M2.

The M1 locator uses a 2-degree land mask (180 by 90 cells, about 4.4 KB) derived from `ne_10m_admin_0_countries` version 5.1.1 by `scripts/derive-land-mask.py`, committed as `assets/geo/land-mask.txt` (see `assets/geo/README.md`).

## Source

Natural Earth, 1:10m, cultural and physical vectors. The data is in the public domain. No permission or attribution is required. The app credits it with "Made with Natural Earth".

| Layer | Natural Earth file | Download size |
|---|---|---|
| Countries (admin 0) | `ne_10m_admin_0_countries` | 4.9 MB |
| States and provinces (admin 1), polygons | `ne_10m_admin_1_states_provinces` | 14.9 MB |
| States and provinces (admin 1), lines | `ne_10m_admin_1_states_provinces_lines` | 6.0 MB |
| Counties (admin 2) | `ne_10m_admin_2_counties` | 1.9 MB |
| Populated places | `ne_10m_populated_places_simple` | 0.7 MB |
| Roads | `ne_10m_roads` | 9.1 MB |
| Rivers and lake centerlines | `ne_10m_rivers_lake_centerlines` | 2.1 MB |
| Lakes | `ne_10m_lakes` | 2.3 MB |

Not included: the North America roads supplement, a further 45.6 MB.

Admin 2 covers the United States only: 3,224 counties, visible from zoom 7.

## Features by zoom

Each feature carries its own `min_zoom`. The table counts features worldwide whose `min_zoom` is at or below the zoom.

| Zoom | Countries | Admin 1 | Counties | Places | Roads | Rivers | Lakes |
|---|---|---|---|---|---|---|---|
| 1 | 244 | 0 | 0 | 0 | 0 | 0 | 19 |
| 2 | 244 | 75 | 0 | 16 | 0 | 29 | 46 |
| 3 | 244 | 151 | 0 | 58 | 10,024 | 117 | 88 |
| 4 | 245 | 151 | 0 | 238 | 15,731 | 193 | 183 |
| 5 | 249 | 355 | 0 | 570 | 19,838 | 500 | 434 |
| 6 | 250 | 481 | 0 | 2,502 | 25,608 | 826 | 884 |
| 7 | 258 | 1,375 | 3,224 | 6,924 | 34,129 | 1,239 | 1,355 |
| 8 | 258 | 2,603 | 3,224 | 7,101 | 56,600 | 1,473 | 1,355 |
| 9 | 258 | 3,249 | 3,224 | 7,342 | 56,600 | 1,473 | 1,355 |

Admin 1 has 4,596 features in total.

## Defaults

- Projection: Web Mercator at every zoom.
- Three tiers, changing at zoom 3 and zoom 6.
- Each feature appears at its own `min_zoom`. Roads are held back until zoom 5, because none exist below zoom 3 and 10,024 segments arrive at once.
- Range: the whole world down to a metropolitan area, about zoom 8. Past that the coast and roads run out of detail.

## Trial tiers

A measuring exercise with `ogr2ogr -simplify`, stored as gzipped GeoJSON. It is not the shipping format.

| Tier | Zooms | Simplified at | Size |
|---|---|---|---|
| A | up to 3 | 0.044 degrees | 0.85 MB |
| B | up to 6 | 0.0055 degrees | 5.10 MB |
| C | above 6 | full detail | 18.23 MB |

Total 24.2 MB. Admin 1 polygons at full detail are 7.3 MB of tier C. They are needed only to shade states at high zoom. The lines alone are much smaller.

## Tier format (spike #46)

Measured on 12 Dec 2026 from the Natural Earth 1:10m files of v5.1.2, with mapshaper 0.8.22, on the owner's Mac (Apple silicon). Decided in ADR-0055, accepted by the owner on 12 Dec 2026, and built by #47 ("Built tiers" below). The reader is built in the core (#357). Method, per-layer tables and what was not measured: `spikes/basemap-format/README.md`.

Every layer of a tier is imported into one mapshaper dataset, so the layers share one set of arcs and a border is simplified once, the same way for both neighbours. Tier A is simplified at 0.044 degrees and tier B at 0.0055 degrees (Douglas-Peucker in degrees, as in the trial); tier C is not simplified. Coordinates are rounded to 0.001 degrees in tier A and 0.0001 degrees (about 11 m) in tiers B and C.

| Format | Tier A | Tier B | Tier C | Total | Tier C load |
|---|---|---|---|---|---|
| GeoJSON, gzipped (the trial's format) | 0.55 MB | 4.91 MB | 20.61 MB | 26.06 MB | 485 ms |
| TopoJSON, gzipped | 0.30 MB | 2.50 MB | 8.47 MB | 11.26 MB | 284 ms |
| Custom binary with shared arcs | 0.26 MB | 2.37 MB | 8.44 MB | **11.08 MB** | 40 ms |
| The same, gzipped | 0.21 MB | 1.81 MB | 6.10 MB | 8.11 MB | 62 ms |
| FlatGeobuf | 1.68 MB | 14.94 MB | 65.40 MB | 82.02 MB | not built |
| GeoParquet | 1.20 MB | 9.84 MB | 45.22 MB | 56.26 MB | not built |

Load is reading, decompressing and decoding into plain features, the median of 11 runs. The custom format's reader uses only the Rust standard library; the JSON readers need serde_json and flate2.

Drawing was measured on a stand-in, since the renderer does not exist: projecting, culling to the view and building paths takes 1.6 ms for the world at zoom 2.5 (tier A, 145,527 vertices) and 3.5 ms for New York at zoom 8 (tier C, 298,448 vertices), at 1440 by 900 pixels. Filling and stroking them on the CPU with tiny-skia takes 22 ms and 15 ms.

Decided (ADR-0055):

| Tier | Zooms | Features | Simplified at | Grid | Size |
|---|---|---|---|---|---|
| A | below 3 | `min_zoom` below 3; no roads, no counties | 0.044 degrees | 0.001 degrees | 0.26 MB |
| B | 3 to below 6 | `min_zoom` below 6; no counties | 0.0055 degrees | 0.0001 degrees | 2.37 MB |
| C | 6 and above | all | full detail | 0.0001 degrees | 8.44 MB |

Total 11.08 MB, under the trial's 24.2 MB.

**Topology.** At tier A, simplifying each country on its own opened 853 slivers narrower than 20 km and 10,195 km² of overlap between neighbours. Simplifying shared borders once opened none between neighbours; 11.8 km² more of narrow water than at full detail, where simplification narrowed inlets and straits.

**Admin 1.** Countries and admin 1 polygons share almost every edge. With shared arcs, admin 1 polygons at full detail add 0.29 MB to tier C, so they ship now, ready for region shading. Natural Earth's admin 1 lines ship as well, because each line carries its own `min_zoom`; deriving lines from the polygons would save only 0.06 MB.

## Built tiers (#47)

Built on 12 Dec 2026 by `scripts/basemap/`, from the 40 Natural Earth files of v5.1.2 that the owner approved on #46, with mapshaper 0.8.22, as ADR-0055 decides. Committed in `assets/basemap/` with `manifest.json`; `assets/basemap/README.md` gives the source, the licence and the credit.

| Tier | File | Bytes | Arcs | Points |
|---|---|---|---|---|
| A | `tier-a.rbt` | 258,073 | 4,989 | 69,628 |
| B | `tier-b.rbt` | 2,373,927 | 37,897 | 554,527 |
| C | `tier-c.rbt` | 8,441,075 | 136,535 | 2,104,756 |

Total 11,073,075 bytes (11.07 MB), against the spike's 11.08 MB. Tiers A and B are byte for byte the files the spike's own build writes from the same sources. Tier C is 3,898 bytes smaller than the spike's 8,444,973, with 383 fewer arcs and 775 fewer points: the pipeline rounds tier C to its 0.0001 degree grid in mapshaper, before the topology is cleaned and written, where the spike rounded to 0.00001 there and to 0.0001 only in the converter. Feature counts are the same in every layer.

Features per tier:

| Tier | Countries | Admin 1 | Admin 1 lines | Counties | Lakes | Rivers | Roads | Places |
|---|---|---|---|---|---|---|---|---|
| A | 244 | 75 | 199 | - | 46 | 61 | - | 30 |
| B | 249 | 355 | 764 | - | 710 | 500 | 19,838 | 1,188 |
| C | 258 | 4,596 | 10,179 | 3,224 | 1,355 | 1,473 | 56,600 | 7,342 |

The manifest counts, per layer, the features at or below each integer zoom a tier serves: zooms 0 to 2 in A, 3 to 5 in B, 6 to 9 in C. For zooms 1 to 9 they equal the "Features by zoom" table above in every column. A tier also holds features that appear later within its own range (tier A's rivers with `min_zoom` from 2 to below 3, for example), which is why its feature count can be above its last zoom's count.

To rebuild, with Node: `(cd scripts/basemap && npm ci --ignore-scripts)`, then `scripts/basemap/fetch.sh` if the sources are missing (it downloads only the listed files and checks each one), then `scripts/basemap/build-all.sh`. `build-all.sh` downloads nothing: it checks every source against its SHA-256, builds each tier's TopoJSON with mapshaper, converts it to RBT1 with `scripts/basemap/topo2rbt.mjs`, and writes the manifest from the tier files. Two runs give the same bytes. `topo2rbt.mjs` is a Node port of the spike's Rust converter and writes the same bytes as it for every tier; `npm test` in `scripts/basemap` holds it to bytes the spike's converter wrote. No CI job runs the pipeline, since it needs the sources.

### Polygon intersections (#356)

After simplification, mapshaper reported 463 unrepaired intersections in A and 9,909 in B across all layers. Those totals include lines such as roads and rivers. For shading, the build checks each polygon layer separately on the final RBT1 grid. The check includes tier C because rounding alone can change a ring even at full detail.

| Tier | Layer | Self-crossings | Crossings between rings | Touches | Total and build limit |
|---|---|---:|---:|---:|---:|
| A | Countries | 11 | 4 | 4 | 19 |
| A | Admin 1 | 5 | 2 | 3 | 10 |
| A | Lakes | 0 | 0 | 0 | 0 |
| B | Countries | 0 | 0 | 5 | 5 |
| B | Admin 1 | 0 | 0 | 2 | 2 |
| B | Lakes | 0 | 4 | 2 | 6 |
| C | Countries | 8 | 0 | 4 | 12 |
| C | Admin 1 | 12 | 0 | 4 | 16 |
| C | Admin 2 | 2 | 0 | 1 | 3 |
| C | Lakes | 4 | 9 | 1 | 14 |

Each polygon layer in [the manifest](../../assets/basemap/manifest.json) lists every intersection by kind and longitude, latitude. Mapshaper checks each shared arc once per layer. A self-crossing means both segments belong to at least one common ring. A touch means a vertex lies on another segment’s interior. Ordinary shared endpoints do not count. Two pairs of segments can meet at the same location, as at the Québec and Newfoundland and Labrador border in A. The build stops if a layer exceeds its limit in `scripts/basemap/manifest.mjs`.

For country and state shading (ADR-0024), a self-crossing can put a point inside a small loop whose classification depends on the fill rule. Crossings between rings can make the same point fall in overlapping parts, as off Colombia and northern Canada in A. A touch requires a consistent rule for points on a boundary. The lake and county layers do not determine country or state membership. Lake crossings can affect the water fill. Region shading uses even-odd parity for rings and file order for shared edges and overlaps. The build reports the intersections without changing the shared borders.

## Not yet done

- Checking the renderer (#333) with a real pointer: drag, scroll and pinch at world view and at zoom 6, watching for stutter and for stray lines at the antimeridian and the poles. A scripted pan and zoom was measured (below); a person has not yet driven it.

## Drawing

- Layers from the bottom: sea, land, lakes, rivers, admin 2 lines, admin 1 lines, admin 0 lines, roads, place dots and labels, then data.
- Colours come from the `--m-*` tokens in [tokens.md](tokens.md) and change with the theme.
- Labels come from populated places, with a collision check so that labels do not overlap each other or the data.

- The map element (`crates/relatitor/src/ui/map.rs`, issue #48) does the projection and the interaction: Web Mercator from the core (`relatitor_core::basemap::projection` and `viewport`), drag to pan, scroll, pinch or the + and − buttons to zoom about the pointer, and Fit to a box. The smallest zoom is the one at which the world fills the view's height; east and west the world repeats. Zoom stops at 8.
- Data goes on top through the overlay API (`ui/map/overlay.rs`): layers of points, lines, areas, search boxes and search circles, in longitudes and latitudes, each in a label slot, the selection colour or the neutral. They are projected again at every paint, so they stay on their coordinates. Areas and search shapes are a wash of their colour under an outline; search shapes have a dashed outline.
- The basemap renderer (#333) draws the tiers. They are embedded in the binary and decoded once per process off the UI thread: tier A when a map first paints, B and C when a zoom needs them. Until the tier a zoom needs has loaded, a coarser one is drawn, or only the sea and graticule (`--m-b2`, under the land).
- The tier is chosen by zoom (A below 3, B from 3 to below 6, C from 6). Each feature shows from its own `min_zoom`; roads from zoom 5. Roads with a `min_zoom` below 5 are major (`--m-road`), the rest minor (`--m-road2`).
- Country and county borders are drawn from the tier's shared arcs, each arc once, so a border between neighbours is no darker than a coast. Natural Earth cuts features at ±180° and closes Antarctica along the south pole; those seam edges are left out of the lines, and each copy of the world is drawn on its own, so no line joins across the antimeridian.
- Per tier and integer zoom, the features are projected and simplified in screen space (vertices nearer than half a pixel are dropped) on the background executor. Each paint scales that geometry to the zoom, culls it to the view on every copy of the world, clips it to the view and builds one path per layer.
- Labels: country names below zoom 6 where the name fits inside the country's largest part, at its area-weighted centre; populated places with a dot from their `min_zoom`. They are placed greedily (countries first, then places by lower `min_zoom`), never overlap each other, the data's points, the scale bar or the credit, and are drawn only whole. Each name is drawn over a halo in the land colour (`--m-land`), so it reads over roads, rivers and borders: the name painted eight times, 1.2 px away in each direction, under the name itself, as the brief's 2.4 px land-coloured stroke (#394).
- The scale bar at the bottom left uses the system's measurement preference when the map opens (#393, issue #324 item 30). It shows kilometres or miles, switching to metres or feet below one kilometre or mile. The bar measures distance at the centre of the view and rounds down to 1, 2 or 5 times a power of ten in the chosen unit. If the preference is unavailable, the bar uses metric units. The credit "Made with Natural Earth" from the manifest sits at the bottom right.
- Measured on 12 Dec 2026 on the owner's Mac, in the gallery's 640 by 360 map, release build, with `RELATITOR_GALLERY_MEASURE=1`: a pan across the world, a pan over Europe at zoom 6 and a zoom from the world to zoom 8 each ran at a median and 95th percentile of 16.7 ms a frame (the display's 60 Hz); the longest frames were 26, 26 and 71 ms. A debug build is much slower (63, 33 and 29 ms medians). Decoding took 3, 15 and 53 ms for tiers A, B and C in the release build, 16, 112 and 403 ms in the debug build. The embedded tiers add 12.0 MB to the debug binary.

## Data on the map

- **Dots.** One per place, sized by count. Faded outside a search area.
- **Places that are areas (#97).** The map compares each caption with the bundled tier C names, after trimming surrounding whitespace. Case and accents matter. It tries exact names, then alternate names from [Natural Earth](../../assets/basemap/README.md). Within each round a country takes priority over a state or province. A tie at the same level uses the label nearest the original point, then source order. Cities have points only. A city sharing a name with an outline can therefore match that area.
- **Review matches.** The panel lists matching places and line destinations, including disabled matches. An outline must contain the stored point to appear automatically. Points on the boundary follow the same tie rule as shading. A near miss outside the boundary stays a dot. Conflicts appear first, with a switch to preview the proposed region until the database closes (#693). For a containing region, switch off the match to keep its dot for this database. Only its node id is saved in the database preferences. The outline uses the label colour, with the same fading as dots outside a filter. Count shading takes precedence when Shade is on. The label anchor on the largest part of an outline is where lines end. Labels follow the map’s collision checks. Spatial queries still use the stored point.
- **Search.** Box becomes `point.withinBBox`. Circle becomes `point.distance`. Polygon sends its bounding box to the engine and tests the returned points in the app.
- **Shading (#96).** Dots hide. The map counts filtered points against tier C countries or states and provinces at every zoom, including points beyond the dot cap. This keeps membership stable as the basemap changes detail. Empty land uses h0. The four positive bands use h1 through h4 for 1–4, 5–19, 20–99 and 100 or more points. The legend uses the same scale.
- **Coasts and borders.** Tier C outlines determine membership first. For a point outside every outline the map checks the nearest segment within 5 km, a provisional cutoff. It estimates the nearest position on the local tangent plane and checks the distance on the sphere. The map reports how many of these near misses were included and how many points remain unassigned. Exact ties go to the first outline in the file. A click filters with the same rule. If a live writer changes data between pages, totals can change during the read.
- **Lines.** One curved line per pair of places joined by a path the user picks. Every line bends the same way, so direction reads without arrowheads. Built (issue #51): each line is a quadratic curve whose control point is a fifth of the chord away from its middle, to the right of the way from start to end; width follows the pair's path count on a square-root scale from 1 to 6 px; lines are drawn under the dots and labels may sit over them.
