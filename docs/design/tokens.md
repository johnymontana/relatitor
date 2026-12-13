# Colour and theme tokens

Relatitor ships a dark and a light theme (ADR-0016). Components use role tokens only. The values below were approved on 11 Dec 2026 (ADR-0017, ADR-0018).

## The ten brand colours

| Name | Hex |
|---|---|
| Baltic Darkest | `#002B43` |
| Baltic Mid | `#0A6190` |
| Baltic Light | `#8FE3E8` |
| Black | `#181414` |
| Gray Dark | `#4F4E4D` |
| Cream | `#F2EAD4` |
| Gray Light | `#FCF9F6` |
| Forest | `#145439` |
| Forest Light | `#90CB62` |
| Yellow | `#FAFF00` |

Interface chrome uses only these, through the role tokens. Colours outside the ten are for data and states.

## Fonts

- Interface text: Public Sans.
- Code, keys, counts and raw values: Fira Code, ligatures on (ADR-0015).
- Both ship inside the app (`assets/fonts/`); see `assets/fonts/README.md` for versions and licences.

Text styles (`crates/relatitor/src/typography.rs`). Sizes in logical pixels, line height rounded to a whole pixel.

| Style | Face | Size / line | Weight | Case and spacing | Used for |
|---|---|---|---|---|---|
| `HEADING` | Public Sans | 17 / 20 | 600 | | panel and dialog headings |
| `BODY` | Public Sans | 13 / 19 | 400 | | running interface text |
| `SMALL` | Public Sans | 12 / 17 | 400 | | hints, status lines, counts beside labels |
| `CAPTION` | Fira Code | 10.5 / 14 | 500 | capitals, letter-spaced 0.1 em | section and column captions |
| `MONO` | Fira Code | 12.5 / 20 | 400 | ligatures on | editor, keys, counts, raw values, shortcuts |

Public Sans has no ⌘, ⇧ or ⌥, so keyboard shortcuts are set in the mono face.

## Icons

Stroke drawings on a 24 pixel grid in `assets/icons/`, embedded in the app and drawn in the text colour around them (`crates/relatitor/src/icons.rs`). They carry no colour of their own.

## Roles

Contrast is measured against the canvas of each theme.

| Role | Token | Dark | Light | Used for |
|---|---|---|---|---|
| Canvas | `--deep` | `#0B212E` (Baltic Darkest with Black) | `#F7F1E3` (Cream with Light Gray) | graph and map canvas, window, table heads |
| Panel | `--ground` | `#002B43` | `#FCF9F6` | side panels, cards |
| Raised | `--raised`, `--raised-2` | `#0b3a50`, `#15475c` | `#f2f7f5`, `#e2f4f3` | buttons, empty states, the fill of a selected tab, segment or rail item |
| Chrome | `--chrome` | `#0f1d26` | `#e5dec9` | title bar, rail, tooltips |
| Lines | `--line`, `--line-strong` | Baltic Light at 15% and 32% | Baltic Darkest at 15% and 34% | dividers and borders; control outlines |
| Text | `--text` | `#FCF9F6`, 15.7 to 1 | `#181414`, 16.2 to 1 | everything read |
| Muted text | `--muted` | `#a6b3b9`, 7.7 to 1 | `#6f6b6a`, 4.7 to 1 | captions, counts, hints |
| Accent | `--accent` | `#8FE3E8`, 11.3 to 1 | `#0A6190`, 6.0 to 1 | links, active tab, primary button, keywords |
| Confirmed | `--ok` | `#90CB62`, 8.6 to 1 | `#145439`, 7.9 to 1 | checks passed, switches on, labels in Cypher |
| Note | `--note` | `#F2EAD4`, 13.8 to 1 | `#6b5829`, 6.1 to 1 | strings and parameters in Cypher |
| Warning | `--warn` | `#f1ba4b`, 9.3 to 1 | `#8b5502`, 5.5 to 1 | findings, differences between databases |
| Danger | `--danger` | `#fd736d`, 6.2 to 1 | `#b7191c`, 5.9 to 1 | deletes, failed checks |
| Selection | `--select`, `--select-halo` | Yellow ring | Baltic Darkest ring over a Yellow band | selected node, day, search area |

Confirmed, note, warning and danger always come with an icon or a word.

## Label colours

Eight slots in a fixed order, then a neutral. `--c1` to `--c8` are the fills, `--k1` to `--k8` the ink drawn on each fill.

| Slot | Name | Dark fill | Dark ink | Light fill | Light ink |
|---|---|---|---|---|---|
| 1 | cyan | `#06b1c0` | `#002B43` | `#008ca7` | `#FCF9F6` |
| 2 | orange | `#c16302` | `#FCF9F6` | `#db6b04` | `#FCF9F6` |
| 3 | violet | `#ac85eb` | `#002B43` | `#7444b4` | `#FCF9F6` |
| 4 | green | `#6bb251` | `#002B43` | `#2f9f3d` | `#FCF9F6` |
| 5 | magenta | `#c1558a` | `#FCF9F6` | `#a62b6d` | `#FCF9F6` |
| 6 | gold | `#c19600` | `#002B43` | `#ae7c02` | `#FCF9F6` |
| 7 | blue | `#2784d5` | `#FCF9F6` | `#0161bd` | `#FCF9F6` |
| 8 | red | `#ca5551` | `#FCF9F6` | `#b02a2d` | `#FCF9F6` |
| 9 and up | neutral | `#7d93a0` | `#002B43` | `#7b7876` | `#FCF9F6` |

Rules:

- Labels take slots by node count when a database is first opened. The assignment is saved and does not reshuffle when a filter hides labels.
- A user can swap any label into a slot.
- Where any two colours can touch (scatter, map), show at most five groups plus Other, always with a legend.

Validator results (differences are distances in OKLab times 100, larger is easier to tell apart):

| Check | Needs | Dark | Light |
|---|---|---|---|
| Lightness inside the band | all | 8 of 8 | 8 of 8 |
| Saturation above the floor | all | 8 of 8 | 8 of 8 |
| Contrast against the canvas | 3.0 | 3.9 to 6.4 | 3.0 to 5.9 |
| Neighbours in the order, red-green colour blind | 8 | 13.7 | 15.0 |
| Neighbours in the order, typical vision | 15 | 23.6 | 24.1 |
| Any two of the first five, red-green colour blind | 8, or 6 with labels | 6.8 | 6.5 |
| Any two of the first five, typical vision | 15 | 15.1 | 15.0 |
| Any two of all eight | 8 and 15 | fails | fails |

## Scales

| Scale | Tokens | Dark | Light |
|---|---|---|---|
| Amounts, low to high | `--h1` to `--h4` | `#0f617d #1488a2 #41b7c7 #8FE3E8` | `#bde7ef #73c6d9 #239abc #064163` |
| Vector values, negative arm | `--dv-n1` to `--dv-n3` | `#075378 #1794b5 #8FE3E8` | `#73c6d9 #0f86ad #002B43` |
| Vector values, middle | `--dv-mid` | `#0B212E` | `#F1EBDD` |
| Vector values, positive arm | `--dv-p1` to `--dv-p3` | `#80421a #ca7322 #f8bf6c` | `#ebb16c #cf6f19 #7c350e` |

The strong end of the amounts scale is the one furthest from the canvas, so the scale reverses between themes. `--h0` is the empty step.

## Reference values

These are the token blocks from the design brief, as CSS. `color-mix` expressions are kept as written so that the mixes can be reproduced exactly.

The app's copy of every token is in `crates/relatitor/src/theme/tokens.rs`, with each mix resolved to a fixed colour. A test (`crates/relatitor/src/theme/token_tests.rs`) reads the two blocks below, resolves them and fails if a token name or value differs, so change both together. The test reads only the `css` blocks; keep exactly two, light first.

### Light

```css
:root{
  /* Relate's ten brand colors. Interface chrome uses only these. */
  --baltic-darkest:#002B43; --baltic-mid:#0A6190; --baltic-light:#8FE3E8;
  --black:#181414; --gray-dark:#4F4E4D; --cream:#F2EAD4; --gray-light:#FCF9F6;
  --forest:#145439; --forest-light:#90CB62; --yellow:#FAFF00;
  --font-body:"Public Sans",system-ui,-apple-system,"Segoe UI",sans-serif;
  --font-mono:"Fira Code",ui-monospace,"SF Mono",Menlo,Consolas,monospace;
  /* light theme: Light Gray and Cream surfaces, Baltic ink */
  --ground:var(--gray-light);
  --deep:color-mix(in srgb,var(--cream) 55%,var(--gray-light));
  --raised:color-mix(in srgb,var(--baltic-light) 9%,var(--gray-light));
  --raised-2:color-mix(in srgb,var(--baltic-light) 24%,var(--gray-light));
  --chrome:color-mix(in srgb,var(--cream) 92%,var(--gray-dark));
  --line:color-mix(in srgb,var(--baltic-darkest) 15%,transparent);
  --line-strong:color-mix(in srgb,var(--baltic-darkest) 34%,transparent);
  --text:var(--black);
  --muted:color-mix(in srgb,var(--black) 62%,var(--gray-light));
  --shadow:color-mix(in srgb,var(--baltic-darkest) 38%,transparent);
  --accent:var(--baltic-mid); --on-accent:var(--gray-light);
  --accent-strong:var(--baltic-darkest); --on-strong:var(--gray-light);
  --ok:var(--forest); --on-ok:var(--gray-light);
  --note:#6b5829; --on-note:var(--gray-light);
  --warn:#8b5502; --danger:#b7191c; --on-danger:var(--gray-light);
  --select:var(--baltic-darkest); --select-halo:var(--yellow); --select-wash:color-mix(in srgb,var(--yellow) 24%,transparent);
  /* data palette: eight label colors in a fixed order, then neutral */
  --c1:#008ca7; --c2:#db6b04; --c3:#7444b4; --c4:#2f9f3d; --c5:#a62b6d; --c6:#ae7c02; --c7:#0161bd; --c8:#b02a2d; --c-other:#7b7876;
  --k1:#FCF9F6; --k2:#FCF9F6; --k3:#FCF9F6; --k4:#FCF9F6; --k5:#FCF9F6; --k6:#FCF9F6; --k7:#FCF9F6; --k8:#FCF9F6; --k-other:#FCF9F6;
  /* one-hue scale for amounts; two-arm scale for vector values */
  --h0:color-mix(in srgb,var(--black) 7%,var(--gray-light)); --h1:#bde7ef; --h2:#73c6d9; --h3:#239abc; --h4:#064163;
  --on-h3:var(--black); --on-h4:var(--gray-light); --seq:#0f86ad; --on-seq:var(--black);
  --dv-mid:#F1EBDD; --dv-n1:#73c6d9; --dv-n2:#0f86ad; --dv-n3:#002B43; --dv-p1:#ebb16c; --dv-p2:#cf6f19; --dv-p3:#7c350e;
  /* basemap */
  --m-sea:color-mix(in srgb,var(--baltic-light) 24%,var(--gray-light));
  --m-land:color-mix(in srgb,var(--cream) 45%,var(--gray-light));
  --m-b0:color-mix(in srgb,var(--baltic-darkest) 46%,transparent);
  --m-b1:color-mix(in srgb,var(--baltic-darkest) 30%,transparent);
  --m-b2:color-mix(in srgb,var(--baltic-darkest) 17%,transparent);
  --m-river:color-mix(in srgb,var(--baltic-mid) 55%,var(--baltic-light));
  --m-road:color-mix(in srgb,var(--gray-dark) 55%,transparent);
  --m-road2:color-mix(in srgb,var(--gray-dark) 28%,transparent);
  color-scheme:light;
}
```

### Dark

```css
:root[data-theme="dark"]{
  /* dark theme: Baltic Darkest surfaces, Light Gray ink */
  --ground:var(--baltic-darkest);
  --deep:color-mix(in srgb,var(--baltic-darkest) 56%,var(--black));
  --raised:color-mix(in srgb,var(--baltic-darkest) 92%,var(--baltic-light));
  --raised-2:color-mix(in srgb,var(--baltic-darkest) 85%,var(--baltic-light));
  --chrome:color-mix(in srgb,var(--baltic-darkest) 39%,var(--black));
  --line:color-mix(in srgb,var(--baltic-light) 15%,transparent);
  --line-strong:color-mix(in srgb,var(--baltic-light) 32%,transparent);
  --text:var(--gray-light);
  --muted:color-mix(in srgb,var(--gray-light) 66%,var(--baltic-darkest));
  --shadow:var(--black);
  --accent:var(--baltic-light); --on-accent:var(--baltic-darkest);
  --accent-strong:var(--baltic-mid); --on-strong:var(--gray-light);
  --ok:var(--forest-light); --on-ok:var(--baltic-darkest);
  --note:var(--cream); --on-note:var(--baltic-darkest);
  --warn:#f1ba4b; --danger:#fd736d; --on-danger:var(--baltic-darkest);
  --select:var(--yellow); --select-halo:transparent; --select-wash:color-mix(in srgb,var(--yellow) 7%,transparent);
  --c1:#06b1c0; --c2:#c16302; --c3:#ac85eb; --c4:#6bb251; --c5:#c1558a; --c6:#c19600; --c7:#2784d5; --c8:#ca5551; --c-other:#7d93a0;
  --k1:#002B43; --k2:#FCF9F6; --k3:#002B43; --k4:#002B43; --k5:#FCF9F6; --k6:#002B43; --k7:#FCF9F6; --k8:#FCF9F6; --k-other:#002B43;
  --h0:var(--raised-2); --h1:#0f617d; --h2:#1488a2; --h3:#41b7c7; --h4:#8FE3E8;
  --on-h3:var(--baltic-darkest); --on-h4:var(--baltic-darkest); --seq:#8FE3E8; --on-seq:var(--baltic-darkest);
  --dv-mid:#0B212E; --dv-n1:#075378; --dv-n2:#1794b5; --dv-n3:#8FE3E8; --dv-p1:#80421a; --dv-p2:#ca7322; --dv-p3:#f8bf6c;
  --m-sea:color-mix(in srgb,var(--baltic-darkest) 56%,var(--black));
  --m-land:color-mix(in srgb,var(--baltic-darkest) 96%,var(--baltic-light));
  --m-b0:color-mix(in srgb,var(--baltic-light) 40%,transparent);
  --m-b1:color-mix(in srgb,var(--baltic-light) 25%,transparent);
  --m-b2:color-mix(in srgb,var(--baltic-light) 14%,transparent);
  --m-river:color-mix(in srgb,var(--baltic-mid) 78%,var(--baltic-light));
  --m-road:color-mix(in srgb,var(--cream) 42%,transparent);
  --m-road2:color-mix(in srgb,var(--cream) 20%,transparent);
  color-scheme:dark;
}
```

## NVL caption contrast (issue #123)

NVL 2.1.2 draws node captions itself and does not use the label inks (`--k1` to `--k-other`). For each node fill it picks whichever of its own two caption colours, near-black `#1A1B1D` or white `#FFFFFF`, has the higher contrast (`textColorForBackground` in `@neo4j-nvl/base`). The page passes only the fill, so the caption colour is NVL's, not the theme's. The table gives the colour NVL picks on each label fill and the WCAG 2 contrast ratio, to one decimal. `crates/relatitor/src/theme/token_tests.rs` computes these and fails if they change.

| Slot | Dark fill | NVL caption | Ratio | Design ink | Light fill | NVL caption | Ratio | Design ink |
|---|---|---|---|---|---|---|---|---|
| 1 | `#06b1c0` | `#1A1B1D` | 6.6 | `#002B43` | `#008ca7` | `#1A1B1D` | 4.4 | `#FCF9F6` |
| 2 | `#c16302` | `#FFFFFF` | 4.2 | `#FCF9F6` | `#db6b04` | `#1A1B1D` | 5.0 | `#FCF9F6` |
| 3 | `#ac85eb` | `#1A1B1D` | 6.0 | `#002B43` | `#7444b4` | `#FFFFFF` | 6.5 | `#FCF9F6` |
| 4 | `#6bb251` | `#1A1B1D` | 6.7 | `#002B43` | `#2f9f3d` | `#1A1B1D` | 5.0 | `#FCF9F6` |
| 5 | `#c1558a` | `#FFFFFF` | 4.3 | `#FCF9F6` | `#a62b6d` | `#FFFFFF` | 6.6 | `#FCF9F6` |
| 6 | `#c19600` | `#1A1B1D` | 6.3 | `#002B43` | `#ae7c02` | `#1A1B1D` | 4.7 | `#FCF9F6` |
| 7 | `#2784d5` | `#1A1B1D` | 4.4 | `#FCF9F6` | `#0161bd` | `#FFFFFF` | 6.1 | `#FCF9F6` |
| 8 | `#ca5551` | `#FFFFFF` | 4.3 | `#FCF9F6` | `#b02a2d` | `#FFFFFF` | 6.5 | `#FCF9F6` |
| Neutral | `#7d93a0` | `#1A1B1D` | 5.4 | `#002B43` | `#7b7876` | `#FFFFFF` | 4.4 | `#FCF9F6` |

Below 4.5 to 1 (WCAG AA for body text): slots 2, 5, 7 and 8 in dark, and slot 1 and the neutral in light. No slot falls below 3 to 1 (AA for large text) in either theme; the lowest is 4.2, slot 2 in dark.

NVL's choice also differs from the design ink on five fills: slot 7 in dark, and slots 1, 2, 4 and 6 in light, where NVL draws near-black and the design ink is cream. Captions on the graph therefore do not always match the label colours drawn elsewhere, such as legend pills. #30 uses this result: the label fills are unchanged, and the slots below 4.5 to 1 stay as recorded above.

### Amounts

A label coloured by a number (issue #30) draws its nodes in the amounts scale, `--h1` to `--h4`, one step each. NVL picks the caption colour on these fills too.

| Step | Dark fill | NVL caption | Ratio | Light fill | NVL caption | Ratio |
|---|---|---|---|---|---|---|
| 1 | `#0f617d` | `#FFFFFF` | 6.9 | `#bde7ef` | `#1A1B1D` | 13.0 |
| 2 | `#1488a2` | `#1A1B1D` | 4.2 | `#73c6d9` | `#1A1B1D` | 8.9 |
| 3 | `#41b7c7` | `#1A1B1D` | 7.2 | `#239abc` | `#1A1B1D` | 5.3 |
| 4 | `#8fe3e8` | `#1A1B1D` | 11.8 | `#064163` | `#FFFFFF` | 10.8 |

Below 4.5 to 1: step 2 in dark. None falls below 3 to 1 in either theme. `crates/relatitor/src/theme/token_tests.rs` checks this table's numbers.

The date picker (issue #44) fills each day with data with its step of the amounts scale and draws the day's number in `--text` on `--h1` and `--h2`, in `--on-h3` on `--h3` and in `--on-h4` on `--h4`. A day with no data has no fill, a `--line` outline and its number in `--muted`. Every step reaches 3 to 1 in both themes, and 4.5 to 1 except `--h2` in dark, where `--text` gives about 3.9 and `--on-h3` about 3.5; the picker keeps `--text` there and draws the number of the two strong steps semibold. `token_tests.rs` checks these.
