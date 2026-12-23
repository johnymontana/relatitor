# Releasing Relatitor

How the macOS app bundle is built, signed and released (issues #38, #272). Windows packaging is issue #135 in the Windows milestone. The [experimental Linux tarball](linux.md) and [static browser viewer](../web/README.md) have separate build and verification steps.

## What a build is

`scripts/package-macos.sh` makes:

- `dist/Relatitor.app`: the release binary as `Contents/MacOS/relatitor`, the icon as `Contents/Resources/AppIcon.icns`, and `Contents/Info.plist` from `packaging/macos/Info.plist.in`.
- `dist/Relatitor-<version>-macos-<arch>.zip`: the bundle, zipped with `ditto`. `<arch>` is the build machine's (`arm64` on Apple silicon); there is no universal binary.

The binary embeds everything it needs: the Relate engine (ADR-0005), the graph surface page and NVL (ADR-0008), the fonts and the icons. It links only system libraries, and the script fails if it links anything else. Running the app requires neither Rust nor Node. The embedded engine handles local reads and edits. Some Operate features use a separate CLI.

The icon is rendered at build time from `assets/brand/relate-app-icon.svg` by `crates/relatitor/examples/app_icon.rs`, at 16 to 1024 px, and `iconutil` turns the set into `AppIcon.icns`. The artwork is only scaled (ADR-0044). Nothing the script writes is committed: `dist/` is ignored.

The bundle identifier is `io.github.johnymontana.relatitor`, the owner's choice (issue #156). It is set once, at the top of the script, and the script reads it back from the built `Info.plist` and fails if it differs. It must not change after the first signed release: macOS keys the saved window state, the app's preferences domain, Gatekeeper and notarisation records, and keychain access prompts to it. The settings folder (`Relatitor` in the platform config folder) and the keychain service name (`Relatitor`) do not depend on it.

The binary carries the commit it was built from (issue #461), so one alpha build can be told from the next: the first seven characters of the commit, with `-dirty` when tracked files had changes, or `unknown` when it was built without `git` or outside a repository, such as from a source archive. Settings → About shows it in the Build row. `crates/relatitor/build.rs` reads it with `git` and passes it to the compiler as `RELATITOR_BUILD_COMMIT`; it re-runs when the checked-out commit or the index changes, not on every edit, so a `-dirty` mark can lag an edit made after the last build script run.

## Building one locally

On macOS, with the Rust toolchain and Node:

```sh
scripts/package-macos.sh
```

Without the signing variables below it signs the bundle ad-hoc. That build runs on the machine that built it. On another Mac, Gatekeeper blocks a downloaded ad-hoc build the first time: try to open it, then choose Open Anyway in System Settings, Privacy & Security (on macOS 14 and earlier, right-click the app and choose Open).

## Testing Finder opening

The bundle built from this checkout registers `.rl` files as **Relate Database**. The published 0.3.0 and 0.3.1 alphas predate this change. In those versions use **Open…** or drop files on the window. Folder stores and Markdown vaults still open those ways in both builds.

Run `bash packaging/macos/test-bundle.sh` on macOS to check the rendered plist and the launch and cleanup logic with a stub executable. The release check starts the binary directly. Test Finder delivery separately with the installed bundle.

Use a disposable macOS account with an empty `~/Library/Application Support/Relatitor/` as its temporary settings folder. Copy [fixtures](../fixtures/README.md) such as `basic.rl` and `typed.rl` to a temporary folder. Repeat in light and dark appearances and record the macOS version and **Settings → About → Build**.

1. **Open With.** If another app is the default for `.rl`, verify it remains selected after installing and launching the new bundle. Control-click a copy and choose **Open With → Relatitor** to open it once. Check the default again. If Relatitor isn’t the default, choose **Get Info → Open with**, select Relatitor and click **Change All** in the test account only.
2. **App quit.** Quit Relatitor and double-click `basic.rl`. Check for one window showing that database on **Overview** with **Read-only · snapshot**.
3. **App running.** Choose **Edit** and stage a change on the copy without committing. Hide Relatitor, then double-click `typed.rl`. The same window should come forward with the second database on Overview as a read-only snapshot. Minimise it and reopen `basic.rl`. Check that the window returns, both databases are available and the first retains its tab and staged change. Discard the change.
4. **Several files.** Select several fresh copies including `Café #1 + 50%.RL` and use **Open With → Relatitor**. Check each appears once in the database menu. Also check a plain launch, ⌘O, drag and drop, and a path passed directly to the executable.

## Testing an alpha on another Mac

[Download Relatitor 0.3.1 Alpha for Apple silicon](https://github.com/johnymontana/relatitor/releases/download/v0.3.1/Relatitor-0.3.1-macos-arm64.zip) (ZIP, macOS 11 or later). The [published release notes](https://github.com/johnymontana/relatitor/releases/tag/v0.3.1) include the SHA-256 checksum. **Settings → About → Build** shows `d115d1f` for this download. A local build from `main` can show the same version number with a different commit. Check the [roadmap](../ROADMAP.md#which-build-has-it) for the differences.

**Before changing builds**, quit Relatitor and make a private copy of `~/Library/Application Support/Relatitor/settings.rl` if it exists. If you use a custom settings directory, back up the file there. It contains preferences, saved queries, history and local Fleet information. Back up databases separately before testing edits. To try the source build without migrating your usual settings, follow the [isolated launch instructions](../README.md#build-and-run-from-source).

**Settings compatibility.** Opening an older settings file with a newer build upgrades it automatically. The [migration chain](../crates/relatitor-core/src/settings/migrate.rs) preserves existing settings. A missing match or review starts empty.

| Build | Settings schema | What changes |
|---|---:|---|
| 0.3.0 and 0.3.1 downloads | 13 | Context names, ontology checks and evidence mappings. Moving between these two alphas needs no migration. |
| Source builds between the Compose and Since review merges | 14 | Accepted semantic matches for compositions. |
| `main` from PR #747 | 15 | Local review checkpoints and bounded sets of node IDs. An upgrade from 0.3.1 goes through both steps. |

**To roll back**, quit both versions. Set aside the upgraded file and restore the private copy made with the version you are returning to. For example, 0.3.1 uses defaults and leaves a schema 15 file untouched. It cannot save new preferences over that file. Restoring settings leaves committed database edits in place.

**Try Fleet on copies.** Check several databases, review their paths in **Search contexts…** and choose **Search locally**. Check coverage per database. Compare a source record and a task from different stores. Preview a clarification, then discard the staged group or commit both changes to the destination copy. The [tour](tour.md#add-a-linked-clarification) shows how to verify the result.

- **The Mac.** Apple silicon, macOS 11 or later. The zip holds an `arm64` binary only, and the bundle's `LSMinimumSystemVersion` is the minimum the release binary was built for, which the script reads from the binary (`11.0` with the pinned toolchain).
- **Opening it.** Unzip the download and move `Relatitor.app` to Applications. The published 0.3.1 app is signed with Developer ID and notarised. For an ad-hoc build, see [Building one locally](#building-one-locally).
- **Installed CLI.** Use `relate` 1.6.0 for Serve, CSV and Parquet import, Neo4j sync and command extensions. The app checks `PATH` and the usual install folders, including `~/.local/bin` (#460). The status bar compares the CLI version with the embedded engine (#88). Serve warns on a mismatch and allows only read-only service.
- **Optional AI.** Set a provider and model in Settings → AI provider. The app keeps API keys in the system keychain. Ask and Draft from data work with OpenAI or Anthropic. Search by meaning and the optional Compose suggestions in source builds use OpenAI embeddings. These requests can incur charges. Review the [data sent to each provider](model-client.md#what-leaves-the-device) before testing.
- **The log.** The app keeps its notices and the thread and source location of any panic in `relatitor.log` in the settings folder, `~/Library/Application Support/Relatitor/` (issue #462). Its path is shown in Settings, About. Check the file for private paths and messages from older builds before sending it with a report.
- **The build.** Settings, About shows the version and, in its Build row, the commit the build came from (issue #461), so two alpha builds of the same version can be told apart. Give both in a report.

## Testing the current source build

Use copies of the [example stores](agent-evidence.md) and an isolated settings folder. Packaged release builds still use the system keychain. Use a disposable account to isolate credentials. Record the build, OS and theme and repeat in both themes. These are checks for a future release candidate.

1. Open a copy of schema 13 settings in the candidate. Confirm the existing Fleet preferences survive. Mark one database reviewed and reopen the app with that same settings folder. Check the marker survives. Verify rollback with a separate copy of the original file.
2. In [Compose](tour.md#compose-stores), inspect the D-17 dispute and the single source for its owner. Save to a fresh path. Reopen the copy and check the stored provenance. The full field breakdown belongs to the temporary graph.
3. From [Search contexts](tour.md#fleet-in-the-source-build), check the affected task and open the original decision. Confirm the graph returns to the same review. Check the two retrieval events against their respective decisions. Preview a handoff and verify its exact contents before copying.
4. Use [Since review](tour.md#since-review) and the example’s optional write to inspect a newly observed node. Check that an unavailable store is reported. Keep copies separate from the [Finder launch checks](#testing-finder-opening).

## The release workflow

`.github/workflows/release.yml` has two jobs.

- **macOS app bundle** runs the script on a macOS runner. Before uploading the zip as the `relatitor-macos` artifact, it checks the finished bundle with `bash packaging/macos/check-bundle.sh dist/Relatitor.app --launch` (#200). This verifies the signature, system libraries and Finder declaration in `Contents/Info.plist`, starts the packaged executable with a temporary settings folder and fails if it exits within five seconds. The check stops the app and removes the folder. The job runs on every trigger and can only read the repository.
- **Draft release** runs only on a pushed tag `v*`, after the first job succeeds. It downloads the `relatitor-macos` artifact and creates a draft GitHub Release for the tag, with the zip attached and `.github/release-notes-template.md` as its text. When the version is below 1.0.0, or has a pre-release suffix (a `-`, as in `1.2.0-rc.1`), the release is a draft pre-release. It is the only job that can write to the repository's contents; the workflow's default is read-only. A draft is seen only by people with write access to the repository, and nothing is published until the owner presses Publish.

The workflow runs:

- on a pushed tag `v*`: the release build, then the draft release;
- by hand, from the Actions tab (workflow_dispatch): the artifact only;
- on a pull request that changes any of the paths below. Pull requests build only the unsigned macOS artifact.
  - `scripts/package-macos.sh`
  - `packaging/**`
  - `.github/workflows/release.yml`
  - `crates/relatitor/examples/app_icon.rs`
  - `crates/relatitor/build.rs`
  - `crates/relatitor/build/**`

The workflow never creates a tag, and never publishes a release.

## Secrets

The owner adds these as repository secrets (Settings, Secrets and variables, Actions). Nobody else creates, reads or handles them, and the workflow never prints them.

| Secret | What it is |
|---|---|
| `MACOS_CERTIFICATE_P12_BASE64` | The Developer ID Application certificate with its private key, exported as `.p12` and base64-encoded |
| `MACOS_CERTIFICATE_PASSWORD` | The password of that `.p12` |
| `MACOS_SIGNING_IDENTITY` | The identity `codesign -s` uses, as `security find-identity -v -p codesigning` lists it: `Developer ID Application: <name> (<team id>)` |
| `APPLE_ID` | The Apple ID `notarytool` submits with |
| `APPLE_TEAM_ID` | The developer team id |
| `APPLE_APP_SPECIFIC_PASSWORD` | An app-specific password for that Apple ID |

What each run does with them:

- **Certificate secret present, tag or manual run.** The certificate goes into a temporary keychain with a random password; the bundle is signed with the hardened runtime and a secure timestamp, with `packaging/macos/entitlements.plist` (empty so far). With the three Apple secrets too, it is notarised (`xcrun notarytool submit --wait`) and the ticket stapled. The keychain is deleted at the end, also when a step fails.
- **No certificate secret, or a pull request.** The bundle is signed ad-hoc and still uploaded. The script says so in its output.

The same variables work locally: `MACOS_SIGNING_IDENTITY` names an identity in your login keychain, and the three Apple variables turn on notarisation.

## Cutting a release

1. Write the release notes in `docs/releases/<version>.md`, including upgrade and rollback steps when the settings schema changes. See the [0.3.1 notes](releases/0.3.1.md) for an example. Bump `version` under `[workspace.package]` in `Cargo.toml`. Run `cargo build --workspace` and check that only the versions of `relatitor`, `relatitor-core` and `relatitor-web` change in `Cargo.lock`. Merge the change through a pull request.
2. The owner tags the merge commit `v<version>`, for example `v0.3.0`, and pushes the tag. The workflow fails if the tag does not match the workspace version.
3. The workflow builds the bundle, then the Draft release job creates a draft GitHub Release named `Relatitor <version>` for the tag, with the zip attached and the notes template as its text. A version below 1.0.0, or one with a pre-release suffix, is created as a draft pre-release.
4. Replace the template in the draft with the versioned notes. Check the Package summary for signing and notarisation and verify the attached zip. Add the build commit and the SHA-256 of that exact archive to the draft.
5. The owner reviews the draft and presses Publish when ready.
6. Verify the download. Update the README, [roadmap](../ROADMAP.md), [tour](tour.md), [feature inventory](../AGENTS.md#where-things-stand) and this guide with the released build and settings schema. Keep screenshots labelled with the build that produced them.

## The log file

The app saves its notices in `relatitor.log` in the settings folder, so a tester who opened the app from Finder can send it. On macOS that is `~/Library/Application Support/Relatitor/relatitor.log` (with `--settings-dir`, the folder named). Settings, About, under Log, shows the path with a Copy button. Each run starts with a line naming the time, the version, the build commit, the OS and the architecture. When the file is over 1 MiB at start it is renamed to `relatitor.log.1`, replacing an older one, and a new file starts. Notices can include paths to the settings folder and databases. For a panic, the log records only the thread name and source location (#471). The panic message can contain statement text, parameter values or secrets, so it stays on standard error. Older entries may still contain panic messages. The names, the size and the first line are provisional.

## Not covered

Auto-update, a DMG, a universal (Apple silicon and Intel) binary, Linux packages and Windows packaging (issue #135).
