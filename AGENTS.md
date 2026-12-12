# AGENTS.md

Guidance for coding agents, and for people, working in this repository.

## What this is

Relatitor is a desktop and web workbench for [Relate](https://relatedb.ai), an embedded openCypher graph database. It is written in Rust with GPUI. It opens one database to explore, query and edit it, and it manages every Relate database on a device as a fleet.

## Where things stand

The design is finished and approved (Draft 6, 11 Dec 2026). M0 Foundations is built: the workspace, CI on three platforms, engine sessions and typed results, settings, the theme, fonts and icons, base components, the app shell, and the graph surface with its typed bridge and keyboard scoping. M1 is next. The build plan is in GitHub milestones M0 to M6 and their issues. The graph surface prototype is still in `spikes/nvl-gpui-desktop`.

## Read before you write

1. The issue you were given. It states the goal, the scope, what is out of scope and the acceptance criteria.
2. Every ADR the issue names, in `docs/adr/ADR/`. An accepted ADR is a constraint.
3. The design sections the issue names, in `docs/design/`. For how a screen looks, open `design/relatitor-design-brief/index.html` in a browser. Where the two differ, `docs/design/` and the ADRs win.
4. `docs/architecture.md` for where code belongs.

## Layout

```
AGENTS.md                 this file
README.md
Cargo.toml                the workspace; gpui is pinned here (ADR-0003)
rust-toolchain.toml       Rust 1.100.1
rustfmt.toml, clippy.toml formatting and lint settings
assets/
  brand/                  the Relate logo and app icon the app uses; not Apache-licensed (ADR-0044)
  fonts/                  Public Sans and Fira Code, embedded in the app; SIL OFL 1.1, see its README
  icons/                  the icon set: stroke SVGs on a 24 px grid, drawn in the text colour
crates/
  relatitor/              the GPUI app (binary): src/shell, src/ui, src/graph, src/theme; web/ is the graph surface page
  relatitor-core/         logic with no UI dependency (library, ADR-0004): engine, session, result, settings, graph bridge
docs/
  architecture.md         crates, layers, the bridge, the Ask loop
  adr/                    decision records: a Relate markdown vault
    ADR/NNNN-slug.md      one decision each
    Area/                 the areas decisions belong to
  design/
    screens.md            every screen, in words
    tokens.md             colours, themes, fonts
    basemap.md            Natural Earth layers, zooms, tiers
    user-stories.md       stories by id
    cli-map.md            Relate command to app feature
design/
  relatitor-design-brief/ the illustrated brief: one HTML page of mockups, both themes
fixtures/
  src/                    Cypher and ontology sources of the test fixtures
  out/                    built fixtures (ignored by git)
scripts/
  build-fixtures.sh       builds fixtures/out with the relate CLI
spikes/
  nvl-gpui-desktop/       the graph surface prototype (GPUI + wry + NVL)
LICENSE                   Apache 2.0
```

The spike is not a workspace member. It keeps its own `Cargo.toml`, `Cargo.lock` and toolchain file, and builds from its own folder.

## Working an issue

- One issue per pull request. Name the issue in the description with `Closes #N`.
- Stay inside the issue's scope. If the work needs something the issue excludes, stop and say so in the pull request or the issue.
- Meet every acceptance criterion, or state which one you did not meet and why.
- Add tests with the change. Core logic gets unit tests. Anything visible is checked in both themes.
- Report what you ran and what happened. If a test fails or a step was skipped, say so.

## Rules that come from decisions

- **Decisions.** Do not contradict an accepted ADR. If one is wrong or out of date, propose a new ADR that supersedes it, as its own pull request. See `docs/adr/README.md` for the format. Take the next free number and never reuse one.
- **The ADR vault is read-only to tools.** Query it with `--read-only`. Never open it for writing, so that Relate does not write a manifest into it. Add or change ADRs by editing markdown files.
- **Crate boundary.** `relatitor-core` has no dependency on GPUI or any windowing crate (ADR-0004). UI code never builds Cypher strings. It asks the core.
- **Cypher.** Values always go in as parameters, never by string interpolation.
- **Read-only by default.** A database opens as a read-only snapshot. Only edit mode takes the writer lease (ADR-0006). Listing databases never opens them.
- **The graph surface.** Rust owns the graph and the page is a view (ADR-0009). Bindings for plain keys are scoped to GPUI focus (ADR-0010).
- **Colour.** Components use role tokens, never a brand colour or a hex value (ADR-0016). Label colours come from the eight slots in order (ADR-0017). Status colours carry an icon or a word.
- **Serve.** Bind to loopback. Never expose unauthenticated Bolt beyond loopback (ADR-0040).
- **AI features.** Only schema and ontology go to a model by default (ADR-0033). API keys live in the system keychain and never in a file or a log (ADR-0034).
- **Every action maps to Relate** (ADR-0007). If you add an action, add its row to `docs/design/cli-map.md`.

## Toolchain

- Rust 1.100.1, pinned by `rust-toolchain.toml`. gpui 0.3.0 does not build on Rust 1.97.
- gpui 0.3.0, wry 0.58.2, NVL 2.1.2. Do not upgrade these in passing (ADR-0003).
- Node and npm, only to build the graph surface web bundle.
- The `relate` CLI, to query the ADR vault and to build test fixtures. Check `relate --version` first. The design was verified against v1.6.0.

## Commands

The workspace, from the repository root:

```sh
(cd crates/relatitor/web && npm ci && npm run build)  # the graph surface web bundle; needed before any cargo build on macOS
(cd crates/relatitor/web && npm test)                  # the page's half of the bridge schema check
cargo build --workspace                                # build both crates
cargo test --workspace                                 # unit tests and the UI-dependency check
cargo clippy --workspace --all-targets -- -D warnings  # lint; any warning fails
cargo fmt --all --check                                # formatting; `cargo fmt --all` to fix
cargo run -p relatitor                                 # open the app window
cargo run -p relatitor -- --gallery                    # the theme gallery: every token as a swatch
cargo run -p relatitor -- --theme dark                 # pin a theme for this run (auto, dark, light)
cargo run -p relatitor -- --selftest                   # graph surface self-test, macOS GUI session only: prints SELFTEST PASS, exits 0
cargo test -p relatitor --test graph_selftest -- --ignored --test-threads=1  # the same, as a test
cargo run -p relatitor -- --key-probe                  # keyboard probe: what GPUI and the graph page each receive (ADR-0010)
cargo run -p relatitor -- --popup-probe                # popups over the graph (ADR-0011), macOS GUI session only: prints PROBE lines, exits 0
cargo run -p relatitor -- --popup-probe-manual         # the same window for a person to drive; logs which side got each click and key
```

The graph surface page lives in `crates/relatitor/web/`. npm fetches the pinned NVL packages and esbuild, and `npm run build` writes `web/dist/index.html` and `web/dist/nvl-bundle.js`, which `build.rs` embeds on macOS. The bundle, `dist/` and `node_modules/` are never committed. On macOS, `build.rs` stops the build with a message if the bundle is missing; rebuild it after changing `web/src/`. Windows and Linux do not host the graph surface yet: they build a labelled placeholder and need no bundle. The self-test opens a window, so it does not run in CI. Its exit codes are listed in `crates/relatitor/src/graph/selftest.rs`.

The bridge messages between Rust and the page are defined twice, as serde types in `crates/relatitor-core/src/graph/bridge.rs` and as TypeScript types in `crates/relatitor/web/src/bridge.ts`, with a version number the page reports at ready. `web/test/bridge-samples.json` holds one sample of every message, written by Rust: `cargo test` fails when it is out of date, and `npm test` fails when the TypeScript schema does not match it. After changing a message on purpose, change both files, bump `BRIDGE_VERSION` in both, then run `RELATITOR_BLESS=1 cargo test -p relatitor --test bridge_schema` and `npm test`.

Colours come only from `crates/relatitor/src/theme/`. `crates/relatitor/tests/colour_literals.rs` fails if a hex colour or a `rgb(`, `rgba(` or `hsla(` call appears anywhere else in the app crate (ADR-0016).

CI (`.github/workflows/ci.yml`) builds the web bundle on macOS, then runs the format, clippy, build and test commands on macOS, Windows and Linux for every pull request, with the toolchain from `rust-toolchain.toml`. The `relate` CLI is not installed there, so a test that needs a fixture must skip with a clear message when the CLI is missing.

`cargo test` includes `crates/relatitor-core/tests/no_ui_dependencies.rs`. It runs `cargo tree` on the core crate and fails if gpui, wry or a windowing crate appears in its dependency tree (ADR-0004).

The prototype:

```sh
cd spikes/nvl-gpui-desktop
cd web && npm ci && npm run build && cd ..
cargo run                  # macOS, native host
cargo run -- --selftest    # prints SELFTEST PASS and exits 0
```

The decision log:

```sh
relate query "MATCH (a:ADR) RETURN a.id, a.title, a.status ORDER BY a.number" -d docs/adr --read-only
```

## Data

- Sample databases are not in the repository. Tests use small fixtures that a script builds with the `relate` CLI : run `scripts/build-fixtures.sh`, and see `fixtures/README.md` for what each fixture holds and how tests find them.
- Never write to a database you did not create for the test. Copy it first.
- Never commit a database or an API key.
- Brand files: only those in `assets/brand/` are committed (ADR-0044). Do not edit them, and do not add other files from the brand kit.

## What is not in the repository

- The NVL bundle. It is fetched by npm at build time. NVL's licence allows use only with Neo4j products, and Neo4j has given permission for its use in Relatitor. That permission does not extend to other projects.
- The Relate brand kit. Only the logo and app icon files the app needs are committed, in `assets/brand/` (ADR-0044). The rest of the kit, including the mascot, is not. The Apache 2.0 licence does not cover the Relate name, logo or mascot (ADR-0043), and `assets/brand/README.md` gives the usage rules.
- Natural Earth source downloads. The build script fetches them (see the basemap issues in M2).
