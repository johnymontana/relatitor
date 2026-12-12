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

## Not yet done

- A compact binary tier format. Nothing has been built or measured.
- Topology-aware simplification. The trial simplified each feature on its own, which can open slivers between neighbours at the coarse tier.
- A near-miss rule for shading. In one sample 261 of 3,965 points fell in no country outline: some are seas, others sit just off a simplified coast.
- Name matching for places that are areas.

## Drawing

- Layers from the bottom: sea, land, lakes, rivers, admin 2 lines, admin 1 lines, admin 0 lines, roads, place dots and labels, then data.
- Colours come from the `--m-*` tokens in [tokens.md](tokens.md) and change with the theme.
- Labels come from populated places, with a collision check so that labels do not overlap each other or the data.

## Data on the map

- **Dots.** One per place, sized by count. Faded outside a search area.
- **Search.** Box becomes `point.withinBBox`. Circle becomes `point.distance`. Polygon sends its bounding box to the engine and tests the returned points in the app.
- **Shading.** Counts points inside each country or state in the app and fills with the amounts scale in fixed bands. Dots hide.
- **Lines.** One curved line per pair of places joined by a path the user picks. Every line bends the same way, so direction reads without arrowheads.
