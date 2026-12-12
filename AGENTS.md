# AGENTS.md

Guidance for coding agents, and for people, working in this repository.

## What this is

Relatitor is a desktop and web workbench for [Relate](https://relatedb.ai), an embedded openCypher graph database. It is written in Rust with GPUI. It opens one database to explore, query and edit it, and it manages every Relate database on a device as a fleet.

## Where things stand

The design is finished and approved (Draft 6, 11 Dec 2026). M0 Foundations is built: the workspace, CI on three platforms, test fixtures, engine sessions and typed results, settings, the theme, fonts and icons, base components, the app shell, and the graph surface with its typed bridge and keyboard scoping. M1 is in progress, and is verified on macOS only; the Windows graph host and Windows packaging are in M2 (ADR-0050). The build plan is in GitHub milestones M0 to M6 and their issues.

What the app does today: it opens the shell with a status bar along the bottom with the engine version (ADR-0049); the tabs not built yet (Explore, Ask, Ontology, Operate) and fleet home show empty states that name the milestone each arrives in. Settings live in a Relate store, `settings.rl` (ADR-0051). Vector pictures exist and are shown in the gallery. The Overview tab shows headline counts and the catalog (issue #18). The Schema tab lists every property of each label and relationship type and profiles one on request (issue #20). The Query tab has the Cypher editor (issue #21) with completion from the schema (issue #22), and runs, explains and profiles statements under visible guardrails, with a Params panel (issue #23); its namespace pill lists the store's namespaces and holds a read-only viewer of the engine settings (issue #35); its results show in the Graph, Table, Plan and Raw views (issues #24, #25, #27, #28). It keeps a history per database in the settings store, listed in the Query sidebar with search and Clear, and a result can be pinned into a tab of its own (issue #29); parameter values are kept in the history only with the Settings switch, off by default. It opens a Relate database read-only, as a snapshot, by the open dialog (⌘O, or the Open… button on the home screen), by dropping a folder or a `.rl` file on the window, from a path on the command line, and from the recents on the home screen (issue #17). Recents are kept in the settings store; those whose path is gone are dropped when the list loads. A directory store can switch to following its writer live from the mode pill. ⌘K (Ctrl+K on Windows and Linux) opens the command palette under the title-bar search field: every registered action, the open databases, the recents, and the labels and saved queries of the database showing; Settings ends with the keyboard shortcuts, drawn from the action registry (issue #36). Several databases can be open at once, each with its own tab, selection and graph surface (issue #130). The database name in the header opens a menu to switch between them or close one (issue #166). A debug build can also open stores, run statements and put the window into other states from `RELATITOR_SHELL_START` (see the table below). The Query tab no longer shows a sample graph unless that variable asks for it. The graph surface is hosted on macOS only. Windows and Linux build and pass the tests in CI and draw a labelled placeholder where the graph goes; the app has not been run on them.

Work left open by M0 is in issues #119 (what is left of the hands-on input pass on macOS) and #120 (copy, paste and undo in in-page text fields). `docs/architecture.md`, "Not yet confirmed", lists what is still unproven.

The graph surface prototype is still in `spikes/nvl-gpui-desktop`, as a record. The app's graph surface is in `crates/relatitor/src/graph/` and `crates/relatitor/web/`.

## Read before you write

1. The issue you were given. It states the goal, the scope, what is out of scope and the acceptance criteria.
2. Every ADR the issue names, in `docs/adr/ADR/`. An accepted ADR is a constraint.
3. The design sections the issue names, in `docs/design/`. For how a screen looks, open `design/relatitor-design-brief/index.html` in a browser. Where the two differ, `docs/design/` and the ADRs win.
4. `docs/architecture.md` for where code belongs.

## Layout

```
AGENTS.md                 this file
CLAUDE.md                 points to this file
CONTRIBUTING.md           the workflow in short
README.md
Cargo.toml                the workspace; gpui and wry are pinned here (ADR-0003)
rust-toolchain.toml       Rust 1.100.1
rustfmt.toml, clippy.toml formatting and lint settings
.github/
  workflows/ci.yml        CI on macOS, Windows and Linux
  workflows/release.yml   the macOS app bundle as an artifact: on a tag, by hand, and on packaging pull requests; on a tag also a draft release
  release-notes-template.md
  ISSUE_TEMPLATE/task.md  the issue template
assets/
  brand/                  the Relate logo and app icon; not Apache-licensed (ADR-0044)
  fonts/                  Public Sans and Fira Code, embedded in the app; SIL OFL 1.1, see its README
  geo/                    a 2-degree land mask derived from Natural Earth, for point locators; see its README
  icons/                  the icon set: stroke SVGs on a 24 px grid, drawn in the text colour
crates/
  relatitor/              the GPUI app (binary)
    src/shell/            the main window's frame: title bar, rail, header, tabs, panels
    src/ui/               shared components (buttons, pills, tabs, inputs, rows, popovers)
    src/graph/            the graph surface: web view host, bridge, keys, self-test, key probe
    src/theme/            role tokens, dark and light; the only place colours are written
    src/gallery.rs        the theme and component gallery (--gallery)
    src/popup_probe.rs    the popup spike, kept as a debug mode (--popup-probe)
    src/settings_dir.rs   the settings folder for the run (--settings-dir, RELATITOR_SETTINGS_DIR)
    examples/app_icon.rs  renders the app icon into a macOS iconset, for the bundle
    web/                  the graph surface page: NVL, bridge.ts, the schema test
    tests/                bridge schema, colour literals, graph self-test (ignored by default)
  relatitor-core/         logic with no UI dependency (library, ADR-0004)
    src/engine.rs, engine/   the Relate engine behind a trait; engine/convert.rs reads engine results
    src/cypher.rs, cypher/   Cypher for the editor: the highlighting tokenizer, bracket matching, error positions
    src/session.rs, session/ open a store, run and explain statements on a session thread
    src/result.rs, result/   the typed result model: values, result sets, plans, notifications
    src/settings/            the settings store (settings.rl, its graph model, migrations, writer thread), and the keychain for secrets
    src/graph/               the graph model Rust owns, and the bridge messages
    src/shell.rs, shell/     the shell's route and layout, and the command palette's ranking, without UI
    tests/                engine spike, sessions, results, settings, fixtures, the UI-dependency check
docs/
  architecture.md         crates, layers, the bridge, the Ask loop
  adr/                    decision records: a Relate markdown vault
    ADR/NNNN-slug.md      one decision each
    Area/                 the areas decisions belong to
  release.md              how the macOS bundle is built, signed and released; the secret names
  design/
    screens.md            every screen, in words
    tokens.md             colours, themes, fonts
    basemap.md            Natural Earth layers, zooms, tiers
    user-stories.md       stories by id
    cli-map.md            Relate command to app feature
design/
  relatitor-design-brief/ the illustrated brief: one HTML page of mockups, both themes
fixtures/
  README.md               what each fixture holds, and how tests find them
  src/                    Cypher and ontology sources of the test fixtures
  out/                    built fixtures (ignored by git)
packaging/
  macos/                  the Info.plist template and signing entitlements of the app bundle
scripts/
  build-fixtures.sh       builds fixtures/out with the embedded engine
  derive-land-mask.py     derives assets/geo/land-mask.txt from Natural Earth countries
  package-macos.sh        builds dist/Relatitor.app and its zip (docs/release.md)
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
- **Cypher.** Values always go in as parameters, never by string interpolation. Text copied for the person to paste elsewhere (the inspector's Copy Cypher) may carry an integer element id that the core formats; every statement the app runs still takes values as parameters.
- **Read-only by default.** A database opens as a read-only snapshot. Only edit mode takes the writer lease (ADR-0006). Listing databases never opens them.
- **The graph surface.** Rust owns the graph and the page is a view (ADR-0009). Bindings for plain keys are scoped to GPUI focus (ADR-0010). One graph surface per open database, shared by its tabs; closing the database drops it (ADR-0047).
- **Colour.** Components use role tokens, never a brand colour or a hex value (ADR-0016). Label colours come from the eight slots in order (ADR-0017). Status colours carry an icon or a word.
- **Serve.** Bind to loopback. Never expose unauthenticated Bolt beyond loopback (ADR-0040).
- **AI features.** Only schema and ontology go to a model by default (ADR-0033). API keys live in the system keychain and never in a file or a log (ADR-0034).
- **Every action maps to Relate** (ADR-0007). If you add an action, add its row to `docs/design/cli-map.md`.
- **Actions.** An issue that adds an action registers it in `crates/relatitor/src/shell/registry.rs` (its own provider function, one line in `PROVIDERS`) and adds its row to `docs/design/cli-map.md` in the same pull request (ADR-0050). An action that runs nothing in Relate goes in the app-only table at the end of that file; a test fails if a registered action has no row. Plain-key shortcuts need a key context, and registration rejects one without (ADR-0010). Key bindings come from the registry, not from a hand-written list.
- **Engine crates.** `relate`, `relate-storage` and `relate-model` are pinned to `=1.6.0` and move together. An engine upgrade is its own pull request: it updates `ENGINE_VERSION` by hand and re-runs the tests that match engine message text (ADR-0045).
- **Features with no engine crate.** Serve, import, Neo4j pull and push, extensions, and the upgrade and skill checks run the installed `relate` CLI as a subprocess, behind a small trait in the core (ADR-0046). Check `relate --version` against the engine version and report a mismatch. Read only machine output (`--json`, `--mode envelope`), never screen text. Pass values as arguments, never interpolated. Serve binds to loopback only.
- **Settings.** Everything the app keeps about itself is in one Relate store, `settings.rl` in the settings folder, through `relatitor_core::settings::SettingsStore` (ADR-0051). No JSON settings file is read or written. New settings data is added to its graph model and migration chain in `crates/relatitor-core/src/settings/`, with statements as constants and values as parameters. Never put a secret in it (ADR-0034).
- **Guardrails.** The row limit is a display limit ("Show first N rows"); never present it as protection. A statement timeout is always on; the user can change its length, not remove it (ADR-0048).

## Toolchain

- Rust 1.100.1, pinned by `rust-toolchain.toml`. gpui 0.3.0 does not build on Rust 1.97.
- gpui 0.3.0, wry 0.58.2, NVL 2.1.2. Do not upgrade these in passing (ADR-0003).
- The Relate engine crates, `=1.6.0` (ADR-0045), in `crates/relatitor-core/Cargo.toml`.
- Node and npm, only to build the graph surface web bundle and run its tests. CI uses Node 22. npm fetches TypeScript and esbuild, pinned in `crates/relatitor/web/package.json`.
- The `relate` CLI, to query the ADR vault and for the fixture checks that compare with it. The fixtures themselves are built with the embedded engine. Check `relate --version` first. The design was verified against v1.6.0.

## Commands

The workspace, from the repository root:

```sh
(cd crates/relatitor/web && npm ci && npm run build)  # the graph surface web bundle; needed before any cargo build on macOS
(cd crates/relatitor/web && npm test)                  # the page's half of the bridge schema check: tsc, then node --test
cargo build --workspace                                # build both crates
cargo test --workspace                                 # unit tests, the bridge and colour checks, the UI-dependency check
cargo clippy --workspace --all-targets -- -D warnings  # lint; any warning fails
cargo fmt --all --check                                # formatting; `cargo fmt --all` to fix
scripts/build-fixtures.sh                              # build the test fixtures with the embedded engine; no relate CLI needed (fixtures/README.md)
cargo run -p relatitor                                 # open the app window
cargo run -p relatitor -- PATH                         # open the store at PATH (a folder or a .rl file) read-only in the main window
cargo run -p relatitor -- --theme dark                 # pin a theme for this run (auto, dark, light); the saved choice is unchanged
cargo run -p relatitor -- --gallery                    # the gallery: tokens, label colours, type, icons and every component
cargo run -p relatitor -- --gallery buttons            # one gallery section; an unknown name lists the sections
scripts/package-macos.sh                               # macOS: dist/Relatitor.app and its zip, signed ad-hoc unless the signing variables are set (docs/release.md)
cargo run -p relatitor -- --settings-dir /tmp/rt-settings   # keep settings in a temporary folder; manual checks and agent runs always do this
```

Manual checks and agent runs always pass `--settings-dir` with a temporary folder, so that they never change the real settings. The self-test, `--key-probe`, `--popup-probe` and `--gallery` accept it too. The folder is created if it is missing, a relative path is taken from the current folder, and the app prints the folder it uses once to standard error at start.

Debug modes. Each needs a macOS GUI session with the screen unlocked; off macOS the self-test and the popup probe print a FAIL line and exit 1.

```sh
cargo run -p relatitor -- --selftest                   # graph surface self-test: prints SELFTEST lines, then SELFTEST PASS, exits 0
cargo run -p relatitor -- --selftest --selftest-timeout 8 --selftest-sabotage  # must time out: exit 2
cargo test -p relatitor --test graph_selftest -- --ignored --test-threads=1  # both runs above, as tests
cargo run -p relatitor -- --key-probe                  # keyboard probe for a person: what GPUI and the graph page each receive (ADR-0010)
cargo run -p relatitor -- --popup-probe                # popups over the graph (ADR-0011): prints PROBE lines, ends with DONE, exits 0
cargo run -p relatitor -- --popup-probe --popup-probe-shots DIR  # the same, saving captures of the probe window to DIR
cargo run -p relatitor -- --popup-probe-manual         # the probe window for a person to drive; logs which side got each click and key
```

`--selftest-allow-drag-fallback` makes the self-test accept NVL's API fallback when the real drag handler does not fire. A bad argument prints the full usage and exits 2.

The self-test and the popup probe drive the window with events made inside the app, not with a real keyboard or pointer. The self-test's keyboard stages need its window to be the key window, so before any stage it activates the app and waits up to 3 s for its window to become key; another app in front at the start is fine. If another app takes the front during the run, the self-test takes it back, up to three times. With the screen locked, or the session not on the console, it stops at once with exit 12 and opens no window; when the window cannot become key, or loses it a fourth time, it stops with exit 13 (issue #122). The popup probe exits 1 when it cannot run and 2 after 180 s. Its findings are reported, not judged: a finding that is not as needed still ends in exit 0, so read the `PROBE check` and `summary` lines.

Environment variables:

| Variable | Effect |
|---|---|
| `RELATITOR_SHELL_START=query,ask-panel` | Debug builds only. Words that put the main window into a state, for checking screens by eye without a pointer or keyboard (issues #17, #39, #244). They are separated by `,` and run in order, each after the last has finished; keywords are matched in any case, values are kept as written. Route: any tab title, `fleet`, `settings`, `ask-panel`. Databases: `open:<path>` opens that store read-only, shows it and waits until it has opened or failed (the rest of the word is the path, so a path with a comma cannot be given); `live` makes a directory store follow its writer; `database-menu` opens the menu of open databases; `sample` puts the sample graph into the Query tab of the database showing. Statements: `run:<statement>;`, `explain:<statement>;` and `profile:<statement>;` load the statement into the Query editor of the database showing and run it as Run, Explain or Profile does, under the same guardrails, timeout and safe mode, then wait for it to end; the statement runs up to the first `;` outside quotes (`'…'`, `"…"`, `` `…` ``), or to the end, so it may hold commas, and a `,` right after the `;` is skipped. The statement is used as written and joined with nothing. Query tab: `view:graph`, `view:table`, `view:plan`, `view:raw`; `select:node:<n>` and `select:rel:<n>` (the n-th node or relationship of the Query graph, from 0), `select:label:<Label>`, `select:type:<TYPE>`; `style` opens the style panel; `colour-by:<Label>:<property>` colours that label of the database showing by the property, as the style panel does, once its preferences are read; `schema-profile:<Label>:<property>` shows the Schema tab, filters it to the label and profiles that property, waits, and prints what the row found as `relatitor: start: schema profile found: …`; `expand` expands the selected node and waits; `hide:<Label>` hides a label; `layout:force` and `layout:hierarchy` lay the graph out as the Force and Hierarchy buttons do, and `layout:rerun` as Re-run layout does (the graph is fitted again once the layout settles); `pin` pins the result; `save:<name>` saves the editor's statement; `save-field` opens the Save name field, with its Keep parameter values switch, and saves nothing; `popover:namespace`, `popover:timeout`, `popover:safe-mode`, `popover:rows`; `safe-mode:on` and `safe-mode:off` set safe mode as its popover does, opening the store again, and wait. Elsewhere: `open-palette`; `shortcuts` (Settings, at the shortcuts); `theme:dark`, `theme:light`, `theme:auto` (this run only); `wait:<seconds>` (decimals allowed, up to 60). `palette` checks the command palette over the graph (issue #36): five seconds after it runs it gives the graph page the keyboard, sends ⌘K in-process and prints `relatitor: palette check: page had the keyboard: …; … opened the palette: …`. Each step waits at most 30 s. Standard error gets `relatitor: start: window number <N>` first on macOS (for `screencapture -l`), `relatitor: start: not run: …` for each word that cannot be read, `relatitor: start: <n>/<total> <word>: done` (or `timed out`, or `skipped, <why>`) for each step, and `relatitor: start: all done`. For example `open:fixtures/out/basic,query,run:MATCH (p:Person) RETURN p, p.name LIMIT 5;view:table,select:node:0`. The core reads the words (`relatitor_core::shell::parse_start`); the app runs them (`crates/relatitor/src/shell/start.rs`). Nothing else is saved but what `save:` and `colour-by:` save, as the app's own controls do, and the layout as usual: use `--settings-dir` |
| `RELATITOR_GALLERY_MEASURE=1` | Debug builds only. The gallery's `lists` section starts "Measure scrolling" as soon as it is drawn, and prints `LISTS frame_ms p50=.. p95=.. max=..` when done |
| `RELATITOR_BLESS=1` | Rewrites `web/test/bridge-samples.json` when running `cargo test -p relatitor --test bridge_schema` |
| `RELATITOR_REQUIRE_FIXTURES=1` | A missing fixture fails a test instead of skipping it. CI sets it |
| `RELATITOR_REQUIRE_RELATE_CLI=1` | A missing `relate` CLI fails the checks that compare with the CLI instead of skipping them |
| `RELATITOR_SETTINGS_DIR=/tmp/rt-settings` | Keeps settings in this folder for the run, as `--settings-dir` does; the flag wins when both are given. An empty value is ignored |

The graph surface page lives in `crates/relatitor/web/`. npm fetches the pinned NVL packages and esbuild, and `npm run build` writes `web/dist/index.html` and `web/dist/nvl-bundle.js`, which `build.rs` embeds on macOS. The bundle, `dist/` and `node_modules/` are never committed. On macOS, `build.rs` stops the build with a message if the bundle is missing; rebuild it after changing `web/src/`. Windows and Linux do not host the graph surface yet: they build a labelled placeholder and need no bundle. The self-test opens a window, so it does not run in CI. Its exit codes are listed in `crates/relatitor/src/graph/selftest.rs`.

Running the app writes `settings.rl`, a single-file Relate store, in the settings folder. By default that is the platform config folder: `~/Library/Application Support/Relatitor/` on macOS, `$XDG_CONFIG_HOME/relatitor/` (by default `~/.config/relatitor/`) on Linux, `%APPDATA%\Relatitor\config\` on Windows. `--settings-dir <folder>` or `RELATITOR_SETTINGS_DIR` moves it to another folder for the run; both name a folder, never a file, and the keychain is not affected. The folder is chosen once at start (`crates/relatitor/src/settings_dir.rs`), and every path that reads or writes settings takes its store from there. The main window saves its position and panel sizes there when they change and on quit, and a theme chosen in Settings or the gallery is saved too. `--theme` is not saved. The store is read once before the first window opens; saves are queued and written on the store's own thread, which takes the writer lease only for each save. At start the app prints to standard error how long after launch the layout was known, and the store's notice if it could not be used: held by another process, written by a newer app or engine (left untouched, nothing saved), or damaged (moved aside as `settings.rl.corrupt-<seconds>`). The `relate` CLI can read the store with `--read-only` while the app is not saving. Tests do not write to the real folder: core tests use `SettingsStore::at` or `SettingsStore::open_with` on a temporary folder, and app tests use `theme::init_for_tests` and a shell with no settings store or one in a temporary folder. The ignored self-test runs the app binary, which reads the saved theme but saves nothing; `cargo test -p relatitor --test settings_dir -- --ignored --test-threads=1` runs it with the override and checks that the real folder is unchanged. If you run the main window without `--settings-dir`, it changes your own settings store.

Build output and git worktrees. Each worktree should have its own cargo target folder, which is what cargo does by default (`target/` in the worktree). A target folder shared between worktrees, through `CARGO_TARGET_DIR` or a `build.target-dir` setting, can link a crate built from another worktree. Tests then give wrong results, and tests that embed a path at compile time (`env!("CARGO_MANIFEST_DIR")`, used by the bridge schema, colour, fixture and font tests) fail once that worktree is removed. Use a target folder per worktree, or run `cargo clean -p relatitor-core -p relatitor` first.

The bridge messages between Rust and the page are defined twice, as serde types in `crates/relatitor-core/src/graph/bridge.rs` and as TypeScript types in `crates/relatitor/web/src/bridge.ts`, with a version number the page reports at ready. `web/test/bridge-samples.json` holds one sample of every message, written by Rust: `cargo test` fails when it is out of date, and `npm test` fails when the TypeScript schema does not match it. After changing a message on purpose, change both files, bump `BRIDGE_VERSION` in both, then run `RELATITOR_BLESS=1 cargo test -p relatitor --test bridge_schema` and `npm test`.

Colours come only from `crates/relatitor/src/theme/`. `crates/relatitor/tests/colour_literals.rs` fails if any of these appears anywhere else in the app crate (ADR-0016): a hex colour (`#` and six or eight digits, a `0x` integer of six or eight digits, or a whole string literal such as `"#fff"` or `"#0a6f"`); a `rgb(`, `rgba(` or `hsla(` call; or a call to one of gpui's named colours, such as `black()`, `white()`, `red()` or `transparent_black()`, outside comments and strings. Issue numbers such as #121 are not colours.

CI (`.github/workflows/ci.yml`) runs for every pull request and every push to `main`. On macOS it first builds the web bundle and runs `npm test`. Then, on macOS, Windows and Linux, it runs the format, clippy, build and test commands, with `--locked` and the toolchain from `rust-toolchain.toml`. Before the tests it builds the fixtures with the embedded engine (`cargo run -p relatitor-core --example build_fixtures`), and the tests run with `RELATITOR_REQUIRE_FIXTURES=1`, so fixture tests run on all three platforms and a missing fixture fails. The `relate` CLI is not installed there, so a check that needs the CLI must skip with a clear message when it is missing; anything else that must be covered builds its own store with the embedded engine. Nothing that opens a window runs in CI, and the app is never started on Windows or Linux.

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

- Sample databases are not in the repository. Tests use small fixtures that a script builds with the embedded engine: run `scripts/build-fixtures.sh`, and see `fixtures/README.md` for what each fixture holds and how tests find them.
- CI builds the fixtures the same way before the tests and requires them, so fixture tests run on macOS, Windows and Linux. Locally they skip with a message until you build the fixtures.
- Most core tests need no fixture: they build stores in a temporary folder or in memory.
- Never write to a database you did not create for the test. Copy it first.
- Never commit a database or an API key.
- Brand files: only those in `assets/brand/` are committed (ADR-0044). Do not edit them, and do not add other files from the brand kit.

## What is not in the repository

- The NVL bundle. It is fetched by npm at build time. NVL's licence allows use only with Neo4j products, and Neo4j has given permission for its use in Relatitor. That permission does not extend to other projects.
- The Relate brand kit. Only the logo and app icon files the app needs are committed, in `assets/brand/` (ADR-0044). The rest of the kit is not. The mascot appears only inside the published design brief, which is frozen at Draft 6, as inline SVG; the app never uses it (ADR-0044). The Apache 2.0 licence does not cover the Relate name, logo or mascot (ADR-0043), and `assets/brand/README.md` gives the usage rules.
- Natural Earth source downloads. A build script will fetch them; it is not written yet (see the basemap issues in M2).
- Built fixtures (`fixtures/out/`), the web bundle (`web/dist/`) and `node_modules/`. Each is built locally.
- The app bundle, its icon and its zip (`dist/`), made by `scripts/package-macos.sh`. Signing credentials are repository secrets that only the owner adds; never create, ask for or handle them (`docs/release.md`).
