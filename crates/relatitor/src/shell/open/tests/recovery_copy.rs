//! A disposable three-node graph with an incoming and outgoing edge (#721).
use super::*;
use crate::shell::tests::{focused_label, press};
use relatitor_core::{
    edit::{Change, ElementId},
    result::Value,
    session::{Params, RunOptions},
};

fn example(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    let writer = relate::Database::open(path.to_str().unwrap()).unwrap();
    writer.connect().unwrap().query(
        "CREATE (:End {name: 'In'})-[:INTO]->(:Middle {name: 'Original'})-[:OUT]->(:End {name: 'Out'})",
    ).unwrap();
    writer.checkpoint().unwrap();
    path
}

fn read(s: &Shell, id: DatabaseId, statement: &str) -> Vec<Vec<Value>> {
    s.workspace()
        .get(id)
        .unwrap()
        .session()
        .unwrap()
        .run(statement, Params::new(), RunOptions::background())
        .wait()
        .unwrap()
        .rows
}

const MIDDLE: &str = "MATCH (n:Middle) RETURN id(n), n.name LIMIT 2";
const EDGES: &str = "MATCH (a)-[r]->(b) RETURN a.name, type(r), b.name ORDER BY a.name LIMIT 3";

fn stage(shell: &Entity<Shell>, path: &Path, cx: &mut VisualTestContext) -> DatabaseId {
    cx.simulate_accessibility_activation();
    let id = edit_copy(shell, path, cx);
    shell.update(cx, |s, cx| {
        let Value::Integer(node) = read(s, id, MIDDLE)[0][0] else {
            panic!("middle node")
        };
        s.edits.stage_mut(id).unwrap().push(Change::DeleteNode {
            id: ElementId::Stored(node),
            detach: true,
        });
        cx.notify();
    });
    wait_until(shell, cx, "checked", |s| s.edits.validation(id).is_some());
    palette_action("Review staged changes", cx);
    assert!(shell.read_with(cx, |s, _| s.edits.checkpoint_for_test(id)));
    id
}

fn visible(selector: &'static str, cx: &mut VisualTestContext) {
    for _ in 0..250 {
        cx.run_until_parked();
        if let Some(bounds) = cx.debug_bounds(selector) {
            assert!(
                bounds.left() >= px(0.) && bounds.right() <= px(1280.),
                "{selector} {bounds:?}"
            );
            assert!(
                bounds.top() >= px(0.) && bounds.bottom() <= px(800.),
                "{selector} {bounds:?}"
            );
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("{selector} missing");
}

#[gpui::test]
fn verified_backup_reopens_only_the_original_subgraph(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let dir = scratch("recovery");
        let path = example(&dir, "source");
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(theme, None, &mut app);
        let id = stage(&shell, &path, cx);
        let (middle, edges) = shell.read_with(cx, |s, _| (read(s, id, MIDDLE), read(s, id, EDGES)));
        assert_eq!(middle[0][1], Value::String("Original".into()));
        assert_eq!(edges.len(), 2);
        let checkpoint = theme == ThemeChoice::Dark;
        if !checkpoint {
            click("review-checkpoint", cx);
        }
        // An incomplete scan must keep the delete staged and allow a fresh
        // review once the directory can be enumerated.
        click("backup-review", cx);
        visible("backup-path", cx);
        assert_eq!(focused_label(cx), "Create verified backup");
        assert!(!drawn("backup-review", cx));
        let invalid = path.join(".cypherlite/wal");
        std::fs::create_dir_all(invalid.parent().unwrap()).unwrap();
        std::fs::write(&invalid, "not a directory").unwrap();
        click("backup-create", cx);
        visible("backup-failed", cx);
        assert!(!drawn("backup-verified", cx));
        palette_action("Commit reviewed changes", cx);
        shell.read_with(cx, |s, _| {
            assert!(!s.edits.busy(id));
            assert_eq!(s.edits.stage(id).unwrap().len(), 1);
            assert_eq!(read(s, id, EDGES), edges);
        });
        std::fs::remove_file(invalid).unwrap();

        palette_action("Review backup destination", cx);
        visible("backup-path", cx);
        assert_eq!(focused_label(cx), "Create verified backup");
        let tree = cx.update(|w, _| w.debug_a11y_tree_json().unwrap());
        assert!(tree.contains("source-backup-"));
        press("enter", cx);
        visible("backup-verified", cx);
        assert!(!drawn("backup-create", cx) && !drawn("backup-skip", cx));
        visible("review-commit", cx);
        shell.read_with(cx, |s, _| {
            assert_eq!(s.edits.checkpoint_for_test(id), checkpoint);
            assert_eq!(s.edits.stage(id).unwrap().len(), 1);
            assert_eq!(read(s, id, EDGES), edges);
            assert!(!s.receipts.contains_key(&id));
        });
        palette_action("Commit reviewed changes", cx);
        visible("receipt-backup", cx);
        shell.read_with(cx, |s, _| {
            assert!(read(s, id, MIDDLE).is_empty());
            assert!(read(s, id, EDGES).is_empty());
        });
        palette_action("Open backup from the commit receipt", cx);
        let copy = shell.read_with(cx, |s, _| s.workspace().active_id().unwrap());
        assert_ne!(copy, id);
        wait_until(&shell, cx, "backup opened", |s| settled(s, &[copy]));
        shell.update(cx, |s, cx| {
            assert_eq!(s.route.mode(), Mode::ReadOnlySnapshot);
            assert_eq!(read(s, copy, MIDDLE), middle);
            assert_eq!(read(s, copy, EDGES), edges);
            s.close_database(copy, cx);
            s.close_database(id, cx);
        });
        wait_until(&shell, cx, "closed", |s| s.workspace().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[gpui::test]
fn a_locked_bundle_keeps_the_stage_and_writer(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let dir = scratch("recovery-bundle");
        let path = example(&dir, "source.rl");
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(theme, None, &mut app);
        let id = stage(&shell, &path, cx);
        visible("backup-locked", cx);
        visible("review-commit", cx);
        assert!(!drawn("backup-review", cx) && !drawn("backup-create", cx));
        palette_action("Copy staged changes as a script", cx);
        shell.read_with(cx, |s, _| {
            assert_eq!(s.route.mode(), Mode::Editing);
            assert_eq!(s.edits.stage(id).unwrap().len(), 1);
            assert_eq!(read(s, id, EDGES).len(), 2);
        });
        click("review-discard", cx);
        click("review-discard-confirm", cx);
        shell.update(cx, |s, cx| s.close_database(id, cx));
        wait_until(&shell, cx, "closed", |s| s.workspace().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[gpui::test]
fn a_changed_stage_needs_new_verification_even_after_redo(cx: &mut TestAppContext) {
    let dir = scratch("recovery-redo");
    let path = example(&dir, "source");
    let (shell, cx) = open_shell(ThemeChoice::Dark, None, cx);
    let id = stage(&shell, &path, cx);
    click("backup-review", cx);
    click("backup-create", cx);
    visible("backup-verified", cx);
    click("review-undo", cx);
    click("review-redo", cx);
    wait_until(&shell, cx, "checked again", |s| {
        s.edits.validation(id).is_some()
    });
    visible("backup-failed", cx);
    assert!(!drawn("backup-verified", cx));
    palette_action("Commit reviewed changes", cx);
    shell.read_with(cx, |s, _| {
        assert!(!s.edits.busy(id));
        assert_eq!(s.edits.stage(id).unwrap().len(), 1);
        assert_eq!(read(s, id, EDGES).len(), 2);
        assert!(!s.receipts.contains_key(&id));
    });
    click("backup-skip", cx);
    assert!(drawn("backup-review", cx));
    assert!(shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().len() == 1));
    click("review-discard", cx);
    click("review-discard-confirm", cx);
    shell.update(cx, |s, cx| s.close_database(id, cx));
    wait_until(&shell, cx, "closed", |s| s.workspace().is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[gpui::test]
fn replaced_backup_holds_the_delete_until_explicit_skip(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let dir = scratch("recovery-skip");
        let path = example(&dir, "source");
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(theme, None, &mut app);
        let id = stage(&shell, &path, cx);
        click("backup-review", cx);
        click("backup-create", cx);
        visible("backup-verified", cx);
        let backup = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| path.extension().is_some_and(|ext| ext == "rl"))
            .unwrap();
        std::fs::rename(&backup, backup.with_extension("original")).unwrap();
        std::fs::write(&backup, "replacement").unwrap();
        click("review-commit", cx);
        visible("backup-failed", cx);
        assert!(drawn("review-error", cx));
        shell.read_with(cx, |s, _| {
            assert_eq!(s.edits.stage(id).unwrap().len(), 1);
            assert_eq!(read(s, id, EDGES).len(), 2);
        });
        palette_action("Continue review without a backup", cx);
        assert_eq!(focused_label(cx), "Review backup…");
        click("review-commit", cx);
        visible("commit-receipt", cx);
        assert!(!drawn("receipt-backup", cx) && !drawn("receipt-inspect-0", cx));
        shell.update(cx, |s, cx| {
            assert!(read(s, id, EDGES).is_empty());
            s.close_database(id, cx);
        });
        wait_until(&shell, cx, "closed", |s| s.workspace().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
