//! ADR-0004: `relatitor-core` has no dependency on GPUI, wry or any windowing crate.
//!
//! This test asks `cargo tree` for every package the core crate pulls in, on every
//! target, through normal, build and dev edges, and fails if any of them is a UI crate.

use std::path::Path;
use std::process::Command;

/// Crate families the core must never depend on. A package matches a family when its
/// name equals the entry or starts with the entry followed by `-` or `_`
/// (so `gpui` also catches `gpui_platform` and `gpui-macros`).
const FORBIDDEN: &[&str] = &[
    // GPUI and its platform crates.
    "gpui",
    // Web views.
    "wry",
    "webview2-com",
    "webkit2gtk",
    "objc2-web-kit",
    // Windowing and native UI toolkits.
    "tao",
    "winit",
    "raw-window-handle",
    "cocoa",
    "objc2-app-kit",
    "gtk",
    "gdk",
    "x11",
    "x11rb",
    "wayland-client",
    "xkbcommon",
];

fn is_forbidden(package: &str) -> bool {
    FORBIDDEN.iter().any(|family| {
        package == *family
            || package
                .strip_prefix(family)
                .is_some_and(|rest| rest.starts_with('-') || rest.starts_with('_'))
    })
}

/// Package names from `cargo tree --prefix none --format {p}` output.
/// Each line looks like `name v1.2.3`, sometimes followed by a path or `(*)`.
fn package_names(tree: &str) -> Vec<&str> {
    tree.lines()
        .filter_map(|line| line.split_whitespace().next())
        .collect()
}

fn ui_dependencies(tree: &str) -> Vec<&str> {
    let mut found: Vec<&str> = package_names(tree)
        .into_iter()
        .filter(|name| is_forbidden(name))
        .collect();
    found.sort_unstable();
    found.dedup();
    found
}

#[test]
fn core_has_no_ui_dependency() {
    let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let output = Command::new(cargo)
        .current_dir(&workspace_root)
        .args([
            "tree",
            "--package",
            "relatitor-core",
            "--target",
            "all",
            "--edges",
            "normal,build,dev",
            "--prefix",
            "none",
            "--format",
            "{p}",
        ])
        .output()
        .expect("run cargo tree");
    assert!(
        output.status.success(),
        "cargo tree failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let tree = String::from_utf8(output.stdout).expect("cargo tree output is UTF-8");

    let names = package_names(&tree);
    assert_eq!(
        names.first(),
        Some(&"relatitor-core"),
        "unexpected cargo tree output:\n{tree}"
    );

    let found = ui_dependencies(&tree);
    assert!(
        found.is_empty(),
        "relatitor-core must not depend on UI crates (ADR-0004), found: {found:?}\n\
         Run `cargo tree -p relatitor-core -i <crate> --target all` to see the path."
    );
}

#[test]
fn matcher_flags_ui_crates() {
    for name in [
        "gpui",
        "gpui_platform",
        "gpui-macros",
        "wry",
        "winit",
        "objc2-app-kit",
        "gtk-sys",
        "x11-dl",
    ] {
        assert!(is_forbidden(name), "{name} should be forbidden");
    }
}

#[test]
fn matcher_allows_unrelated_crates() {
    for name in [
        "relatitor-core",
        "serde",
        "gpuix",
        "tokio",
        "taos",
        "objc2",
        "windows-sys",
        "windows",
        "libc",
    ] {
        assert!(!is_forbidden(name), "{name} should be allowed");
    }
}

#[test]
fn parses_cargo_tree_output() {
    let tree = "relatitor-core v0.0.0 (/repo/crates/relatitor-core)\n\
                gpui v0.3.0\n\
                gpui_platform v0.3.0\n\
                serde v1.0.0\n\
                gpui v0.3.0 (*)\n";
    assert_eq!(ui_dependencies(tree), ["gpui", "gpui_platform"]);
}
