---
type: ADR
id: ADR-0044
number: 44
title: "Commit only the Relate brand files the app needs, in assets/brand"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 0
IN_AREA:
  - "[[Area/brand]]"
DEPENDS_ON:
  - "[[ADR/0043-apache-licence-and-published-brief]]"
  - "[[ADR/0014-name-and-brand]]"
---
# ADR-0044: Commit only the Relate brand files the app needs, in assets/brand

## Context

Relatitor wears the Relate brand (ADR-0014). The app shows the Relate logo on a dark band and uses the Relate icon as its app icon. ADR-0043 kept the Relate brand asset files out of the repository until their owner confirmed they may be published, and left open how the build obtains the logo and icon. A build that fetched them from elsewhere would need a host and a download step, and a fresh clone could not build a branded app on its own.

The brand kit holds far more than the app uses: logos in two colours, icons in three, favicons, the mascot in 2D and 3D, social images and a lockup with the Neo4j logo. The owner decided on 11 Dec 2026.

## Decision

- The repository commits only the Relate brand files the app needs, in `assets/brand/`:
  - `relate-logo-white.svg`, the white logo for the dark band.
  - `relate-app-icon.svg`, the app icon (the white icon on a navy tile), as the master.
  - `relate-app-icon-16.png`, `relate-app-icon-32.png` and `relate-app-icon-512.png`, the app icon PNGs the kit has at bundle icon sizes.
- Each file is an unchanged copy from the brand kit. Some are renamed so that the role is clear.
- `assets/brand/README.md` states that these files are the Relate brand, are not covered by the Apache licence, and lists the usage rules.
- The rest of the brand kit, including the mascot, is not committed. The kit folder, `design/relate-brand-assets/`, stays ignored.
- The build reads the logo and icon from `assets/brand/`. It downloads nothing for them.

## Consequences

- A fresh clone builds a branded app with no extra step.
- The Apache licence still does not cover the Relate name, logo or mascot (ADR-0043). The brand files keep their own terms, stated in `assets/brand/README.md`.
- This narrows the third point of ADR-0043's decision and the matching consequence of ADR-0014: the files listed here are committed, and every other brand kit file stays out.
- The logo is never recoloured, and the mascot appears only as 2D artwork (ADR-0014). The mascot is not committed, since the app does not show it yet. Adding it, or any other kit file, needs a new decision.
- The kit has no app icon PNG larger than 512 px. Bundle sizes it lacks, such as the 1024 px macOS icon, are rendered from the SVG master at build time, without changing the artwork.
- 2026-12-11, the shell's title bar draws `assets/brand/relate-app-icon.svg` unchanged with `img()`, so it is never recoloured (#11, PR #117). The white logo and the PNG icons are not used by any code yet, and bundle icons are not built (#38).
- 2026-12-11, the owner clarified three points. The published design brief (`design/relatitor-design-brief/index.html`) embeds the mascot as inline SVG, by the owner's approval of publishing the brief (ADR-0043); it is frozen at Draft 6, `docs/design/` is the source of truth for changes since, and the app never uses the mascot. App bundle icon files (`.icns`, `.ico`) are generated at build time from the committed app icon files, and no further brand kit files are committed. Release builds are signed and notarised; the owner adds the signing credentials as repository secrets, and agents never handle them (#38).
- 2026-12-12, the macOS `.icns` is rendered at build time from `assets/brand/relate-app-icon.svg` by `crates/relatitor/examples/app_icon.rs` (scaled only, 16 to 1024 px) and `iconutil`, run by `scripts/package-macos.sh`; no new brand file is committed and the output in `dist/` is ignored (#38). The release workflow signs and notarises only when the owner's repository secrets exist, and builds ad-hoc signed otherwise.
- 2026-12-12, the macOS bundle identifier is io.github.johnymontana.relatitor, the owner's choice (issue #156), replacing the provisional identifier under Relate's domain; pushing a version tag leaves a draft GitHub Release with the zip attached, which the owner publishes by hand (#272).
- 2026-12-12, the owner confirmed that releases build for Apple silicon only, and that notarisation uses an Apple ID with an app-specific password (secrets `APPLE_ID`, `APPLE_TEAM_ID` and `APPLE_APP_SPECIFIC_PASSWORD`) once the owner adds them (issue #156; the signed path is checked in #199).
