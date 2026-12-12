# Bundled fonts

The app embeds these fonts in its binary and registers them with GPUI at start
(`crates/relatitor/src/typography.rs`), so text looks the same on every platform
(ADR-0014, ADR-0015). Only the weights the text styles use are kept.

| File | Family | Weight | Version |
|---|---|---|---|
| `PublicSans-Regular.ttf` | Public Sans | 400 | 2.001 |
| `PublicSans-Medium.ttf` | Public Sans | 500 | 2.001 |
| `PublicSans-SemiBold.ttf` | Public Sans | 600 | 2.001 |
| `PublicSans-Bold.ttf` | Public Sans | 700 | 2.001 |
| `FiraCode-Regular.ttf` | Fira Code | 400 | 6.002 |
| `FiraCode-Medium.ttf` | Fira Code | 500 | 6.002 |
| `FiraCode-Bold.ttf` | Fira Code | 700 | 6.002 |

## Sources

The files are copied unchanged from the official release archives:

| Family | Archive | From | SHA-256 of the archive |
|---|---|---|---|
| Public Sans | `public-sans-v2.001.zip` (4,686,651 bytes), `fonts/ttf/` | github.com/uswds/public-sans, release v2.001 | `88cacdf7cd03b31af8f1f83e1f51e0eb5a6052565a6c014c90c385f1ff2d13a5` |
| Fira Code | `Fira_Code_v6.2.zip` (2,462,987 bytes), `ttf/` | github.com/tonsky/FiraCode, release 6.2 | `0949915ba8eb24d89fd93d10a7ff623f42830d7c5ffc3ecbf960e4ecad3e3e79` |

## Licences

Both families are licensed under the SIL Open Font License 1.1. The OFL lets the
fonts be bundled with software; it is not the Apache 2.0 licence of the rest of the
repository.

- `PublicSans-OFL.txt`: the `OFL.txt` from the Public Sans archive, unchanged.
- `PublicSans-LICENSE.md`: the `LICENSE.md` from the same archive. It explains that
  Public Sans is a modified version of Libre Franklin and that the modifications are
  CC0; use is under the OFL.
- `FiraCode-OFL.txt`: the `LICENSE` file from the Fira Code repository, unchanged.
  The release archive carries no licence file, so it was taken from
  `https://raw.githubusercontent.com/tonsky/FiraCode/master/LICENSE` (the default
  branch) on 11 Dec 2026, 4,389 bytes. It is the Fira Code copyright notice
  followed by the SIL Open Font License 1.1.

To change a font or add a weight, take it from the same official release, add it to
`FONT_FILES` in `typography.rs`, and update this table.
