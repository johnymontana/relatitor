//! The header uses the editor's vault check before asking for a writer (#715).
use super::*;
use crate::shell::tests::{focused_label, press};
use relatitor_core::{session::Store, shell::DatabaseTab};

#[gpui::test]
fn plain_notes_explain_the_restriction_on_every_tab(cx: &mut TestAppContext) {
    let notes = scratch("plain-notes");
    std::fs::write(notes.join("One.md"), "# First note").unwrap();
    std::fs::write(notes.join("Two.md"), "# Second note").unwrap();
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(theme, None, &mut app);
        cx.simulate_accessibility_activation();
        let id = shell.update(cx, |s, cx| s.open_recent(&notes, cx));
        wait_until(&shell, cx, "open", |s| settled(s, &[id]));
        for tab in DatabaseTab::ALL {
            shell.update(cx, |s, cx| s.select_tab(tab, cx));
            redraw(&shell, cx);
            assert!(!drawn("edit-toggle", cx) && !drawn("retry-open", cx));
            let trigger = cx.debug_bounds("vault-why").expect("Why read-only?");
            assert!(trigger.left() > cx.debug_bounds("mode-pill").unwrap().right());
            // Dismissing the menu puts focus on the database name.
            click("database-menu-trigger", cx);
            press("escape tab", cx);
            assert_eq!(focused_label(cx), "Why read-only?");
            press("enter", cx);
            let panel = cx.debug_bounds("vault-explanation").unwrap();
            assert!(panel.top() >= trigger.bottom() && panel.bottom() <= px(800.));
            assert!(panel.left() >= px(0.) && panel.right() <= px(1280.));
            let tree = cx.update(|w, _| w.debug_a11y_tree_json().unwrap());
            assert!(tree.contains(Store::VAULT_READ_ONLY));
            assert!(tree.contains("open the new file"));
            press("escape", cx);
            assert_eq!(focused_label(cx), "Why read-only?");
            assert!(!drawn("vault-explanation", cx));
        }
        shell.update(cx, |s, cx| {
            s.toggle_edit(cx);
            assert_eq!(s.workspace().active().unwrap().state(), &OpenState::Open);
            assert_eq!(s.route.mode(), Mode::ReadOnlySnapshot);
        });
        redraw(&shell, cx);
        assert!(drawn("vault-explanation", cx));
        press("tab", cx);
        assert_eq!(focused_label(cx), "Back up and convert…");
        press("enter", cx);
        assert!(!drawn("vault-explanation", cx));
        assert!(drawn("backup-panel", cx));
        shell.read_with(cx, |s, cx| {
            assert_eq!(s.route.tab(), DatabaseTab::Operate);
            let panel = s.operate.get(id).unwrap();
            assert!(!panel.is_running());
            assert_eq!(panel.source, notes);
            assert!(!panel.plan(cx).target.starts_with(&notes));
        });
        shell.update(cx, |s, cx| s.close_database(id, cx));
        wait_until(&shell, cx, "closed", |s| s.workspace().is_empty());
        assert_eq!(std::fs::read_dir(&notes).unwrap().count(), 2);
        assert_eq!(
            std::fs::read_to_string(notes.join("One.md")).unwrap(),
            "# First note"
        );
        assert_eq!(
            std::fs::read_to_string(notes.join("Two.md")).unwrap(),
            "# Second note"
        );
    }
    std::fs::remove_dir_all(notes).ok();
}

#[gpui::test]
fn checkpointed_vault_and_bundle_offer_edit_and_a_lock_can_be_retried(cx: &mut TestAppContext) {
    let dir = scratch("writable-stores");
    let vault = dir.join("vault");
    let file = dir.join("notes.rl");
    for (path, snapshot_codec) in [
        (&vault, Some(relate::SnapshotCodecKind::Markdown)),
        (&file, None),
    ] {
        let db = relate::Database::open_with(
            path.to_str().unwrap(),
            relate::OpenOptions {
                snapshot_codec,
                ..Default::default()
            },
        )
        .unwrap();
        db.connect()
            .unwrap()
            .query("CREATE (:Note {name: 'One'})")
            .unwrap();
        db.checkpoint().unwrap();
    }
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(theme, None, &mut app);
        for path in [&vault, &file] {
            let lock =
                (path == &file).then(|| relate::Database::open(path.to_str().unwrap()).unwrap());
            let id = shell.update(cx, |s, cx| s.open_recent(path, cx));
            wait_until(&shell, cx, "opened or locked", |s| settled(s, &[id]));
            if let Some(writer) = lock {
                redraw(&shell, cx);
                assert!(drawn("database-locked", cx) && !drawn("vault-why", cx));
                drop(writer);
                click("retry-open", cx);
                wait_until(&shell, cx, "retry", |s| settled(s, &[id]));
            }
            assert_eq!(state(&shell, id, cx), Some(OpenState::Open));
            redraw(&shell, cx);
            assert!(!drawn("vault-why", cx) && !drawn("retry-open", cx));
            click("edit-toggle", cx);
            wait_until(&shell, cx, "editing", editing);
            shell.update(cx, |s, cx| s.close_database(id, cx));
            wait_until(&shell, cx, "closed", |s| s.workspace().is_empty());
        }
    }
    std::fs::remove_dir_all(dir).ok();
}
