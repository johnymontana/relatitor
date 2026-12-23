# Open a Relate database from Finder

**Approved on 16 December 2026.** This design covers the packaged macOS app. [PR #727](https://github.com/johnymontana/relatitor/pull/727) added Finder support on `main` after v0.3.1. In the published alpha, open a file with ⌘O or drop it on the window. See the [roadmap](../../../ROADMAP.md).

## Destination

When Finder uses Relatitor for `.rl` files, I can double-click a database to open it in the main window, whether Relatitor is running or closed.

## Starting point in 0.3.0

- The 0.3.0 alpha declared no document types. The [current bundle template](../../../packaging/macos/Info.plist.in) adds the declaration. The [release guide](../../release.md#testing-finder-opening) covers Finder checks. The [release check](../../../packaging/macos/check-bundle.sh) runs the executable directly. It cannot tell whether Finder delivered a document.
- [Startup](../../../crates/relatitor/src/main.rs) accepts command-line paths. The [main window](../../../crates/relatitor/src/window.rs) loads recents and passes those paths to [`Shell::open_paths`](../../../crates/relatitor/src/shell/open.rs). The Open dialog and file drops use the same method. A running app receives no new command-line arguments when Finder asks it to open another file.
- GPUI 0.3.0 already exposes `Application::on_open_urls`. Its macOS delegate forwards each [AppKit request](https://developer.apple.com/documentation/appkit/nsapplicationdelegate/application%28_%3Aopen%3A%29) as a batch of absolute URL strings. It drops a request if no callback is registered. GPUI creates the window asynchronously.

## Decisions

| Decision | Why it matters | Alternative set aside |
|---|---|---|
| Open new databases on Overview as read-only snapshots ([ADR-0006](../../adr/ADR/0006-read-only-by-default.md)). | Double-clicking must leave the database unchanged and keep the writer lease free. | Entering Edit mode on open |
| Activate the same path in the [workspace](../../../crates/relatitor-core/src/shell/workspace.rs) when open or opening ([ADR-0047](../../adr/ADR/0047-one-graph-surface-per-open-database.md)). | A second open keeps the current tab, selection, graph, edit mode and staged work. A previous failure can retry in place. | A second session or a forced reload |
| Send paths through the existing [shell](../screens.md#shell). | The user gets the same progress, Cancel, lock handling, errors and recents as with Open. Only a successful new open adds a recent. | A separate database reader and Finder-specific dialogs |

## Scope

Register single-file Relate databases in the macOS bundle. Handle double-click and **Open With → Relatitor** in the same main window. Leave folder stores and Markdown vaults available through their existing entry points. Exclude folder associations, custom URL schemes, Quick Look, other platforms and changes to the settings schema.

### Finder registration

Name the type **Relate Database**. Let Finder supply the system document icon so the bundle needs no new artwork.

Use [Apple’s imported type declaration](https://developer.apple.com/documentation/uniformtypeidentifiers/defining-file-and-data-types-for-your-app) because Relate defines the file format. Associate the `rl` extension with a specific uniform type identifier (UTI) conforming to `public.data` and `public.database`. Reference that same UTI in `CFBundleDocumentTypes` via `LSItemContentTypes`. Never register for all databases or all data. Keep the existing bundle identifier, signing and notarisation.

Use the `Editor` role because Relatitor supports explicit edits. The role describes capability and leaves the read-only opening policy intact. Use [`Default` rank](https://developer.apple.com/library/archive/documentation/General/Reference/InfoPlistKeyReference/Articles/CoreFoundationKeys.html) so Finder can choose Relatitor without claiming ownership of the format. An alternate registration would present the app as a secondary choice. Leave the default to macOS and respect the user’s selection. Document [Open With and Get Info → Open with → Change All](https://support.apple.com/guide/mac-help/mh35597/mac) for users who have another default.

### From Finder to the database

1. In the macOS desktop app, register the GPUI callback before starting the event loop. [AppKit can deliver a file during launch](https://developer.apple.com/documentation/appkit/nsapplicationdelegate/applicationdidfinishlaunching%28_%3A%29). Keep batches in arrival order until the main window is ready. Only the ordinary app mode handles these requests.
2. Have the main window consume the queued batches once and continue receiving later ones on the UI thread. Bring that window forward. Keep the platform integration in the app crate ([ADR-0004](../../adr/ADR/0004-ui-and-core-crates.md)). Avoid a second AppKit delegate or a second window.
3. Convert local file URLs to absolute paths with a file URL parser. Decode once, keeping literal `+`, `%`, `#`, spaces and Unicode intact. Accept the existing case-insensitive `.rl` extension. Skip malformed URLs, remote authorities, other schemes, directories and unrelated extensions without dropping valid siblings. Let the existing opener explain a missing or unreadable `.rl` path.
4. Pass the resulting paths to `Shell::open_paths` in order. For multiple files, open all accepted paths and show the last, matching a drop. The last accepted path is active even if a different file finishes loading later. Each failed database has its own error state.

## How to check it

- Check the generated `Info.plist` during packaging. Verify the extension, document name, role, rank and matching type identifiers. Update the [release guide](../../release.md) and getting-started instructions with the first release that includes Finder support.
- Test URL conversion, two batches arriving before the window exists, a later batch, and a mixed batch. Extend the [shell tests](../../../crates/relatitor/src/shell/open/tests.rs) for activation during opening and after editing, cancellation, a locked or invalid file beside a valid one, and recents. Use temporary settings and fixture copies.
- Test the installed bundle in an isolated macOS account in light and dark appearances. Double-click a valid file with the app quit. Verify one window, the requested database on Overview and **Read-only · snapshot**. Open a second file while the app is hidden or minimised, then reopen the first with a staged change. Check that both sessions remain available and the edit survives. Check a multi-selection and a filename such as `Café #1 + 50%.RL`.
- Verify **Open With** independently of double-click. When another app is the user’s default, installing and launching Relatitor must leave that choice alone. A plain launch, command-line paths, ⌘O and drag and drop should continue to work.

## Checks for implementation

- The [bundle template](../../../packaging/macos/Info.plist.in) declares an imported UTI. Check that the packaged app uses the same identifier in the document registration and the imported type.
- Verify with a packaged build that the pinned GPUI callback receives declared document URLs on both launch paths and that activation restores a minimised window. Record the observed behavior and the macOS version during verification.
