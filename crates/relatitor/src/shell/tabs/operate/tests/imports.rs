use super::super::import;
use super::*;
use crate::shell::tests::press;
use relatitor_core::{
    cli::{CliRunner, SystemCli},
    operate::import::Source,
};

#[gpui::test]
fn import_columns_edits_both_views_and_requires_a_new_check(cx: &mut TestAppContext) {
    let installed = SystemCli::find().status().is_ready();
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let Some((tmp, store)) = copy_of("basic") else {
            return;
        };
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(choice, &mut app);
        cx.simulate_resize(size(px(1280.), px(800.)));
        let id = open_operate(&shell, &store, cx);
        let path = tmp.0.join("Project.csv");
        std::fs::write(&path, "id,name\n1,\"Blue, green\"\n2,Pear\n").unwrap();
        let target = store.with_file_name("imported.rl");
        shell.update(cx, |s, cx| {
            s.show_import(cx);
            import::add_for_test(s, id, Source::inspect(&path).unwrap(), cx);
        });
        redraw(&shell, cx);
        let header = |cx: &mut VisualTestContext| {
            shell.read_with(cx, |s, cx| import::header_for_test(s, id, cx))
        };
        let replace = |text: &str, cx: &mut VisualTestContext| {
            press(crate::shell::keys("cmd-a", "ctrl-a"), cx);
            cx.simulate_input(text);
            cx.run_until_parked();
        };
        let area = cx.debug_bounds("operate").unwrap();
        let sample = cx.debug_bounds("import-sample-1").unwrap();
        assert!(sample.size.width >= px(64.), "sample too narrow {sample:?}");
        for selector in [
            "import-role-0",
            "import-name-1",
            "import-type-1",
            "import-skip-1",
            "import-check",
        ] {
            let bounds = cx.debug_bounds(selector).unwrap();
            assert!(
                area.contains(&bounds.origin) && area.contains(&bounds.bottom_right()),
                "{selector} {bounds:?} outside {area:?}"
            );
        }
        assert!(!drawn("import-header", cx));
        click("import-name-1", cx);
        press("shift-tab enter", cx);
        press("down down enter", cx);
        assert_eq!(header(cx), "id:ID,name:ID");
        assert!(drawn("import-error-0", cx) && drawn("import-error-1", cx));
        press("enter", cx);
        press("down enter", cx);
        press("tab", cx);
        replace("title", cx);
        press("tab enter", cx);
        press("down down down enter", cx);
        assert_eq!(header(cx), "id:ID,title:int");
        assert!(drawn("import-error-1", cx));
        press("enter", cx);
        press("down down enter", cx);
        assert_eq!(header(cx), "id:ID,title:string");
        assert!(!drawn("import-error-1", cx));
        press("tab space", cx);
        assert_eq!(header(cx), "id:ID,:IGNORE");
        press("space", cx);
        assert_eq!(header(cx), "id:ID,title:string");
        press("shift-tab enter", cx);
        press("down escape", cx);
        assert_eq!(header(cx), "id:ID,title:string");

        // No header syntax was needed to reach a checkable mapping.
        let review_and_edit = |cx: &mut VisualTestContext| {
            click("import-check", cx);
            settle(&shell, cx, "column preview", |s, _| {
                import::stage(s, id) == "preview"
            });
            redraw(&shell, cx);
            assert!(drawn("import-run", cx) && !target.exists());
            click("import-edit", cx);
        };
        if installed {
            review_and_edit(cx);
            click("import-name-1", cx);
            replace("name", cx);
            assert_eq!(header(cx), "id:ID,name:string");
            assert!(!drawn("import-run", cx));
            review_and_edit(cx);
        } else {
            eprintln!("Skipping reviewed copies. Matching Relate CLI missing.");
        }
        click("import-advanced", cx);
        press("tab", cx);
        replace("id:ID(Project),name:int", cx);
        assert!(drawn("import-error-1", cx));
        assert!(!drawn("import-run", cx));
        click("import-type-1", cx);
        press("down down enter", cx);
        assert_eq!(header(cx), "id:ID(Project),name:string");
        click("import-skip-1", cx);
        assert_eq!(header(cx), "id:ID(Project),:IGNORE");
        click("import-header", cx);
        press("home", cx);
        cx.simulate_input("project_");
        cx.run_until_parked();
        click("import-skip-1", cx);
        assert_eq!(header(cx), "project_id:ID(Project),name:string");
        click("import-header", cx);
        replace("key:ID(Team),:IGNORE", cx);
        click("import-skip-1", cx);
        assert_eq!(header(cx), "key:ID(Team),name");
        click("import-header", cx);
        replace("key:ID(Team),:LABEL(Team)", cx);
        assert!(drawn("import-error-1", cx));
        assert!(!drawn("import-type-1", cx));
        assert!(!drawn("import-run", cx));
        assert!(!target.exists());
        shell.update(cx, |s, cx| {
            import::start(s, id, true, cx);
            assert_eq!(import::stage(s, id), "mapping");
        });
    }
}

#[gpui::test]
fn import_checks_before_writing_in_both_themes(cx: &mut TestAppContext) {
    let installed = SystemCli::find().status().is_ready();
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let Some((tmp, store)) = copy_of("basic") else {
            return;
        };
        let (shell, cx) = open_shell(choice, cx);
        let id = open_operate(&shell, &store, cx);
        let path = tmp.0.join("People.csv");
        std::fs::write(&path, "id,name\n1,A\n2,B\n").unwrap();
        let target = store.with_file_name("imported.rl");
        shell.update(cx, |s, cx| {
            s.show_import(cx);
            import::add_for_test(s, id, Source::inspect(&path).unwrap(), cx);
            import::start(s, id, true, cx);
            assert_eq!(import::stage(s, id), "mapping");
        });
        redraw(&shell, cx);
        assert!(drawn("import-check", cx));
        assert!(!drawn("import-run", cx));
        assert!(!target.exists());
        if !installed {
            eprintln!("Skipping live CLI portion. Matching Relate CLI missing.");
            continue;
        }
        shell.update(cx, |s, cx| import::start(s, id, false, cx));
        settle(&shell, cx, "import preview", |s, _| {
            import::stage(s, id) == "preview"
        });
        redraw(&shell, cx);
        assert!(drawn("import-run", cx));
        assert!(!target.exists());
        shell.update(cx, |s, cx| import::start(s, id, true, cx));
        settle(&shell, cx, "import done", |s, _| {
            import::stage(s, id) == "done"
        });
        redraw(&shell, cx);
        assert!(drawn("import-open", cx));
        assert!(target.is_file());
    }
}
