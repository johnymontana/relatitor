use super::super::demo_workspace::{Panel, Step};
use super::*;
use crate::shell::tests::press;

#[gpui::test]
fn demo_workspace_keyboard_search_cite_stage_discard_reset(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let temp = Temp(std::env::temp_dir().join(format!(
            "fleet-demo-{theme:?}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        )));
        fs::create_dir(&temp.0).unwrap();
        let personal = store::agent_context(&temp.0.join("personal")).unwrap();
        let original = [&personal.docs, &personal.coding, &personal.compatibility]
            .map(|p| fs::read(p).unwrap());
        let settings = SettingsStore::at(temp.0.join("settings"));
        let (shell, cx) = window(theme, Some(settings.clone()), &mut app);
        let before = settings.load_app();
        let focus = shell.read_with(cx, |s, _| s.fleet.demo_focus.clone());

        let visible = |cx: &mut VisualTestContext, selector: &'static str| {
            let bounds = cx
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("missing {selector}"));
            assert!(
                bounds.left() >= px(0.) && bounds.right() <= px(1280.),
                "{selector} {bounds:?}"
            );
            assert!(
                bounds.top() >= px(0.) && bounds.bottom() <= px(776.),
                "{selector} {bounds:?}"
            );
        };
        for _ in 0..2 {
            visible(cx, "demo-try");
            for _ in 0..32 {
                if cx.update(|w, _| focus.is_focused(w)) {
                    break;
                }
                press("tab", cx);
            }
            assert!(cx.update(|w, _| focus.is_focused(w)), "Try is a tab stop");
            press("enter", cx);
            visible(cx, "demo-cite");
            for id in ["demo-hit-0", "demo-hit-1", "demo-hit-2", "demo-reset"] {
                visible(cx, id);
            }
            let paths = shell.read_with(cx, |s, _| {
                let Some(Tool::Demo(Panel::Ready(Step::Search, demo))) = &s.fleet.tool else {
                    panic!()
                };
                demo.hits()
                    .iter()
                    .map(|hit| hit.origin.path().to_owned())
                    .collect::<Vec<_>>()
            });
            assert_eq!(paths.len(), 3);
            assert!(paths.iter().all(|p| p.exists() && !p.starts_with(&temp.0)));
            press("shift-tab tab enter", cx);
            visible(cx, "demo-stage");
            press("enter", cx);
            for id in ["demo-change-0", "demo-change-1", "demo-discard"] {
                visible(cx, id);
            }
            shell.read_with(cx, |s, _| {
                let Some(Tool::Demo(Panel::Ready(Step::Review(stage), _))) = &s.fleet.tool else {
                    panic!()
                };
                assert_eq!(stage.len(), 2);
                assert!(stage.script().contains("Docs · Decision D-17"));
                assert!(s.workspace().is_empty());
                assert!(s.recents().is_empty());
                assert!(s.fleet.sources.watched_folders.is_empty());
            });
            press("enter", cx);
            visible(cx, "demo-finish");
            assert!(cx.debug_bounds("demo-change-0").is_none());
            press("enter", cx);
            visible(cx, "demo-try");
            assert!(paths.iter().all(|p| !p.exists()));
            assert_eq!(settings.load_app(), before);
            assert!(settings.fleet_preferences().unwrap().is_empty());
            assert_eq!(
                original,
                [&personal.docs, &personal.coding, &personal.compatibility]
                    .map(|p| fs::read(p).unwrap())
            );
        }

        // A folder deliberately watched while the walkthrough is open is
        // personal, even though all three files have the example names.
        click(cx, "demo-try", false);
        let watched = temp.0.join("personal");
        shell.update(cx, |s, cx| {
            s.change_folders(vec![watched.clone()], false, cx)
        });
        click(cx, "demo-reset", false);
        assert!(cx.debug_bounds("demo-try").is_none());
        assert_eq!(settings.load_app().watched_folders, [watched]);
        assert_eq!(
            original,
            [&personal.docs, &personal.coding, &personal.compatibility]
                .map(|p| fs::read(p).unwrap())
        );
    }
}
