//! Drive review, cancel, save, compare and restore on a disposable single-file
//! store in each theme. A single-file store requires dropping our own reader.
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::*;
use crate::{
    shell::{SurfacePolicy, key_bindings, tests::press},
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

#[path = "clarification_tests.rs"]
mod clarification_tests;

fn window<'a>(
    choice: ThemeChoice,
    settings: &SettingsStore,
    cx: &'a mut TestAppContext,
) -> (Entity<Shell>, &'a mut VisualTestContext) {
    cx.update(|cx| {
        theme::init_for_tests(choice, cx);
        ui::init(cx);
        cx.bind_keys(key_bindings());
    });
    let (shell, cx) = cx.add_window_view(|window, cx| {
        Shell::new(
            ShellLayout::default(),
            Some(settings.clone()),
            SurfacePolicy::Never,
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1280.), px(840.)));
    (shell, cx)
}

fn exercise(choice: ThemeChoice, cx: &mut TestAppContext) {
    use ontology::studio::{Draft, Edit};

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
    let (shell, cx) = window(choice, &settings, cx);
    cx.simulate_resize(size(px(1280.), px(800.)));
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
    let (project, _) = Draft::parse(original.clone())
        .unwrap()
        .edit(Edit::Node("Project".into()))
        .unwrap();
    let mut model = project.document().model().clone();
    model.name = "A long ontology name ".repeat(12).trim().into();
    let edited = Document::from_model(&model).unwrap().source().to_owned();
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
    click(cx, "ontology-history");
    wait(&shell, cx, id, "ontology-versions");
    let check_rows = |expected, cx: &mut VisualTestContext| {
        shell.read_with(cx, |s, _| {
            let Some(Slot::Panel(Panel {
                page: Page::Versions { entries, selected },
                ..
            })) = s.ontology.0.get(&id)
            else {
                panic!("missing history")
            };
            assert_eq!(*selected, Some(expected));
            assert_eq!(entries.len(), 2);
            assert_eq!(entries[0].name, model.name);
            assert_eq!(entries[0].version, "1.0.0");
            assert!(
                entries[0]
                    .summary
                    .as_ref()
                    .unwrap()
                    .contains("Added node Project")
            );
            assert_eq!(entries[1].summary.as_deref(), Some("Same model as current"));
            assert_eq!(entries[1].document, original);
        });
    };
    check_rows(0, cx);
    let list = cx.debug_bounds("ontology-history-list").unwrap();
    let name = cx.debug_bounds("ontology-version-name-0").unwrap();
    let version = cx.debug_bounds("ontology-version-number-0").unwrap();
    let summary = cx.debug_bounds("ontology-version-summary-0").unwrap();
    assert!(name.right() <= version.left() && version.right() <= list.right());
    assert!(version.size.width > px(20.) && summary.size.width > px(180.));
    assert!(cx.debug_bounds("ontology-version-1").unwrap().bottom() <= list.bottom());
    assert!(cx.debug_bounds("ontology-compare").unwrap().bottom() < px(800.));
    assert!(cx.debug_bounds("ontology-confirm").is_none());
    click(cx, "ontology-version-0");
    press("down", cx);
    check_rows(1, cx);
    shell.update(cx, |s, cx| s.show_ontology_history(id, cx));
    cx.run_until_parked();
    wait(&shell, cx, id, "ontology-versions");
    check_rows(1, cx);
    click(cx, "ontology-version-1");
    press("up", cx);
    check_rows(0, cx);
    press("tab enter", cx);
    wait(&shell, cx, id, "ontology-review");
    shell.read_with(cx, |s, _| {
        let Some(Slot::Panel(Panel {
            page:
                Page::Compare {
                    review,
                    restoring: true,
                },
            ..
        })) = s.ontology.0.get(&id)
        else {
            panic!("missing restore comparison")
        };
        assert!(
            review
                .changes()
                .iter()
                .any(|change| change == "Added node Project")
        );
        assert!(
            review
                .text_diff()
                .lines()
                .any(|line| line.starts_with('+') && line.contains("Project"))
        );
    });
    click(cx, "ontology-dismiss");
    assert_eq!(stored(cx), original, "Compare and Cancel never restore");
    assert_eq!(settings.ontology_versions(&identity).unwrap().len(), 2);
    shell.update(cx, |s, cx| s.close_database(id, cx));
    cx.run_until_parked();
}

#[gpui::test]
fn history_revisions_dark(cx: &mut TestAppContext) {
    exercise(ThemeChoice::Dark, cx);
}

#[gpui::test]
fn history_revisions_light(cx: &mut TestAppContext) {
    exercise(ThemeChoice::Light, cx);
}

#[gpui::test]
fn history_revisions_follow_selection_until_trimmed(cx: &mut TestAppContext) {
    use relatitor_core::settings::MAX_ONTOLOGY_VERSIONS;
    let dir = Temp(std::env::temp_dir().join(format!(
        "relatitor-history-retention-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    )));
    std::fs::create_dir(&dir.0).unwrap();
    let path = dir.0.join("store");
    drop(relate::Database::open(path.to_str().unwrap()).unwrap());
    let identity = StoreIdentity::from_path(&path, None);
    let settings = SettingsStore::at(&dir.0);
    let source = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/src/ontology.yaml"
    ));
    let mut model = Document::parse(source).unwrap().model().clone();
    let mut original: Option<String> = None;
    let mut save = |index| {
        model.name = format!("Model {index}");
        let draft = Document::from_model(&model).unwrap();
        let review = Review::new(original.as_deref(), draft.clone()).unwrap();
        review
            .confirm(&identity, &settings, RunOptions::background())
            .unwrap();
        original = Some(draft.source().to_owned());
    };
    // A directory allows a second writer to advance history while this
    // window keeps its read-only snapshot and has the oldest row selected.
    for i in 0..MAX_ONTOLOGY_VERSIONS {
        save(i);
    }
    let (shell, cx) = window(ThemeChoice::Dark, &settings, cx);
    cx.simulate_resize(size(px(1280.), px(800.)));
    let id = shell.update(cx, |s, cx| {
        let id = s.open_database(DatabaseRef::from_path(&path), cx);
        s.select_tab(TAB, cx);
        id
    });
    wait(&shell, cx, id, "ontology-document");
    click(cx, "ontology-history");
    wait(&shell, cx, id, "ontology-versions");
    click(cx, "ontology-version-0");
    press("end", cx);
    let refresh = |cx: &mut VisualTestContext| {
        shell.update(cx, |s, cx| s.show_ontology_history(id, cx));
        cx.run_until_parked();
        wait(&shell, cx, id, "ontology-versions");
        shell.read_with(cx, |s, _| {
            let Some(Slot::Panel(Panel {
                page: Page::Versions { entries, selected },
                ..
            })) = s.ontology.0.get(&id)
            else {
                panic!("missing history")
            };
            assert_eq!(entries.len(), MAX_ONTOLOGY_VERSIONS);
            selected.map(|i| entries[i].name.clone())
        })
    };
    save(MAX_ONTOLOGY_VERSIONS);
    assert_eq!(refresh(cx).as_deref(), Some("Model 0"));
    let list = cx.debug_bounds("ontology-history-list").unwrap();
    let last = cx.debug_bounds("ontology-version-19").unwrap();
    assert!(last.top() >= list.top() && last.bottom() <= list.bottom());
    save(MAX_ONTOLOGY_VERSIONS + 1);
    assert_eq!(refresh(cx), None);
    click(cx, "ontology-compare");
    assert!(cx.debug_bounds("ontology-review").is_none());
    assert!(cx.debug_bounds("ontology-versions").is_some());
    shell.update(cx, |s, cx| s.close_database(id, cx));
    cx.run_until_parked();
}

// The first save of both kinds of #65 draft must go through #64's
// confirmation. There is no previous version to archive.
fn first_save(choice: ThemeChoice, cx: &mut TestAppContext) {
    use crate::shell::tabs::ontology::draft::Source;
    use relatitor_core::{
        model::{RecordedClient, RecordedReply},
        ontology::{self, draft::Request},
        settings::{ModelChoice, ModelProvider},
    };
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/out/basic.rl");
    if !fixture.exists() {
        assert!(
            !std::env::var("RELATITOR_REQUIRE_FIXTURES").is_ok_and(|v| v == "1"),
            "Missing basic fixture"
        );
        eprintln!("SKIPPED: run scripts/build-fixtures.sh");
        return;
    }
    let dir = Temp(std::env::temp_dir().join(format!(
        "relatitor-first-draft-{choice:?}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    )));
    std::fs::create_dir(&dir.0).unwrap();
    let settings = SettingsStore::at(&dir.0);
    let model = ModelChoice {
        provider: ModelProvider::OpenAi,
        model: "offline".into(),
    };
    settings.update_app(|app| app.model = Some(model.clone()));
    let (shell, cx) = window(choice, &settings, cx);
    for assisted in [false, true] {
        let path = dir
            .0
            .join(if assisted { "assisted.rl" } else { "local.rl" });
        std::fs::copy(&fixture, &path).unwrap();
        let id = shell.update(cx, |s, cx| {
            let id = s.open_database(DatabaseRef::from_path(&path), cx);
            s.select_tab(TAB, cx);
            id
        });
        wait(&shell, cx, id, "ontology-empty");
        assert!(cx.debug_bounds("ontology-history").is_some());
        shell.update(cx, |s, cx| {
            s.begin_ontology_draft(
                id,
                if assisted {
                    Source::Data
                } else {
                    Source::Schema
                },
                cx,
            )
        });
        if assisted {
            wait(&shell, cx, id, "ontology-sharing");
            let yaml = include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../fixtures/src/ontology.yaml"
            ));
            // Provider replies may use CRLF even when running on Unix.
            let windows = yaml.replace("\r\n", "\n").replace('\n', "\r\n");
            let client = Arc::new(RecordedClient::new([RecordedReply::text(windows)]));
            shell.update(cx, |s, cx| {
                let session = s.workspace().get(id).unwrap().session().unwrap();
                let request = Request::from_data(
                    session,
                    RunOptions::background(),
                    false,
                    client.clone(),
                    model.model.clone(),
                );
                s.run_ontology_draft(id, request, Some((model.clone(), false)), cx);
            });
        }
        wait(&shell, cx, id, "ontology-document");
        let expected = shell.read_with(cx, |s, cx| {
            let studio = s.ontology.get(id).unwrap();
            assert_eq!(studio.original, None);
            assert!(
                studio.editor.read(cx).text() == studio.draft.document().source(),
                "draft bytes must match the editor for review"
            );
            studio.draft.document().model().clone()
        });
        click(cx, "ontology-save");
        wait(&shell, cx, id, "ontology-review");
        let read = shell.read_with(cx, |s, _| {
            ontology::get(
                s.workspace().get(id).unwrap().session().unwrap(),
                RunOptions::background(),
            )
        });
        assert_eq!(read.wait().unwrap(), None);
        click(cx, "ontology-confirm");
        wait(&shell, cx, id, "ontology-document");
        shell.read_with(cx, |s, _| {
            let studio = s.ontology.get(id).unwrap();
            assert!(studio.original.is_some());
            assert_eq!(studio.draft.document().model(), &expected);
            assert_eq!(s.route.mode(), Mode::ReadOnlySnapshot);
        });
        assert!(
            settings
                .ontology_versions(&StoreIdentity::from_path(&path, None))
                .unwrap()
                .is_empty()
        );
        shell.update(cx, |s, cx| s.close_database(id, cx));
        cx.run_until_parked();
    }
}

#[gpui::test]
fn first_save_dark(cx: &mut TestAppContext) {
    first_save(ThemeChoice::Dark, cx);
}

#[gpui::test]
fn first_save_light(cx: &mut TestAppContext) {
    first_save(ThemeChoice::Light, cx);
}
