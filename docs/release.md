# Releasing Relatitor

How the macOS app bundle is built, signed and released (issues #38, #272). Windows packaging is issue #135 (M2). There are no Linux packages yet.

## What a build is

`scripts/package-macos.sh` makes:

- `dist/Relatitor.app`: the release binary as `Contents/MacOS/relatitor`, the icon as `Contents/Resources/AppIcon.icns`, and `Contents/Info.plist` from `packaging/macos/Info.plist.in`.
- `dist/Relatitor-<version>-macos-<arch>.zip`: the bundle, zipped with `ditto`. `<arch>` is the build machine's (`arm64` on Apple silicon); there is no universal binary.

The binary embeds everything it needs: the Relate engine (ADR-0005), the graph surface page and NVL (ADR-0008), the fonts and the icons. It links only system libraries, and the script fails if it links anything else. The person running the app needs no Rust, Node or `relate` CLI.

The icon is rendered at build time from `assets/brand/relate-app-icon.svg` by `crates/relatitor/examples/app_icon.rs`, at 16 to 1024 px, and `iconutil` turns the set into `AppIcon.icns`. The artwork is only scaled (ADR-0044). Nothing the script writes is committed: `dist/` is ignored.

The bundle identifier is `io.github.johnymontana.relatitor`, the owner's choice (issue #156). It is set once, at the top of the script, and the script reads it back from the built `Info.plist` and fails if it differs. It must not change after the first signed release: macOS keys the saved window state, the app's preferences domain, Gatekeeper and notarisation records, and keychain access prompts to it. The settings folder (`Relatitor` in the platform config folder) and the keychain service name (`Relatitor`) do not depend on it.

## Building one locally

On macOS, with the Rust toolchain and Node:

```sh
scripts/package-macos.sh
```

Without the signing variables below it signs the bundle ad-hoc. That build runs on the machine that built it. On another Mac, Gatekeeper blocks a downloaded ad-hoc build the first time: try to open it, then choose Open Anyway in System Settings, Privacy & Security (on macOS 14 and earlier, right-click the app and choose Open).

## The release workflow

`.github/workflows/release.yml` has two jobs.

- **macOS app bundle** runs the script on a macOS runner and uploads the zip as an artifact of the run, named `relatitor-macos`. It runs on every trigger and can only read the repository.
- **Draft release** runs only on a pushed tag `v*`, after the first job succeeds. It downloads the `relatitor-macos` artifact and creates a draft GitHub Release for the tag, with the zip attached and `.github/release-notes-template.md` as its text. It is the only job that can write to the repository's contents; the workflow's default is read-only. A draft is seen only by people with write access to the repository, and nothing is published until the owner presses Publish.

The workflow runs:

- on a pushed tag `v*`: the release build, then the draft release;
- by hand, from the Actions tab (workflow_dispatch): the artifact only;
- on a pull request that changes the packaging (the script, `packaging/`, the workflow, the icon example or `crates/relatitor/build.rs`): the artifact only. Pull requests always build unsigned.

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

1. Bump `version` under `[workspace.package]` in `Cargo.toml` (it is `0.0.0` now). Run `cargo build --workspace` so `Cargo.lock` follows, and merge that through a pull request.
2. The owner tags the merge commit `v<version>`, for example `v0.1.0`, and pushes the tag. The workflow fails if the tag does not match the workspace version.
3. The workflow builds the bundle, then the Draft release job creates a draft GitHub Release named `Relatitor <version>` for the tag, with the zip attached and the notes template as its text.
4. The owner opens the draft under Releases, checks the summary at the end of the Package step (it says whether the build was signed and notarised), fills in the template, and presses Publish.

## Not covered

Auto-update, a DMG, a universal (Apple silicon and Intel) binary, opening `.rl` files from Finder, Linux packages and Windows packaging (issue #135).
