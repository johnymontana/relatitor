# Relate brand files

The files in this folder are the Relate brand: the Relate logo and the Relate app icon. They are **not** covered by the Apache License 2.0 that covers the rest of this repository. The licence does not grant rights to the Relate name, logo or mascot (section 6 of the licence excludes trademarks). See ADR-0044.

Only the files the app needs are here. The rest of the Relate brand kit is not in the repository. The mascot appears only as inline SVG inside the published design brief, which is frozen at Draft 6; the app never uses it (ADR-0044).

## Files

Each file is an unchanged copy from the Relate brand kit, v1.0, November 2026. Some are renamed so that the role is clear.

| File | What it is | App use | Kit source |
|---|---|---|---|
| `relate-logo-white.svg` | The Relate logo (icon and "relate" wordmark), white | The logo on the dark band, in both themes (ADR-0014) | `01_Logo/SVG/relate-logo-white.svg` |
| `relate-app-icon.svg` | The app icon: the white Relate icon on a navy tile. The master | Title bar icon, and the master for the desktop bundle icons | `03_Favicon/SVG/relate-favicon-tile.svg` |
| `relate-app-icon-16.png` | The app icon, 16 x 16 | Bundle icon size | `03_Favicon/PNG/favicon-16x16.png` |
| `relate-app-icon-32.png` | The app icon, 32 x 32 | Bundle icon size | `03_Favicon/PNG/favicon-32x32.png` |
| `relate-app-icon-512.png` | The app icon, 512 x 512 | Bundle icon size | `03_Favicon/PNG/android-chrome-512x512.png` |

So far the app embeds only `relate-app-icon.svg`, drawn in the title bar (`crates/relatitor/src/assets.rs`). The logo and the PNGs are committed for the dark band and the desktop bundle icons. The macOS bundle icon is rendered from the SVG, so no build uses the PNGs yet.

The kit has no app icon PNG larger than 512 px. The macOS `.icns` is rendered from `relate-app-icon.svg` at build time: `scripts/package-macos.sh` runs `crates/relatitor/examples/app_icon.rs`, which scales the SVG to 16, 32, 64, 128, 256, 512 and 1024 px with resvg and writes an iconset, and `iconutil` makes `AppIcon.icns` from it. The output goes to `dist/` and is never committed. Rendering at a size is the only change allowed: no recolour, no padding.

The files carry the content credential (C2PA) metadata that came with the kit. Leave it in place.

## Usage rules

From the brand kit's own rules, and ADR-0014:

- Use the SVG wherever possible. Never retype "relate". Use the supplied artwork.
- The white logo goes on navy or a dark background. In Relatitor it sits on a dark band in both themes.
- Never recolour, stretch, outline or add a shadow to the logo or the icon.
- Clear space is the width of one arch leg on every side.
- Minimum size: the logo 120 px wide, the icon 16 px.
- The mascot appears only as the 2D artwork, and supports the logo, never replaces it. The mascot is not in this folder.
- Do not edit these files. To change one, copy the new version from the brand kit unchanged.
- Do not add other brand kit files here without a decision that allows it (ADR-0044).
