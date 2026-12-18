//! Exercise the real action, close veto and focus behaviour at the GPUI boundary.
use super::*;
use crate::shell::tests::{focused_label, press};
use crate::{
    Quit,
    shell::{ShowFleet, ShowSettings, edit::review::CommitChanges},
};
use relatitor_core::{
    edit::{Change, ElementId},
    engine::RelateEngine,
    result::{Map, Value},
    session::RunOptions,
    shell::{Selected, open_session},
};

#[gpui::test]
fn all_routes_protect_both_leases_and_only_discard_on_request(cx: &mut TestAppContext) {
    let Some(source) = fixture("ontology.rl") else {
        return;
    };
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let dir = scratch("quit");
        let file = dir.join("ontology.rl");
        let other = dir.join("second.rl");
        copy_store(&source, &file);
        copy_store(&source, &other);
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(theme, None, &mut app);
        cx.simulate_accessibility_activation();
        let a = edit_copy(&shell, &file, cx);
        let b = edit_copy(&shell, &other, cx);
        let selected = Selected::Label("Person".into());
        shell.update(cx, |s, cx| {
            let stage = s.edits.stage_mut(a).unwrap();
            let person = stage.create_node(
                vec!["Person".into()],
                Map::from([
                    ("id".into(), Value::Integer(90)),
                    ("name".into(), Value::String("Person 90".into())),
                ]),
            );
            stage.create_relationship(person, ElementId::Stored(20), "KNOWS".into(), Map::new());
            s.edits
                .stage_mut(b)
                .unwrap()
                .create_node(vec!["Company".into()], Map::new());
            s.route
                .workspace_mut()
                .active_mut()
                .unwrap()
                .select(Some(selected.clone()));
            cx.notify();
        });
        cx.run_until_parked();
        press("tab", cx);
        let previous = cx.update(|w, cx| w.focused(cx).unwrap());
        #[cfg(target_os = "macos")]
        press("cmd-q", cx);
        #[cfg(not(target_os = "macos"))]
        cx.dispatch_action(Quit);
        let bounds = cx.debug_bounds("quit-dialog").expect("prompt for shortcut");
        assert!(bounds.origin.x > px(0.) && bounds.right() < px(1280.));
        assert!(bounds.origin.y > px(0.) && bounds.bottom() < px(800.));
        assert!(drawn("quit-row-0-2", cx) && drawn("quit-row-1-1", cx));
        let cancel = cx.update(|w, cx| w.focused(cx).unwrap());
        cx.dispatch_action(Quit);
        assert!(!cx.simulate_close());
        cx.dispatch_action(ShowSettings);
        cx.dispatch_action(CommitChanges);
        assert!(cx.update(|w, _| cancel.is_focused(w)));
        press("tab shift-tab", cx);
        assert!(cx.update(|w, _| cancel.is_focused(w)));
        press("escape", cx);
        assert!(!drawn("quit-dialog", cx));
        assert!(cx.update(|w, _| previous.is_focused(w)));
        shell.read_with(cx, |s, _| {
            assert_eq!(s.route.scope(), Scope::Database);
            assert_eq!(s.workspace().active_id(), Some(b));
            assert_eq!(s.workspace().active().unwrap().selection(), Some(&selected));
            assert_eq!(s.edits.stage(a).unwrap().len(), 2);
            assert_eq!(s.edits.stage(b).unwrap().len(), 1);
        });
        cx.dispatch_action(ShowFleet);
        assert!(!cx.simulate_close());
        cx.run_until_parked();
        assert!(drawn("quit-row-0-2", cx) && drawn("quit-row-1-1", cx));
        press("enter", cx);
        assert!(!drawn("quit-dialog", cx));
        assert_eq!(shell.read_with(cx, |s, _| s.route.scope()), Scope::Fleet);
        for path in [&file, &other] {
            assert!(matches!(
                relate::Database::open(path.to_str().unwrap()),
                Err(relate::Error::Locked(_))
            ));
        }
        cx.dispatch_action(Quit);
        press("tab enter", cx);
        assert!(drawn("review-close", cx));
        assert_eq!(
            shell.read_with(cx, |s, _| s.workspace().active_id()),
            Some(a)
        );
        cx.dispatch_action(Quit);
        press("shift-tab", cx);
        assert_eq!(focused_label(cx), "Discard and quit");
        press("enter", cx);
        redraw(&shell, cx);
        assert!(!drawn("quit-dialog", cx));
        // GPUI's test platform has a no-op quit. Drive its actual shutdown hook.
        cx.cx.update(|cx| cx.shutdown());
        for path in [&file, &other] {
            let reader = open_session(&RelateEngine, &DatabaseRef::from_path(path)).unwrap();
            let rows = reader
                .run(
                    "MATCH (p:Person) RETURN count(p), max(p.id)",
                    Map::new(),
                    RunOptions::default(),
                )
                .wait()
                .unwrap()
                .rows;
            assert_eq!(rows, [[Value::Integer(30), Value::Integer(29)]]);
            drop(reader);
            drop(relate::Database::open(path.to_str().unwrap()).expect("lease released"));
        }
        std::fs::remove_dir_all(dir).ok();
    }
}

#[gpui::test]
fn closing_a_review_target_during_quit_keeps_the_remaining_stage(cx: &mut TestAppContext) {
    let Some(source) = fixture("ontology.rl") else {
        return;
    };
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let dir = scratch("quit-closed-target");
        let first = dir.join("first.rl");
        let second = dir.join("second.rl");
        copy_store(&source, &first);
        copy_store(&source, &second);
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(theme, None, &mut app);
        cx.simulate_accessibility_activation();
        let a = edit_copy(&shell, &first, cx);
        let b = edit_copy(&shell, &second, cx);
        shell.update(cx, |s, cx| {
            for (id, count) in [(a, 2), (b, 1)] {
                for _ in 0..count {
                    s.edits
                        .stage_mut(id)
                        .unwrap()
                        .create_node(vec!["Company".into()], Map::new());
                }
            }
            cx.notify();
        });
        cx.dispatch_action(Quit);
        redraw(&shell, cx);
        assert!(drawn("quit-row-0-2", cx) && drawn("quit-row-1-1", cx));

        shell.update(cx, |s, cx| {
            // A clean editor can close once its stage has been cleared.
            s.edits.stage_mut(a).unwrap().clear();
            s.close_database(a, cx);
        });
        wait_until(&shell, cx, "first editor closed", |s| {
            s.workspace().get(a).is_none()
        });
        redraw(&shell, cx);
        assert!(!drawn("quit-row-0-2", cx) && !drawn("quit-row-1-1", cx));
        assert!(drawn("quit-row-0-1", cx));
        press("tab enter", cx);
        assert!(drawn("review-close", cx));
        shell.read_with(cx, |s, _| {
            assert_eq!(s.workspace().active_id(), Some(b));
            assert_eq!(s.edits.stage(b).unwrap().len(), 1);
        });
        std::fs::remove_dir_all(dir).ok();
    }
}

#[gpui::test]
fn quit_during_commit_rechecks_the_outcome(cx: &mut TestAppContext) {
    let dir = scratch("quit-commit");
    let Some((folder, _)) = basic_copies(&dir) else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, None, cx);
    let id = edit_copy(&shell, &folder, cx);
    shell.update(cx, |s, cx| {
        // A Person with incident edges cannot be deleted without DETACH.
        s.edits.stage_mut(id).unwrap().push(Change::DeleteNode {
            id: ElementId::Stored(20),
            detach: false,
        });
        s.open_review(id, cx);
        cx.notify();
    });
    wait_until(&shell, cx, "checked", |s| s.edits.validation(id).is_some());
    redraw(&shell, cx);
    // Dispatch both before the executor can deliver the transaction result.
    cx.update(|w, cx| {
        w.dispatch_action(Box::new(CommitChanges), cx);
        w.dispatch_action(Box::new(Quit), cx);
    });
    assert!(shell.read_with(cx, |s, _| s.edits.busy(id) && s.quit.is_some()));
    wait_until(&shell, cx, "failed commit", |s| !s.edits.busy(id));
    redraw(&shell, cx);
    assert!(drawn("quit-row-0-1", cx));
    press("escape", cx);
    assert!(drawn("review-error", cx));

    // Now submit a valid replacement and quit again before it finishes.
    shell.update(cx, |s, cx| {
        let stage = s.edits.stage_mut(id).unwrap();
        stage.clear();
        stage.create_node(vec!["Company".into()], Map::new());
        cx.notify();
    });
    wait_until(&shell, cx, "replacement checked", |s| {
        s.edits.validation(id).is_some()
    });
    redraw(&shell, cx);
    cx.update(|w, cx| {
        w.dispatch_action(Box::new(CommitChanges), cx);
        w.dispatch_action(Box::new(Quit), cx);
    });
    assert!(shell.read_with(cx, |s, _| s.edits.busy(id) && s.quit.is_some()));
    wait_until(&shell, cx, "successful commit", |s| !s.edits.busy(id));
    redraw(&shell, cx);
    assert!(shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().is_empty()));
    assert!(!drawn("quit-dialog", cx));
    cx.cx.update(|cx| cx.shutdown());
    std::fs::remove_dir_all(dir).ok();
}

#[gpui::test]
fn clean_quit_does_not_prompt_and_flushes_settings(cx: &mut TestAppContext) {
    let dir = scratch("clean-quit");
    let (shell, cx) = open_shell(ThemeChoice::Light, Some(SettingsStore::at(&dir)), cx);
    cx.dispatch_action(Quit);
    assert!(!drawn("quit-dialog", cx));
    assert!(shell.read_with(cx, |s, _| s.quit.is_none()));
    cx.cx.update(|cx| cx.shutdown());
    assert!(SettingsStore::at(&dir).load_app().shell.window.is_some());
    std::fs::remove_dir_all(dir).ok();
}
