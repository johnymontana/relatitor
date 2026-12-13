//! Completion in the Query tab, headless, on a copy of the `basic` fixture
//! (issue #22). No graph surface is made (`SurfacePolicy::Never`), so these
//! run on every platform in CI. A missing fixture skips them with a message,
//! unless `RELATITOR_REQUIRE_FIXTURES=1`.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::{Entity, Focusable, TestAppContext, VisualTestContext, px, size};
use relatitor_core::settings::ThemeChoice;
use relatitor_core::shell::{DatabaseId, DatabaseRef, DatabaseTab, OpenState, ShellLayout};

use crate::query_runner::POLL_INTERVAL;
use crate::shell::{Shell, SurfacePolicy, key_bindings};
use crate::theme;
use crate::ui;

/// How long a test waits in real time before it gives up.
const PATIENCE: Duration = Duration::from_secs(60);

fn open_shell(cx: &mut TestAppContext) -> (Entity<Shell>, &mut VisualTestContext) {
    cx.update(|cx| {
        theme::init_for_tests(ThemeChoice::Dark, cx);
        ui::init(cx);
        cx.bind_keys(key_bindings());
    });
    let (shell, cx) = cx.add_window_view(|window, cx| {
        Shell::new(
            ShellLayout::default(),
            None,
            SurfacePolicy::Never,
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1280.), px(800.)));
    cx.run_until_parked();
    (shell, cx)
}

/// A temporary folder, removed when dropped.
struct TempFolder(PathBuf);

impl TempFolder {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "relatitor-completion-test-{}-{n}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).expect("a temporary folder");
        Self(path)
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A copy of `basic.rl` in a temporary folder, or None, with a message, when
/// the fixtures are not built.
fn basic_copy() -> Option<(TempFolder, PathBuf)> {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("the app crate is two folders below the repository root")
        .join("fixtures")
        .join("out")
        .join("basic.rl");
    if !fixture.exists() {
        let reason = "fixture `basic.rl` has not been built; run scripts/build-fixtures.sh";
        if std::env::var("RELATITOR_REQUIRE_FIXTURES").is_ok_and(|v| v == "1") {
            panic!("{reason} (RELATITOR_REQUIRE_FIXTURES=1)");
        }
        eprintln!("SKIPPED: {reason}");
        return None;
    }
    let dir = TempFolder::new();
    let path = dir.0.join("basic.rl");
    std::fs::copy(&fixture, &path).expect("copy the fixture");
    Some((dir, path))
}

/// Runs the app's tasks until `done`, in real time up to [`PATIENCE`].
fn settle(cx: &mut VisualTestContext, mut done: impl FnMut(&mut VisualTestContext) -> bool) {
    let started = Instant::now();
    loop {
        // The runners poll on the test clock.
        cx.executor().advance_clock(POLL_INTERVAL);
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(started.elapsed() < PATIENCE, "gave up waiting");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Opens `path` on its Overview, waits for the catalog, then shows the Query
/// tab, waits for the routines and puts the focus in an empty editor.
fn open_for_completion(
    shell: &Entity<Shell>,
    path: &Path,
    cx: &mut VisualTestContext,
) -> DatabaseId {
    let id = shell.update(cx, |s, cx| {
        let id = s.open_database(DatabaseRef::from_path(path), cx);
        s.select_tab(DatabaseTab::Overview, cx);
        id
    });
    settle(cx, |cx| {
        shell.read_with(cx, |s, _| {
            s.workspace().get(id).map(|db| db.state().clone()) != Some(OpenState::Opening)
        })
    });
    let catalog_loaded = |cx: &mut VisualTestContext| {
        shell.read_with(cx, |s, _| {
            s.workspace()
                .get(id)
                .is_some_and(|db| db.catalog().is_loaded())
        })
    };
    settle(cx, |cx| {
        shell.update(cx, |_, cx| cx.notify());
        catalog_loaded(cx)
    });
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
    settle(cx, |cx| {
        shell.read_with(cx, |s, cx| {
            s.query
                .get(id)
                .is_some_and(|tab| !tab.completion.is_loading(cx))
        })
    });
    let editor = shell.read_with(cx, |s, _| s.query.get(id).unwrap().editor.clone());
    editor.update(cx, |editor, cx| editor.set_text("", cx));
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    // A frame, so the shell pushes the source in.
    cx.update(|window, _| window.refresh());
    settle(cx, |cx| {
        editor.read_with(cx, |e, _| e.completion_fingerprint().is_some())
    });
    id
}

/// Opens `path` on `tab` and waits until it has opened.
fn open_on(
    shell: &Entity<Shell>,
    path: &Path,
    tab: DatabaseTab,
    cx: &mut VisualTestContext,
) -> DatabaseId {
    let id = shell.update(cx, |s, cx| {
        let id = s.open_database(DatabaseRef::from_path(path), cx);
        s.select_tab(tab, cx);
        id
    });
    settle(cx, |cx| {
        shell.read_with(cx, |s, _| {
            s.workspace().get(id).map(|db| db.state().clone()) != Some(OpenState::Opening)
        })
    });
    assert_eq!(
        shell.read_with(cx, |s, _| s
            .workspace()
            .get(id)
            .map(|db| db.state().clone())),
        Some(OpenState::Open)
    );
    id
}

fn items(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> Vec<String> {
    let editor = shell.read_with(cx, |s, _| s.query.get(id).unwrap().editor.clone());
    editor.read_with(cx, |e, _| {
        e.completion_items()
            .map(|items| items.iter().map(|i| i.label.clone()).collect())
            .unwrap_or_default()
    })
}

#[gpui::test]
fn a_node_pattern_offers_the_fixtures_labels(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_for_completion(&shell, &path, cx);
    cx.simulate_input("MATCH (m:");
    let labels = items(&shell, id, cx);
    for label in ["City", "Company", "Person"] {
        assert!(labels.contains(&label.to_owned()), "{label} in {labels:?}");
    }
    cx.simulate_input("Pe");
    assert_eq!(items(&shell, id, cx), vec!["Person".to_owned()]);
    cx.simulate_keystrokes("tab");
    let text = shell.read_with(cx, |s, cx| {
        s.query.get(id).unwrap().editor.read(cx).text().to_owned()
    });
    assert_eq!(text, "MATCH (m:Person");
}

#[gpui::test]
fn a_variables_label_properties_come_first(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_for_completion(&shell, &path, cx);
    cx.simulate_input("MATCH (p:Person) RETURN p.");
    let found = items(&shell, id, cx);
    let catalog_properties = shell.read_with(cx, |s, _| {
        let catalog = s.workspace().get(id).unwrap().catalog().catalog().unwrap();
        let mut names: Vec<String> = catalog
            .label("Person")
            .unwrap()
            .properties
            .iter()
            .map(|p| p.name.clone())
            .collect();
        names.dedup();
        names
    });
    assert!(!catalog_properties.is_empty());
    assert_eq!(
        &found[..catalog_properties.len()],
        &catalog_properties[..],
        "Person's properties first, then the others: {found:?}"
    );
    // Then the other labels' properties, such as City's country.
    assert!(found.contains(&"country".to_owned()), "{found:?}");
}

#[gpui::test]
fn functions_and_parameters_complete(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_for_completion(&shell, &path, cx);
    cx.simulate_input("RETURN toUp");
    assert!(
        items(&shell, id, cx).contains(&"toUpper".to_owned()),
        "a function from SHOW FUNCTIONS"
    );
    cx.simulate_keystrokes("escape");
    cx.simulate_input("($limit) + ");
    // A frame, so the statement's `$limit` reaches the source.
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    cx.simulate_input("$");
    assert_eq!(items(&shell, id, cx), vec!["limit".to_owned()]);
}

/// A database opened straight on the Query tab, its Overview never shown,
/// offers its labels once the catalog has loaded (issue #226).
#[gpui::test]
fn a_database_opened_on_the_query_tab_offers_its_labels(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_on(&shell, &path, DatabaseTab::Query, cx);
    settle(cx, |cx| {
        shell.update(cx, |_, cx| cx.notify());
        shell.read_with(cx, |s, cx| {
            s.workspace()
                .get(id)
                .is_some_and(|db| db.catalog().is_loaded())
                && s.query
                    .get(id)
                    .is_some_and(|tab| !tab.completion.is_loading(cx))
        })
    });
    assert_eq!(
        shell.read_with(cx, |s, _| s.route().tab()),
        DatabaseTab::Query,
        "the Overview never showed"
    );
    let editor = shell.read_with(cx, |s, _| s.query.get(id).unwrap().editor.clone());
    editor.update(cx, |editor, cx| editor.set_text("", cx));
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    // A frame, so the shell pushes the source in.
    cx.update(|window, _| window.refresh());
    settle(cx, |cx| {
        editor.read_with(cx, |e, _| e.completion_fingerprint().is_some())
    });
    cx.simulate_input("MATCH (m:");
    let labels = items(&shell, id, cx);
    for label in ["City", "Company", "Person"] {
        assert!(labels.contains(&label.to_owned()), "{label} in {labels:?}");
    }
}

/// Completion asks for the catalog itself: `sync` alone starts the load, with
/// no Query tab made and no sidebar to start it (issue #226).
#[gpui::test]
fn sync_alone_starts_the_catalog(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    // Ask reads no catalog itself, so nothing else starts the load.
    let id = open_on(&shell, &path, DatabaseTab::Ask, cx);
    cx.run_until_parked();
    let catalog_loaded = |cx: &mut VisualTestContext| {
        shell.read_with(cx, |s, _| {
            s.workspace()
                .get(id)
                .is_some_and(|db| db.catalog().is_loaded())
        })
    };
    assert!(shell.read_with(cx, |s, _| s.overview.get(id).is_none()));
    assert!(shell.read_with(cx, |s, _| s.query.get(id).is_none()));
    assert!(!catalog_loaded(cx));

    shell.update(cx, |s, cx| super::sync(s, id, cx));
    assert!(
        shell.read_with(cx, |s, _| s.overview.get(id).is_some()),
        "sync started the catalog load"
    );
    settle(cx, catalog_loaded);
    assert!(
        shell.read_with(cx, |s, _| s.query.get(id).is_none()),
        "no Query tab was made"
    );
}
