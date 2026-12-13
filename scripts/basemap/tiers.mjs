// The layers and tiers of the basemap (ADR-0021, ADR-0022, ADR-0055), shared
// by build.mjs, topo2rbt.mjs's caller and manifest.mjs.

// Each layer, its Natural Earth file (under assets/basemap/source/), and the
// fields it keeps, renamed to one lower-case schema: name, code, kind, pop and
// mz (Natural Earth's min_zoom). Every other attribute is dropped. `code` is
// what joins admin 1 to admin 0: a country's ADM0_A3, and a state's
// adm1_code, whose first three letters are its country's ADM0_A3.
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

// The tiers (ADR-0055). A tier holds every feature whose min_zoom is below
// its upper zoom (`below`; none for tier C). Roads are drawn from zoom 5, so
// tier A has none. Counties all have min_zoom 6.5 or more, so only tier C has
// them. `zooms` are the integer zooms the tier serves, for the manifest's
// counts. Tolerance and grid are in degrees.
export const TIERS = [
  { id: "A", file: "tier-a.rbt", below: 3, zooms: [0, 1, 2], tolerance: 0.044, grid: 0.001, skip: ["roads", "admin2"] },
  { id: "B", file: "tier-b.rbt", below: 6, zooms: [3, 4, 5], tolerance: 0.0055, grid: 0.0001, skip: ["admin2"] },
  { id: "C", file: "tier-c.rbt", below: null, zooms: [6, 7, 8, 9], tolerance: null, grid: 0.0001, skip: [] },
];

export const layersOf = (tier) => LAYERS.filter((l) => !tier.skip.includes(l.name));

// The Natural Earth release and the mapshaper version, as the manifest gives them.
export const SOURCE_TAG = "v5.1.2";
export const SOURCE_REPOSITORY = "natural-earth-vector";
