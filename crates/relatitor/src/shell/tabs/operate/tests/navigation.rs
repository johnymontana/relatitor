use super::super::import;
use super::*;
use crate::shell::{Side, tests::press};
use relatitor_core::{operate::import::Source, shell::INSPECTOR};

#[gpui::test]
fn operate_navigation_preserves_forms_search_and_each_database_position(cx: &mut TestAppContext) {
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let Some((tmp, store)) = copy_of("basic") else {
            return;
        };
        let Some((_other, second)) = copy_of("basic.rl") else {
            return;
        };
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(choice, &mut app);
        cx.simulate_resize(size(px(1280.), px(800.)));
        let id = open_operate(&shell, &store, cx);
        settle(&shell, cx, "settings", settings_read(id));
        for tab in [
            "tab-Serve",
            "tab-Back up",
            "tab-Sync",
            "tab-Import",
            "tab-Extensions",
            "tab-Limits",
        ] {
            let bar = cx.debug_bounds("operate-navigation").unwrap();
            let bounds = cx.debug_bounds(tab).unwrap();
            assert!(
                bar.contains(&bounds.center()),
                "{tab} {bounds:?} outside {bar:?}"
            );
        }
        click("tab-Limits", cx);
        heading_visible("limits-panel", cx);
        press(crate::shell::keys("cmd-shift-o", "ctrl-shift-o"), cx);
        assert!(drawn("operate-choice-Limits and durability", cx));
        assert!(!drawn("operate-choice-Engine settings", cx));
        cx.simulate_input("i");
        let heading = cx
            .debug_bounds("operate-choice-Limits and durability")
            .unwrap();
        let child = cx.debug_bounds("operate-choice-Engine settings").unwrap();
        assert!(heading.top() < child.top());
        click("operate-choice-Engine settings", cx);
        assert!(!drawn("operate-section-picker", cx));
        heading_visible("engine-settings", cx);
        let search = shell.read_with(cx, |shell, _| {
            shell
                .operate
                .engine_settings
                .get(id)
                .unwrap()
                .search
                .clone()
        });
        assert!(cx.update(|window, cx| search.focus_handle(cx).is_focused(window)));
        cx.simulate_input("snapshot");
        press(crate::shell::keys("cmd-shift-o", "ctrl-shift-o"), cx);
        press("escape", cx);
        assert!(cx.update(|window, cx| search.focus_handle(cx).is_focused(window)));
        jump_to("import", cx);
        heading_visible("import-panel", cx);

        let path = tmp.0.join("People.csv");
        std::fs::write(&path, "id,name\n1,A\n2,B\n").unwrap();
        shell.update(cx, |s, cx| {
            import::add_for_test(s, id, Source::inspect(&path).unwrap(), cx)
        });
        redraw(&shell, cx);
        click("import-name-1", cx);
        press(crate::shell::keys("cmd-a", "ctrl-a"), cx);
        cx.simulate_input("person");
        let header = |cx: &mut VisualTestContext| {
            shell.read_with(cx, |s, cx| import::header_for_test(s, id, cx))
        };
        let draft = header(cx);
        assert!(draft.contains("person"));
        click("import-type-1", cx);
        press("down down down enter", cx);
        assert!(drawn("import-error-1", cx));
        heading_visible("import-panel", cx);

        shell.update(cx, |s, cx| {
            s.set_panel_width(Side::Right, INSPECTOR.max, cx)
        });
        cx.run_until_parked();
        assert!(!drawn("tab-Serve", cx));
        heading_visible("import-panel", cx);
        jump_to("serve", cx);
        heading_visible("serve-panel", cx);
        jump_to("engine settings", cx);
        heading_visible("engine-settings", cx);
        assert!(cx.update(|window, cx| search.focus_handle(cx).is_focused(window)));
        shell.read_with(cx, |s, cx| {
            assert_eq!(s.operate.engine_settings.get(id).unwrap().search, search);
            assert_eq!(search.read(cx).text(), "snapshot");
        });
        let second_id = open_operate(&shell, &second, cx);
        assert!(cx.update(|window, cx| shell.focus_handle(cx).is_focused(window)));
        heading_visible("serve-panel", cx);
        jump_to("serve", cx);
        click("operate-jump", cx);
        assert!(drawn("operate-section-picker", cx));
        cx.simulate_input("convert");
        press("tab enter", cx);
        heading_visible("backup-panel", cx);

        // A manual scroll must release the heading and retain the new
        // position even after switching to another store and back.
        let before = cx.debug_bounds("backup-panel").unwrap();
        let bar = cx.debug_bounds("operate-navigation");
        cx.simulate_event(gpui::ScrollEvent {
            position: before.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-60.))),
            ..Default::default()
        });
        redraw(&shell, cx);
        let scrolled = cx.debug_bounds("backup-panel").unwrap();
        assert!(scrolled.top() < before.top());
        assert_eq!(bar, cx.debug_bounds("operate-navigation"));
        shell.update(cx, |s, cx| s.activate_database(id, cx));
        cx.run_until_parked();
        assert!(cx.update(|window, cx| shell.focus_handle(cx).is_focused(window)));
        heading_visible("engine-settings", cx);
        assert_eq!(
            search.read_with(cx, |input, _| input.text().to_owned()),
            "snapshot"
        );
        shell.update(cx, |s, cx| s.show_import(cx));
        redraw(&shell, cx);
        heading_visible("import-panel", cx);
        assert!(drawn("import-error-1", cx));
        assert!(header(cx).contains("person:int"));
        shell.update(cx, |s, cx| s.activate_database(second_id, cx));
        cx.run_until_parked();
        assert_eq!(
            cx.debug_bounds("backup-panel").unwrap().top(),
            scrolled.top()
        );
        // A picker is discarded when its database stops showing.
        click("operate-jump", cx);
        assert!(drawn("operate-section-picker", cx));
        shell.update(cx, |s, cx| s.activate_database(id, cx));
        cx.run_until_parked();
        assert!(!drawn("operate-section-picker", cx));

        // Closing drops the forms before the next render. Their last rendered
        // root still identifies the departing focus.
        jump_to("engine settings", cx);
        assert!(cx.update(|window, cx| search.focus_handle(cx).is_focused(window)));
        drop(search);
        shell.update(cx, |s, cx| s.close_database(id, cx));
        cx.run_until_parked();
        assert!(cx.update(|window, cx| shell.focus_handle(cx).is_focused(window)));
        assert!(shell.read_with(cx, |s, _| {
            !s.operate.navigation.contains_key(&id) && !s.operate.imports.contains_key(&id)
        }));

        // An explicit blur at the point of departure suppresses restoration.
        jump_to("engine settings", cx);
        cx.update(|window, cx| {
            shell.update(cx, |s, cx| s.close_database(second_id, cx));
            window.blur(cx);
        });
        cx.run_until_parked();
        assert!(cx.update(|window, cx| window.focused(cx).is_none()));
    }
}

#[gpui::test]
fn operate_navigation_remote_availability_does_not_create_local_forms(cx: &mut TestAppContext) {
    use relatitor_core::engine::RelateEngine;
    use relatitor_core::session::{Location, Session};
    use relatitor_core::shell::Mode;

    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let (shell, cx) = open_shell(theme, cx);
        // Use an in-memory reader with a remote workspace mode. No HTTP
        // transport or subprocess is needed to exercise the navigation guard.
        let session = || Session::open_snapshot(&RelateEngine, &Location::Memory).unwrap();
        let id = shell.update(cx, |s, cx| {
            let workspace = s.route.workspace_mut();
            let id = workspace.begin_open(DatabaseRef::from_path(Path::new("remote-test.rl")));
            assert!(workspace.finish_open(id, Ok(session())).is_none());
            assert!(
                workspace
                    .swap_session(id, session(), Mode::Remote)
                    .ok()
                    .flatten()
                    .is_some()
            );
            s.show_import(cx);
            s.show_sync(cx);
            s.show_extensions(cx);
            id
        });
        redraw(&shell, cx);
        assert!(drawn("remote-operate", cx));
        assert!(!drawn("operate-navigation", cx));
        cx.update(|window, cx| {
            shell.update(cx, |s, cx| {
                s.show_back_up(window, cx);
                s.show_serve(window, cx);
                s.pick_operate_section(window, cx);
            })
        });
        cx.run_until_parked();
        assert!(!drawn("operate-section-picker", cx));
        shell.read_with(cx, |s, _| {
            assert!(!s.operate.navigation.contains_key(&id));
            assert!(!s.operate.imports.contains_key(&id));
            assert!(!s.operate.sync.panels.contains_key(&id));
            assert!(!s.operate.extensions.contains_key(&id));
            assert!(s.operate.get(id).is_none());
            assert!(s.serve.get(id).is_none());
        });
    }
}
