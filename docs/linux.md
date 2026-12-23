# Relatitor on Linux

The desktop application uses X11 and a WebKitGTK 4.1 child window for the graph. On a Wayland desktop it uses XWayland for the whole window (ADR-0012). Enable XWayland in the session and check that `DISPLAY` is set. Settings → About reports the selected display backend. A Wayland-only session has no supported backend.

## Run the tarball

This is an experimental desktop build. For a tarball built from `main`, use the [source build walkthrough](https://github.com/johnymontana/relatitor/blob/main/docs/tour.md#fleet-in-the-source-build). Check **Settings → About → Build** when comparing it with the [published macOS alpha](https://github.com/johnymontana/relatitor/blob/main/ROADMAP.md#which-build-has-it). To test the newer settings schema in isolation, run the following from the extracted directory after installing the dependencies below.

```sh
settings="$(mktemp -d)" || exit 1
./Relatitor/relatitor --settings-dir "$settings"
```

`--settings-dir` isolates the settings file. The release tarball still uses the desktop secret service. Only a debug build honours `RELATITOR_SECRETS=memory`.

Use an archive built for your architecture and a compatible distribution. The archive contains the executable, embedded graph page, fonts, icons and map data, plus licence information. It links to system libraries. Install the GTK 3 and WebKitGTK 4.1 runtimes, X11 client libraries, Vulkan loader and a working Vulkan driver for your GPU. For Ubuntu 24.04 a starting point is

```sh
sudo apt install libgtk-3-0t64 libwebkit2gtk-4.1-0 libxkbcommon-x11-0 libx11-xcb1 libvulkan1 mesa-vulkan-drivers
# On Wayland only
sudo apt install xwayland
```

Extract the archive into a new directory. From there run `./Relatitor/relatitor` as your normal desktop user. Use `ldd ./Relatitor/relatitor` to check which libraries your distribution supplies. A desktop secret service is needed for features that keep credentials. The embedded database and the bundled graph page run without Node, npm or a separately installed Relate CLI.

## Build from source

Use the pinned Rust toolchain and Node 22 with npm. On Ubuntu 24.04 install the build dependencies

```sh
sudo apt install build-essential clang pkg-config libasound2-dev libfontconfig-dev libfreetype-dev \
    libssl-dev libvulkan-dev libwayland-dev libx11-xcb-dev libxcb1-dev libxkbcommon-dev \
    libxkbcommon-x11-dev libzstd-dev libgtk-3-dev libwebkit2gtk-4.1-dev
scripts/package-linux.sh
```

The script builds the graph bundle and a release executable, then writes `dist/Relatitor-linux-<architecture>-release.tar.gz`. CI uses `scripts/package-linux.sh --debug` after building the bundle and debug executable. It tests the archive layout without publishing a release.

## Verify the graph

Run `./Relatitor/relatitor --selftest` in a desktop session. The Linux run skips the AppKit keyboard probes. To repeat the CI smoke from the source tree, install `xvfb xauth dbus-x11 weston xwayland mesa-vulkan-drivers libgl1-mesa-dri`. Then run `dbus-run-session -- scripts/linux-graph-smoke.sh target/debug/relatitor` after building the debug executable. This uses temporary settings and exercises X11 and XWayland on isolated virtual displays.

Also check the real pointer, focus and scaling by hand. Open a graph and test click, node drag, pan and wheel zoom. Move to another database and back, resize the window and move it between monitors with different scales. Check that a plain key in the graph does not trigger an app action and that Ctrl+K reaches the command palette. In a graph form, try typing after moving the pointer outside the graph. Open the palette with Ctrl+K, then press Escape to return to the form. Check undo and redo in that field before submitting the form.

To repeat the Linux graph field check (#69), use a disposable copy of a fixture. In Query, run a read that returns nodes, show the Graph, enter edit mode and choose **Create node**. Leave the form open for these steps.

1. Type `Ab` in the label field. Ctrl+Z removes the last character. Ctrl+Shift+Z restores it.
2. Press Ctrl+A, Ctrl+C, End and Ctrl+V. The label reads `AbAb`. Undo and redo the paste.
3. Select the last two characters backwards with Shift+Left twice. Cut with Ctrl+X. Undo should restore both the text and selection.
4. Press End. With GTK Unicode input, press Ctrl+Shift+U, type `e9` and press Enter. The field gains `é`. Undo and redo it as one edit.
5. Tab to the next field. Ctrl+Z should leave it unchanged. Press Escape to cancel the form.

The automated page tests run with `npm test` in `crates/relatitor/web`.

## Credits

Relatitor code is covered by LICENSE. The Relate brand has separate terms in BRAND.md. The app ships Public Sans and Fira Code under the included Open Font Licenses. Neo4j has given permission for Relatitor to use the Neo4j Visualization Library (NVL). See its separate licence files. Made with Natural Earth.
