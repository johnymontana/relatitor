//! Release example for #668. Keyboard activation at 1280 × 800 in each theme.
use super::super::tests::{Temp, click, open_contents, wait_for_schemas, window};
use super::*;
use crate::shell::{store, tests::press};
use gpui::{Focusable, TestAppContext};
use relatitor_core::{
    fleet::{Registry, Sources},
    settings::ThemeChoice,
};

#[gpui::test]
fn writer_owner_switches_to_the_editor_and_retry_reads_after_leave(cx: &mut TestAppContext) {
    use crate::shell::{ShowFleet, tests::focused_label};
    use relatitor_core::{
        result::Map,
        shell::{Mode, Scope},
    };

    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let root = Temp(std::env::temp_dir().join(format!(
            "relatitor-writer-owner-{choice:?}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        )));
        let stores = store::agent_context(&root.0).unwrap();
        let mut app = cx.new_app();
        let (shell, cx) = window(choice, None, &mut app);
        cx.simulate_accessibility_activation();
        let editor = shell.update(cx, |s, cx| s.open_recent(&stores.coding, cx));
        cx.run_until_parked();
        click(cx, "edit-toggle", false);
        shell.update(cx, |s, cx| {
            s.edits
                .stage_mut(editor)
                .unwrap()
                .create_node(vec!["Note".into()], Map::new());
            s.open_recent(&stores.docs, cx);
        });
        cx.run_until_parked();
        let snapshot = Registry::default().scan(&Sources {
            watched_folders: vec![root.0.clone()],
            ..Default::default()
        });
        shell.update(cx, |s, cx| {
            assert_ne!(s.workspace().active_id(), Some(editor));
            s.fleet.sources.watched_folders = vec![root.0.clone()];
            s.fleet.replace(snapshot, cx);
        });
        cx.dispatch_action(ShowFleet);
        cx.run_until_parked();
        open_contents(&shell, cx);
        let switch = cx.debug_bounds("compare-switch-1").unwrap();
        let retry = cx.debug_bounds("content-retry-1").unwrap();
        assert!(switch.right() <= retry.left() && switch.bottom() <= px(776.));
        assert!(cx.debug_bounds("compare-switch-0").is_none());
        click(cx, "content-run", false);
        click(cx, "content-queries", false);
        assert!(cx.debug_bounds("compare-switch-1").is_some());
        click(cx, "content-queries", false);
        click(cx, "content-pair-0-2", false);
        let switch = cx.debug_bounds("compare-switch-1").unwrap();
        assert!(switch.left() >= px(0.) && switch.right() <= px(1280.));
        assert!(switch.top() >= px(0.) && switch.bottom() <= px(776.));
        // Tab past B's row heading. The unavailable cells take no focus.
        press("tab tab", cx);
        assert_eq!(focused_label(cx), "Switch to database B · exporter.rl");
        press("enter", cx);
        shell.read_with(cx, |s, _| {
            assert_eq!(s.route.scope(), Scope::Database);
            assert_eq!(s.workspace().active_id(), Some(editor));
            assert_eq!(s.workspace().active().unwrap().mode(), Mode::Editing);
            assert_eq!(s.edits.stage(editor).unwrap().len(), 1);
        });
        assert!(matches!(
            relate::Database::open(stores.coding.to_str().unwrap()),
            Err(relate::Error::Locked(_))
        ));
        // The user must resolve the stage before leaving the writer.
        click(cx, "edit-toggle", false);
        shell.update(cx, |s, _| {
            assert!(s.edits.stage_mut(editor).unwrap().undo())
        });
        click(cx, "edit-toggle", false);
        cx.dispatch_action(ShowFleet);
        cx.run_until_parked();
        assert!(cx.debug_bounds("compare-switch-1").is_none());
        click(cx, "content-retry-1", false);
        wait_for_schemas(&shell, cx);
        assert!(cx.debug_bounds("content-label-1").is_some());
        assert!(cx.debug_bounds("content-retry-1").is_none());
        assert!(shell.read_with(cx, |s, cx| current(s).unwrap().can_compare(cx)));
    }
}

#[gpui::test]
fn readable_stores_compare_with_defaults_and_retry_requires_review(cx: &mut TestAppContext) {
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let root = Temp(std::env::temp_dir().join(format!(
            "relatitor-readable-{choice:?}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        )));
        let stores = store::agent_context(&root.0).unwrap();
        let sources = Sources {
            watched_folders: vec![root.0.clone()],
            ..Default::default()
        };
        let mut registry = Registry::default();
        let snapshot = registry.scan(&sources);
        let writer = relate::Database::open(stores.coding.to_str().unwrap()).unwrap();
        let mut app = cx.clone();
        let (shell, cx) = window(choice, None, &mut app);
        shell.update(cx, |s, cx| s.fleet.replace(snapshot, cx));
        cx.run_until_parked();
        open_contents(&shell, cx);
        assert!(cx.debug_bounds("compare-switch-1").is_none());
        assert!(cx.debug_bounds("content-label-1").is_none());
        let source = cx.debug_bounds("content-source-1").unwrap();
        let reason = cx.debug_bounds("content-unavailable-1").unwrap();
        let retry = cx.debug_bounds("content-retry-1").unwrap();
        assert!(source.right() <= reason.left() && reason.right() <= retry.left());
        assert!(retry.right() <= px(1280.) && retry.bottom() <= px(800.));
        let (label, names) = shell.read_with(cx, |s, _| {
            let tab = current(s).unwrap();
            assert_eq!(tab.mode, Mode::Names);
            assert!(matches!(tab.fields[1], Err(SessionError::Locked { .. })));
            let fields = |i: usize| tab.fields[i].as_ref().unwrap();
            (
                fields(0).label.clone(),
                [fields(0).name.clone(), fields(2).name.clone()],
            )
        });
        // Shift-Tab from the first label reaches Compare.
        cx.update(|window, cx| window.focus(&label.focus_handle(cx), cx));
        press("shift-tab enter", cx);
        assert!(cx.debug_bounds("content-pair-0-2").is_some());
        assert!(cx.debug_bounds("content-retry-1").is_some());
        shell.read_with(cx, |s, _| {
            let tab = current(s).unwrap();
            assert_eq!(tab.rows.pair, (0, 2));
            let columns = &tab.report.as_ref().unwrap().columns;
            assert_eq!(columns[0].queries.len(), 2);
            assert!(columns[1].queries.is_empty());
            assert_eq!(columns[2].queries.len(), 2);
            assert_eq!(columns[1].name, "exporter.rl");
        });
        // A retry while the writer is still active cannot offer an editor.
        click(cx, "content-retry-1", false);
        wait_for_schemas(&shell, cx);
        assert!(cx.debug_bounds("content-label-1").is_none());
        for name in &names {
            name.update(cx, |input, cx| input.set_text("project", cx));
        }
        drop(writer);
        shell.update(cx, |s, cx| s.fleet.replace(registry.scan(&sources), cx));
        cx.run_until_parked();
        click(cx, "content-run", false);
        shell.read_with(cx, |s, _| {
            let report = current(s).unwrap().report.as_ref().unwrap();
            assert!(report.columns[1].queries.is_empty());
            assert_eq!(report.matrix[0][2].unwrap().shared, 1);
        });
        click(cx, "content-fields", false);
        // Tab past A's suggestions to Retry B. B has no text editor.
        cx.update(|window, cx| window.focus(&names[0].focus_handle(cx), cx));
        press("tab tab enter", cx);
        wait_for_schemas(&shell, cx);
        assert!(cx.debug_bounds("content-label-1").is_some());
        shell.read_with(cx, |s, cx| {
            let tab = current(s).unwrap();
            assert!(tab.report.is_none() && tab.cancel.is_none());
            for i in [0, 2] {
                assert_eq!(tab.fields[i].as_ref().unwrap().read(cx).name, "project");
            }
        });
        // Two writers start after review. Only B can run this time.
        let _a = relate::Database::open(stores.docs.to_str().unwrap()).unwrap();
        let _c = relate::Database::open(stores.compatibility.to_str().unwrap()).unwrap();
        click(cx, "content-run", false);
        assert!(cx.debug_bounds("content-recovery").is_some());
        // Selecting the lone readable diagonal must keep the recovery advice.
        click(cx, "content-pair-1-1", false);
        assert!(cx.debug_bounds("content-summary").is_some());
        assert!(cx.debug_bounds("content-recovery").is_some());
        shell.read_with(cx, |s, _| {
            let report = current(s).unwrap().report.as_ref().unwrap();
            assert_eq!(report.columns[1].queries.len(), 2);
            for i in [0, 2] {
                assert!(report.columns[i].queries.is_empty());
            }
        });
        click(cx, "content-fields", false);
        assert!(cx.debug_bounds("content-recovery").is_some());
        click(cx, "content-run", false);
        assert!(cx.debug_bounds("content-label-1").is_some());
    }
}
