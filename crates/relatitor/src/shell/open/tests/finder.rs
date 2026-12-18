//! Finder's open requests reach the main window's shell (macOS only): repeats
//! bring an open session forward, failures stay separate, and nothing arrives
//! after the window has closed.
use super::*;
use crate::finder;
use relatitor_core::shell::{DatabaseTab, Selected};

#[gpui::test]
fn finder_reactivates_pending_and_edited_databases_and_keeps_failures_separate(
    cx: &mut TestAppContext,
) {
    let Some(source) = fixture("basic.rl") else {
        return;
    };
    let dir = scratch("finder");
    let file = dir.join("Café #1 + 50%.RL");
    let other = dir.join("literal%20.rl");
    let missing = dir.join("missing.rl");
    let folder = dir.join("folder.rl");
    copy_store(&source, &file);
    copy_store(&source, &other);
    std::fs::create_dir(&folder).unwrap();
    let url = |path: &Path| url::Url::from_file_path(path).unwrap().to_string();
    let store = SettingsStore::at(dir.join("settings"));

    // Both requests are ready on the first poll, so the repeat of file
    // arrives while its snapshot is pending. It must become active again.
    let (enqueue, requests) = finder::channel();
    enqueue(vec![url(&file)]);
    enqueue(vec![url(&missing), url(&other), url(&file), url(&folder)]);
    let (shell, cx) = open_shell(ThemeChoice::Light, Some(store.clone()), cx);
    cx.deactivate_window();
    shell.update_in(cx, |_, window, cx| requests.listen(window, cx));
    wait_until(&shell, cx, "Finder opens settled", |s| {
        s.workspace().len() >= 3
            && s.workspace()
                .iter()
                .all(|db| db.state() != &OpenState::Opening)
    });
    let (id, other_id, failed) = shell.read_with(cx, |s, _| {
        let workspace = s.workspace();
        assert_eq!(workspace.len(), 3);
        let id = workspace.find(&file).unwrap();
        let other_id = workspace.find(&other).unwrap();
        let failed = workspace.find(&missing).unwrap();
        assert_eq!(workspace.active_id(), Some(id));
        for opened in [id, other_id] {
            let db = workspace.get(opened).unwrap();
            assert_eq!(db.state(), &OpenState::Open);
            assert_eq!(db.tab(), DatabaseTab::Overview);
            assert_eq!(db.mode(), Mode::ReadOnlySnapshot);
        }
        assert!(workspace.get(failed).unwrap().state().is_failed());
        (id, other_id, failed)
    });
    assert_eq!(cx.windows().len(), 1);
    cx.update(|window, cx| assert_eq!(cx.active_window(), Some(window.window_handle())));
    store.flush().unwrap();
    let recents = store.load_app().recents;
    assert_eq!(recents.len(), 2);
    assert!(recents.contains(&file) && recents.contains(&other));

    shell.update(cx, |s, cx| s.toggle_edit(cx));
    wait_until(&shell, cx, "editing", editing);
    let selected = Selected::Label("Person".into());
    let staged = shell.update(cx, |s, cx| {
        s.select_tab(DatabaseTab::Query, cx);
        s.navigate(cx, |route| route.select(Some(selected.clone())));
        let stage = s.edits.stage_mut(id).unwrap();
        stage.create_node(vec!["Person".into()], Default::default());
        let changes = stage.changes().cloned().collect::<Vec<_>>();
        s.activate_database(other_id, cx);
        changes
    });
    enqueue(vec![url(&file)]);
    wait_until(&shell, cx, "Finder reactivated the writer", |s| {
        s.workspace().active_id() == Some(id)
    });
    shell.read_with(cx, |s, _| {
        assert_eq!(s.workspace().len(), 3);
        assert!(editing(s));
        assert_eq!(s.route().tab(), DatabaseTab::Query);
        assert_eq!(s.route().selection(), Some(&selected));
        assert!(s.edits.stage(id).unwrap().changes().eq(&staged));
        assert_eq!(s.recents(), recents);
        assert!(s.workspace().get(failed).unwrap().state().is_failed());
    });
    shell.update(cx, |s, cx| {
        s.edits.stage_mut(id).unwrap().clear();
        s.close_database(id, cx);
    });
    wait_until(&shell, cx, "writer closed", |s| {
        s.workspace().get(id).is_none()
    });
    std::fs::remove_dir_all(dir).ok();
}

#[gpui::test]
fn finder_ignores_empty_batches_and_delivery_after_window_close(cx: &mut TestAppContext) {
    let (shell, cx) = open_shell(ThemeChoice::Dark, None, cx);
    let (enqueue, requests) = finder::channel();
    shell.update_in(cx, |_, window, cx| requests.listen(window, cx));
    cx.deactivate_window();
    enqueue(vec!["file://remote/path.rl".into()]);
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(cx.active_window(), None));
    cx.update(|window, _| window.remove_window());
    enqueue(vec!["file:///tmp/ignored.rl".into()]);
    cx.run_until_parked();
    assert!(cx.windows().is_empty());
    assert!(shell.read_with(cx, |s, _| s.workspace().is_empty()));
}
