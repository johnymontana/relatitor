<!--
  Release notes template (issue #38). Copy it into the release, fill in each
  <...>, and delete what does not apply. docs/release.md says how to cut a release.
-->

# Relatitor <version>

Relatitor is a workbench for Relate, the embedded graph database.

| | |
|---|---|
| Relatitor | <version> |
| Relate engine | <engine version, `ENGINE_VERSION` in crates/relatitor-core/src/engine.rs> |
| NVL | <NVL version, crates/relatitor/web/package.json> |
| Download | `Relatitor-<version>-macos-<arch>.zip` |
| Signed | <Developer ID, notarised / unsigned (ad-hoc)> |

The About section, at the end of Settings, shows the same versions.

## What changed

- <A change a person will notice, in one line. Link its issue or pull request.>

## Known limits

- macOS only. Windows and Linux builds are not published yet.
- <Apple silicon only: the binary is built for arm64 and is not universal.>
- <macOS <minimum version, LSMinimumSystemVersion in the bundle's Info.plist> or later.>
- <For an unsigned build: macOS blocks it the first time. Try to open it, then choose Open Anyway in System Settings, Privacy & Security; on macOS 14 and earlier, right-click the app and choose Open.>
- Databases open read-only. <Other limits of this release.>

## Install

Unzip the download and move `Relatitor.app` to Applications. Nothing else is needed: the Relate engine and the graph view are inside the app.

## Credits

- Natural Earth: map data, public domain.
- NVL, the Neo4j Visualization Library: used with Neo4j's permission.
- Fira Code: SIL Open Font License 1.1.
- Public Sans: SIL Open Font License 1.1.

The Relate name, logo and icon are Relate brand assets and are not covered by the Apache License 2.0 that covers Relatitor's code.
