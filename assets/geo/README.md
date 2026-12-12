# World outline for point locators

`land-mask.txt` is a 2-degree land mask of the world. The app draws it behind the locator dot that a geographic point value shows in a table cell or the inspector (issue #26). The full basemap is separate and arrives in M2 (`docs/design/basemap.md`, ADR-0021).

## Source

- Natural Earth, 1:10m cultural vectors, admin 0 countries (`ne_10m_admin_0_countries`), version 5.1.1.
- Natural Earth data is in the public domain. No permission or attribution is required. The app credits it with "Made with Natural Earth" (ADR-0021).
- Derived on 11 Dec 2026. The download itself is not in the repository.

## Format

Plain text. Lines starting with `#` are comments: the first names the source and version. Then 90 lines, one per row of cells from latitude 90 southwards, each 45 hexadecimal digits: 180 bits, one per 2-degree column from longitude -180 eastwards, the first column in the highest bit. A cell is land when its centre lies inside a country polygon (even-odd rule over each country's rings). About 4.4 KB.

`relatitor-core` embeds the file at build time (`crates/relatitor-core/src/geo.rs`).

## Re-deriving

With the unpacked `ne_10m_admin_0_countries` download in a folder of its own:

```sh
python3 -I scripts/derive-land-mask.py <folder> assets/geo/land-mask.txt
```

The script uses the Python standard library only, reads the `.shp` and `.VERSION.txt` files as data, and writes the same bytes each time for the same input.
