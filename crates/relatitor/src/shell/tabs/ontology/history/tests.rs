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
    let check_rows = |expected: usize, cx: &mut VisualTestContext| {
        shell.read_with(cx, |s, _| {
            let Some(Slot::Panel(Panel {
                page: Page::Versions(versions),
                ..
            })) = s.ontology.0.get(&id)
            else {
                panic!("missing history")
            };
            let entries = &versions.entries;
            assert_eq!(versions.selected().unwrap().id, entries[expected].id);
            assert_eq!(entries.len(), 2);
            let metadata = entries[0].metadata.as_ref().unwrap();
            assert_eq!(metadata.name.as_deref(), Some(model.name.as_str()));
            assert_eq!(metadata.version.as_deref(), Some("1.0.0"));
            assert!(matches!(
                &entries[0].comparison,
                RevisionComparison::Available { summary, current_absent: false }
                    if summary.contains("Added node Project")
            ));
            assert_eq!(
                entries[1].comparison,
                RevisionComparison::Available {
                    summary: "Same model as current".into(),
                    current_absent: false,
                }
            );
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
    unavailable(&shell, cx, id, &settings, &identity);
    shell.update(cx, |s, cx| s.close_database(id, cx));
    cx.run_until_parked();
}

fn unavailable(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    id: DatabaseId,
    settings: &SettingsStore,
    identity: &StoreIdentity,
) {
    use relate::Value;
    use std::collections::BTreeMap;

    let change_row = |document| {
        settings.flush().unwrap();
        let db = relate::Database::open(settings.store_path().to_str().unwrap()).unwrap();
        db.connect()
            .unwrap()
            .query_with_params(
                "MATCH (:Database {key:$key})-[:HAS_ONTOLOGY_VERSION]->(v {seq:2})
                 SET v.document = $document",
                BTreeMap::from([
                    ("key".into(), Value::String(identity.key().into())),
                    ("document".into(), document),
                ]),
            )
            .unwrap();
    };
    let invalid_yaml = "nodes: [";
    change_row(Value::String(invalid_yaml.into()));
    click(cx, "ontology-history");
    wait(shell, cx, id, "ontology-versions");
    assert!(cx.debug_bounds("ontology-comparison-unavailable").is_some());
    assert!(cx.debug_bounds("ontology-readonly").is_some());
    click(cx, "ontology-compare");
    assert!(cx.debug_bounds("ontology-review").is_none());
    click(cx, "ontology-dismiss");

    shell.update(cx, |s, cx| {
        s.ontology.0.insert(
            id,
            Slot::InvalidStored(InvalidStored {
                source: invalid_yaml.into(),
                problems: Document::parse(invalid_yaml).unwrap_err(),
            }),
        );
        cx.notify();
    });
    cx.run_until_parked();
    click(cx, "ontology-history");
    wait(shell, cx, id, "ontology-versions");
    cx.simulate_accessibility_activation();
    click(cx, "ontology-version-1");
    let tree = cx.update(|window, _| window.debug_a11y_tree_json().unwrap());
    assert!(tree.contains("Stored ontology is invalid"), "{tree}");
    assert!(cx.debug_bounds("ontology-comparison-unavailable").is_some());
    assert!(cx.debug_bounds("ontology-readonly").is_some());
    click(cx, "ontology-compare");
    assert!(cx.debug_bounds("ontology-review").is_none());
    click(cx, "ontology-dismiss");
    assert!(shell.read_with(cx, |s, _| matches!(
        s.ontology.0.get(&id),
        Some(Slot::InvalidStored(_))
    )));

    shell.update(cx, |s, cx| {
        s.ontology.0.insert(id, Slot::Empty);
        cx.notify();
    });
    cx.run_until_parked();
    click(cx, "ontology-history");
    wait(shell, cx, id, "ontology-versions");
    click(cx, "ontology-version-1");
    assert!(cx.debug_bounds("ontology-comparison-no-current").is_some());
    click(cx, "ontology-compare");
    wait(shell, cx, id, "ontology-review");
    click(cx, "ontology-dismiss");

    change_row(Value::Int(42));
    shell.update(cx, |s, cx| s.show_ontology_history(id, cx));
    cx.run_until_parked();
    let start = Instant::now();
    while cx.debug_bounds("ontology-history-error").is_none() {
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(5));
        cx.run_until_parked();
    }
    let tree = cx.update(|window, _| window.debug_a11y_tree_json().unwrap());
    assert!(
        tree.contains("the settings store contains invalid ontology history revision fields"),
        "{tree}"
    );
    assert!(cx.debug_bounds("ontology-versions").is_none());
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
                page: Page::Versions(versions),
                ..
            })) = s.ontology.0.get(&id)
            else {
                panic!("missing history")
            };
            assert_eq!(versions.entries.len(), MAX_ONTOLOGY_VERSIONS);
            versions
                .selected()
                .and_then(|entry| entry.metadata.as_ref()?.name.clone())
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

#[gpui::test]
fn temporary_composition_allows_ontology_review_but_refuses_confirmation(cx: &mut TestAppContext) {
    use relatitor_core::{fleet::compose, session::CancelToken};

    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let example = compose::Example::create().unwrap();
        let graph = compose::compose(&example.plan, None, &CancelToken::new()).unwrap();
        let settings = SettingsStore::at(graph.path().parent().unwrap());
        let (shell, cx) = window(choice, &settings, &mut app);
        let id = shell.update(cx, |s, cx| {
            let id = s.open_example(example, graph, cx);
            s.select_tab(TAB, cx);
            id
        });
        wait(&shell, cx, id, "ontology-empty");
        shell.update(cx, |s, cx| {
            let yaml = include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../fixtures/src/ontology.yaml"
            ));
            s.open_ontology_panel(
                id,
                None,
                move || compare(None, Document::parse(yaml), false),
                cx,
            );
        });
        wait(&shell, cx, id, "ontology-review");
        click(cx, "ontology-confirm");
        assert!(cx.debug_bounds("ontology-review").is_some());

        // A direct action must leave the reader and its original document in place.
        let document = shell.update(cx, |s, cx| {
            s.confirm_ontology(id, cx);
            assert!(matches!(
                s.ontology.0.get(&id),
                Some(Slot::Panel(Panel { page: Page::Error(reason), .. }))
                    if reason.contains("read-only")
            ));
            assert_eq!(s.route.mode(), Mode::ReadOnlySnapshot);
            ontology::get(
                s.workspace().get(id).unwrap().session().unwrap(),
                RunOptions::background(),
            )
        });
        assert_eq!(document.wait().unwrap(), None);
        shell.update(cx, |s, cx| s.close_database(id, cx));
        cx.run_until_parked();
    }
}
