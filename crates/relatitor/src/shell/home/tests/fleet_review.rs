//! #704. Exercise the actual review actions and previews at 1280 × 800.
use super::*;
use crate::shell::{registry::registry, tests::press};
use relatitor_core::fleet::review::State;

fn action(shell: &Entity<Shell>, cx: &mut VisualTestContext, id: &str) {
    let action = registry().get(id).unwrap().action();
    let focus = shell.read_with(cx, |s, _| s.focus_handle.clone());
    cx.update(|window, cx| {
        window.focus(&focus, cx);
        window.dispatch_action(action, cx);
    });
    cx.run_until_parked();
}

fn wait(shell: &Entity<Shell>, cx: &mut VisualTestContext, selector: &'static str) {
    wait_for(shell, cx, selector, |cx| {
        cx.debug_bounds(selector).is_some()
    });
}

fn wait_for(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    expected: &str,
    ready: impl Fn(&mut VisualTestContext) -> bool,
) {
    for _ in 0..600 {
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
        if ready(cx) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!(
        "Timed out waiting for {expected}, notice {:?}",
        shell.read_with(cx, |s, _| s.fleet.notice.clone())
    );
}

fn write(path: &Path, statement: &str) {
    let db = relate::Database::open(path.to_str().unwrap()).unwrap();
    db.connect().unwrap().query(statement).unwrap();
    db.checkpoint().unwrap();
}

#[gpui::test]
fn fleet_review_filters_without_opening_tabs_and_shows_snapshot_evidence(cx: &mut TestAppContext) {
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let root = Temp(std::env::temp_dir().join(format!(
            "review-history-{choice:?}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        )));
        let watched = root.0.join("agents");
        fs::create_dir_all(&watched).unwrap();
        let path = watched.join("a");
        write(&path, "CREATE (:Decision {id:'D-17'})");
        write(&watched.join("b"), "CREATE (:Agent)");
        let settings = SettingsStore::at(root.0.join("settings"));
        settings.update_app(|app| {
            app.watch_folder(&watched);
        });
        let mut app = cx.new_app();
        let (shell, cx) = window(choice, Some(settings.clone()), &mut app);
        cx.simulate_accessibility_activation();
        wait(&shell, cx, "fleet-mark-reviewed");
        let mark = cx.debug_bounds("fleet-mark-reviewed").unwrap();
        assert!(mark.right() <= px(1280.) && mark.bottom() <= px(800.));
        fleet_accessibility::tab_to_grid(cx);
        press("space", cx);
        action(&shell, cx, "fleet.mark_reviewed");
        wait(&shell, cx, "fleet-read-additions");
        action(&shell, cx, "fleet.since_review");
        shell.read_with(cx, |s, _| {
            let table = &s.fleet.table;
            assert_eq!(table.entries().len(), 1);
            assert_eq!(table.preview().unwrap().name(), "b");
            assert!(table.selected().is_empty());
            assert_eq!(table.reviews().len(), 1);
        });
        click(cx, "fleet-since-review", false);
        write(&path, "CREATE (:Run {id:'run-2', name:'Second run'})");
        // An independent scan can miss the writer seen by the watcher. Its
        // delayed update would then correctly invalidate the evidence panel.
        wait_for(&shell, cx, "the watched checkpoint to advance", |cx| {
            shell.read_with(cx, |s, _| {
                let table = &s.fleet.table;
                table
                    .snapshot()
                    .rows
                    .iter()
                    .any(|row| row.name() == "a" && table.review_state(row) == State::Changed)
            })
        });
        click(cx, "fleet-cell-0-1", false);
        shell.read_with(cx, |s, _| {
            let table = &s.fleet.table;
            assert_eq!(table.review_state(table.preview().unwrap()), State::Changed);
        });
        action(&shell, cx, "fleet.read_additions");
        wait(&shell, cx, "fleet-evidence-link-0");
        click(cx, "fleet-evidence-link-0", false);
        assert!(cx.debug_bounds("fleet-review-properties").is_some());
        assert!(fleet_accessibility::tree(cx).to_string().contains("run-2"));
        click(cx, "fleet-cell-1-1", false);
        assert!(cx.debug_bounds("fleet-review-properties").is_none());
        click(cx, "fleet-clear-reviews", false);
        assert!(
            fleet_accessibility::tree(cx)
                .to_string()
                .contains("including missing files")
        );
        click(cx, "fleet-confirm-clear-reviews", false);
        shell.read_with(cx, |s, _| {
            assert!(s.fleet.table.reviews().is_empty());
            assert!(s.workspace().is_empty());
        });
        settings.flush().unwrap();
        assert!(
            settings
                .fleet_preferences()
                .unwrap()
                .values()
                .all(|p| p.review.is_none())
        );
    }
}
