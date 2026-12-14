//! Drive review, cancel, save, compare and restore on a disposable single-file
//! store in each theme. A single-file store requires dropping our own reader.
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::*;
use crate::{
    shell::{SurfacePolicy, key_bindings},
    theme, ui,
};
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use relatitor_core::{
    settings::{SettingsStore, StoreIdentity, ThemeChoice},
    shell::{DatabaseRef, ShellLayout},
};

struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let at = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"))
        .center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
}

fn wait(shell: &Entity<Shell>, cx: &mut VisualTestContext, id: DatabaseId, selector: &'static str) {
    let start = Instant::now();
    loop {
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
        shell.read_with(cx, |s, _| {
            if let Some(
                Slot::Panel(Panel {
                    page: Page::Error(err),
                    ..
                })
                | Slot::Failed(err),
            ) = s.ontology.0.get(&id)
            {
                panic!("{err}")
            }
        });
        if cx.debug_bounds(selector).is_some() {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "waiting for {selector}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn exercise(choice: ThemeChoice, cx: &mut TestAppContext) {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/out/ontology.rl");
    if !fixture.exists() {
        assert!(
            !std::env::var("RELATITOR_REQUIRE_FIXTURES").is_ok_and(|v| v == "1"),
            "Missing ontology fixture"
        );
        eprintln!("SKIPPED: run scripts/build-fixtures.sh");
        return;
    }
    let dir = Temp(std::env::temp_dir().join(format!(
        "relatitor-ontology-history-{choice:?}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    )));
    std::fs::create_dir(&dir.0).unwrap();
    let path = dir.0.join("copy.rl");
    std::fs::copy(fixture, &path).unwrap();
    let identity = StoreIdentity::from_path(&path, None);
    let settings = SettingsStore::at(&dir.0);
    cx.update(|cx| {
        theme::init_for_tests(choice, cx);
        ui::init(cx);
        cx.bind_keys(key_bindings());
    });
    let test_settings = settings.clone();
    let (shell, cx) = cx.add_window_view(|window, cx| {
        Shell::new(
            ShellLayout::default(),
            Some(test_settings),
            SurfacePolicy::Never,
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1280.), px(840.)));
    let id = shell.update(cx, |s, cx| {
        let id = s.open_database(DatabaseRef::from_path(&path), cx);
        s.select_tab(TAB, cx);
        id
    });
    wait(&shell, cx, id, "ontology-document");
    let stored = |cx: &mut VisualTestContext| {
        shell.read_with(cx, |s, _| {
            assert_eq!(s.route.mode(), Mode::ReadOnlySnapshot);
            s.ontology.get(id).unwrap().original.clone().unwrap()
        })
    };
    let original = stored(cx);
    let edited = original.replace("A person.", "An edited person.");
    let editor = shell.read_with(cx, |s, _| s.ontology.get(id).unwrap().editor.clone());
    editor.update(cx, |e, cx| e.set_text(&edited, cx));
    cx.run_until_parked();
    assert!(shell.read_with(cx, |s, _| s.ontology.get(id).unwrap().valid()));
    click(cx, "ontology-save");
    wait(&shell, cx, id, "ontology-review");
    assert!(settings.ontology_versions(&identity).unwrap().is_empty());
    click(cx, "ontology-dismiss");
    assert_eq!(stored(cx), original);
    assert_eq!(editor.read_with(cx, |e, _| e.text().to_owned()), edited);
    click(cx, "ontology-save");
    wait(&shell, cx, id, "ontology-review");
    click(cx, "ontology-confirm");
    wait(&shell, cx, id, "ontology-document");
    assert_eq!(stored(cx), edited);
    assert_eq!(
        settings.ontology_versions(&identity).unwrap()[0].document,
        original
    );
    click(cx, "ontology-history");
    wait(&shell, cx, id, "ontology-versions");
    click(cx, "ontology-compare");
    wait(&shell, cx, id, "ontology-review");
    click(cx, "ontology-confirm");
    wait(&shell, cx, id, "ontology-document");
    assert_eq!(stored(cx), original);
    assert_eq!(
        settings.ontology_versions(&identity).unwrap()[0].document,
        edited
    );
    shell.update(cx, |s, cx| s.close_database(id, cx));
    cx.run_until_parked();
}

#[gpui::test]
fn history_dark(cx: &mut TestAppContext) {
    exercise(ThemeChoice::Dark, cx);
}

#[gpui::test]
fn history_light(cx: &mut TestAppContext) {
    exercise(ThemeChoice::Light, cx);
}
