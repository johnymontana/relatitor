use super::*;
use crate::shell::tests::press;
use relatitor_core::fleet::Registry;

#[gpui::test]
fn across_counts_data_separately_from_locked_and_failed_stores(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!(
        "relatitor-across-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let stores = store::agent_context(&dir).unwrap();
    let _dir = Temp(dir);
    let _writer = relate::Database::open(stores.coding.to_str().unwrap()).unwrap();
    let snapshot = Registry::default().scan(&Sources {
        recents: vec![stores.docs, stores.coding, stores.compatibility],
        ..Default::default()
    });
    assert_eq!(snapshot.rows[1].status, Status::WriterActive);
    let run = if cfg!(target_os = "macos") {
        "cmd-enter"
    } else {
        "ctrl-enter"
    };
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let (shell, cx) = window(choice, None, &mut app);
        shell.update(cx, |s, cx| s.fleet.replace(snapshot.clone(), cx));
        cx.run_until_parked();
        click(cx, "fleet-check-0", false);
        click(cx, "fleet-check-2", true);
        click(cx, "fleet-query", false);
        click(cx, "fleet-review-start", false);

        for (statement, expected, grouped) in [
            (
                None,
                "Last run · 3 of 3 databases finished · 2 rows · 2 succeeded · 1 locked",
                true,
            ),
            (
                Some("MATCH ("),
                "Last run · 3 of 3 databases finished · 0 rows · 0 succeeded · 2 errors · 1 locked",
                false,
            ),
            (
                Some("UNWIND [] AS v RETURN v"),
                "Last run · 3 of 3 databases finished · 0 rows · 2 succeeded · 1 locked",
                true,
            ),
            (
                Some("UNWIND range(1, 1001) AS v RETURN null AS value"),
                "Last run · 3 of 3 databases finished · 2,000 of 2,002 rows shown · 2 succeeded · 1 locked",
                false,
            ),
        ] {
            shell.update_in(cx, |s, window, cx| {
                let Some(Tool::QueryAcross(tab)) = &s.fleet.tool else {
                    panic!("expected query tool");
                };
                if let Some(text) = statement {
                    tab.editor
                        .update(cx, |editor, cx| editor.set_text(text, cx));
                }
                window.focus(&tab.editor.focus_handle(cx), cx);
            });
            press(run, cx);
            let summary = wait_for_across(cx, expected);
            assert!(summary.left() >= px(0.) && summary.right() <= px(1280.));
            assert!(summary.top() >= px(0.) && summary.bottom() <= px(800.));
            let first = cx
                .debug_bounds("across-cell-0-0")
                .or_else(|| cx.debug_bounds("across-heading-0"))
                .unwrap();
            assert!(summary.bottom() <= first.top());
            // Leave the editor and pass the three target checkboxes.
            press("escape shift-tab shift-tab shift-tab", cx);
            // Back through the list and Run to Group.
            press("shift-tab shift-tab shift-tab space", cx);
            shell.read_with(cx, |s, _| {
                let Some(Tool::QueryAcross(tab)) = &s.fleet.tool else {
                    panic!("not in query")
                };
                assert_eq!(tab.grouped, grouped, "grouping {choice:?} {statement:?}");
            });
            assert!(cx.debug_bounds(expected).is_some(), "{expected}");
        }
    }
}

#[gpui::test]
fn across_groups_disclose_each_problem_once_and_fold_only_the_data(cx: &mut TestAppContext) {
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let dir = Temp(std::env::temp_dir().join(format!(
            "relatitor-across-groups-{choice:?}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        )));
        let stores = store::agent_context(&dir.0).unwrap();
        let mut snapshot = Registry::default().scan(&Sources {
            recents: vec![stores.docs, stores.coding.clone(), stores.compatibility],
            ..Default::default()
        });
        for row in &mut snapshot.rows {
            row.context.correction = Some("Agent".into());
        }
        let mut app = cx.new_app();
        let (shell, cx) = window(choice, None, &mut app);
        cx.simulate_accessibility_activation();
        shell.update(cx, |s, cx| s.fleet.replace(snapshot, cx));
        cx.run_until_parked();
        click(cx, "fleet-check-0", false);
        click(cx, "fleet-check-2", true);
        click(cx, "fleet-query", false);
        click(cx, "fleet-review-start", false);
        click(cx, "across-group", false);

        let edit = |text: &str, cx: &mut VisualTestContext| {
            shell.update_in(cx, |s, window, cx| {
                let Some(Tool::QueryAcross(tab)) = &s.fleet.tool else {
                    panic!()
                };
                tab.editor.update(cx, |e, cx| e.set_text(text, cx));
                window.focus(&tab.editor.focus_handle(cx), cx);
            });
            press(
                if cfg!(target_os = "macos") {
                    "cmd-enter"
                } else {
                    "ctrl-enter"
                },
                cx,
            );
        };
        edit("MATCH (n) RETURN n", cx);
        wait_for_across(
            cx,
            "Last run · 3 of 3 databases finished · 0 rows · 0 succeeded · 3 errors",
        );
        press("escape tab tab tab tab enter", cx);
        assert!(cx.debug_bounds("across-error-message-0").is_some());
        press("escape", cx);
        assert!(cx.debug_bounds("across-error-message-0").is_none());
        for grouped in [true, false] {
            if !grouped {
                click(cx, "across-group", false);
            }
            let mut bottom = px(0.);
            for selector in ["across-heading-0", "across-heading-1", "across-heading-2"] {
                let rect = cx.debug_bounds(selector).unwrap();
                assert!(rect.top() >= bottom && rect.bottom() <= px(800.));
                assert!(rect.left() >= px(0.) && rect.right() <= px(1280.));
                assert!(rect.size.width > px(800.));
                bottom = rect.bottom();
            }
            assert!(cx.debug_bounds("across-heading-3").is_none());
            let tree = fleet_accessibility::tree(cx);
            let nodes = tree["nodes"].as_object().unwrap();
            for label in ["A · Agent", "B · Agent", "C · Agent"] {
                let status = format!("{label} · Safe mode · add LIMIT");
                assert_eq!(
                    nodes
                        .values()
                        .filter(|n| n["aria"]["label"] == status)
                        .count(),
                    1
                );
            }
        }

        let _writer = relate::Database::open(stores.coding.to_str().unwrap()).unwrap();
        click(cx, "across-group", false);
        edit("UNWIND [7, 8] AS v RETURN v", cx);
        const MIXED: &str =
            "Last run · 3 of 3 databases finished · 4 rows · 2 succeeded · 1 locked";
        wait_for_across(cx, MIXED);
        for status in [
            "across-outcome-0-2 rows",
            "across-outcome-1-Locked",
            "across-outcome-2-2 rows",
        ] {
            assert!(cx.debug_bounds(status).is_some());
        }
        for cell in ["across-cell-0-1", "across-cell-3-1", "across-cell-4-1"] {
            assert!(cx.debug_bounds(cell).is_none(), "heading used {cell}");
        }
        assert!(cx.debug_bounds("across-cell-6-1").is_some());
        press("escape tab tab tab", cx);
        for (key, expanded) in [("enter", false), ("space", true)] {
            press(key, cx);
            let tree = fleet_accessibility::tree(cx);
            let focus = tree["gpui_focus"].as_str().unwrap();
            let aria = &tree["nodes"][focus]["aria"];
            assert_eq!(aria["label"], "A · Agent · 2 rows");
            assert_eq!(aria["expanded"], expanded);
            assert_eq!(cx.debug_bounds("across-cell-1-1").is_some(), expanded);
            assert_eq!(cx.debug_bounds("across-heading-1").is_some(), !expanded);
            assert!(cx.debug_bounds(MIXED).is_some());
        }
        click(cx, "across-group", false);
        assert!(cx.debug_bounds("across-heading-2").is_some());
        assert!(cx.debug_bounds("across-cell-2-1").is_none());
        assert!(cx.debug_bounds("across-cell-3-1").is_some());
        assert!(cx.debug_bounds("across-cell-4-1").is_some());
        assert!(cx.debug_bounds("across-cell-5-1").is_none());
    }
}

#[gpui::test]
fn across_export_reviews_the_frozen_run_and_saves_from_the_keyboard(cx: &mut TestAppContext) {
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let dir = Temp(std::env::temp_dir().join(format!(
            "relatitor-across-export-{choice:?}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        )));
        let stores = store::agent_context(&dir.0).unwrap();
        let writer = relate::Database::open(stores.coding.to_str().unwrap()).unwrap();
        let mut snapshot = Registry::default().scan(&Sources {
            recents: vec![stores.docs, stores.coding, stores.compatibility],
            ..Default::default()
        });
        for row in &mut snapshot.rows {
            row.context.correction = Some("Agent".into());
        }
        let locked = snapshot.rows[1].path.clone();
        let mut app = cx.new_app();
        let (shell, cx) = window(choice, None, &mut app);
        shell.update(cx, |s, cx| {
            s.fleet.replace(snapshot, cx);
            s.fleet.limits.row_limit = 1;
        });
        cx.run_until_parked();
        click(cx, "fleet-check-0", false);
        click(cx, "fleet-check-2", true);
        click(cx, "fleet-query", false);
        click(cx, "fleet-review-start", false);
        let editor = shell.read_with(cx, |s, _| {
            let Some(Tool::QueryAcross(tab)) = &s.fleet.tool else {
                panic!()
            };
            tab.editor.clone()
        });
        editor.update(cx, |editor, cx| {
            editor.set_text(
                "UNWIND [1, 2] AS n RETURN n AS database, null AS status",
                cx,
            )
        });
        click(cx, "across-run", false);
        wait_for_across(
            cx,
            "Last run · 3 of 3 databases finished · 2 of 4 rows shown · 2 succeeded · 1 locked",
        );

        // Change the source availability, next targets and statement. Neither
        // the review nor the two files should pick up any of those changes.
        drop(writer);
        click(cx, "fleet-query-target-0", false);
        editor.update_in(cx, |editor, window, cx| {
            editor.set_text("RETURN 99 AS replacement", cx);
            window.focus(&editor.focus_handle(cx), cx);
        });
        press("escape tab tab tab space", cx);
        assert!(cx.debug_bounds("across-source-0-full-label").is_some());
        // Back through the results and Params, leave the editor and
        // continue past the targets and Run to Group by database.
        press("shift-tab shift-tab shift-tab", cx);
        press("escape shift-tab shift-tab shift-tab", cx);
        press("shift-tab shift-tab shift-tab space", cx);
        assert!(
            cx.debug_bounds("across-source-4-C · Agent").is_some(),
            "groups"
        );
        press("shift-tab enter", cx);
        for selector in [
            "across-export-preview",
            "across-coverage-A · Agent · First 1 of 2 rows",
            "across-coverage-B · Agent · Locked",
            "across-coverage-C · Agent · First 1 of 2 rows",
            "Copy selection (1)",
            "across-export-CSV",
            "across-export-JSON",
        ] {
            let rect = cx
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("{selector}"));
            assert!(
                rect.left() >= px(0.) && rect.right() <= px(1280.),
                "{rect:?}"
            );
            assert!(
                rect.top() >= px(0.) && rect.bottom() <= px(800.),
                "{rect:?}"
            );
        }
        press("tab tab enter", cx);
        let copied = cx.update(|_, cx| ui::text_clipboard::read(cx)).unwrap();
        assert!(copied.contains("B · Agent\tPartial · Locked"));
        assert!(copied.ends_with("A · Agent\tData\t1\t\n"), "{copied}");
        assert!(!copied.contains('/') && !copied.contains("replacement"));

        press("tab enter", cx);
        assert!(cx.did_prompt_for_new_path());
        cx.simulate_new_path_selection(|_| None);
        cx.run_until_parked();
        assert!(!cx.did_prompt_for_new_path());
        shell.read_with(cx, |s, _| {
            let notice = s.status_bar().message(s.route()).unwrap();
            assert_eq!(notice.text.as_ref(), "Copied 1 row and source coverage");
        });
        assert!(cx.debug_bounds("Copy selection (1)").is_some());
        let csv = dir.0.join("results.csv");
        press("enter", cx);
        cx.simulate_new_path_selection(|_| Some(csv.clone()));
        cx.run_until_parked();
        let text = fs::read_to_string(csv).unwrap();
        assert_eq!(text.matches(",Data,").count(), 2);
        assert!(text.contains("B · Agent,Partial · Locked"));
        assert!(!text.contains('/') && !text.contains("replacement"));
        press("shift-tab shift-tab space", cx);
        press("tab tab tab enter", cx);
        let json = dir.0.join("results.json");
        // The dialog owns the reviewed result even if a new run starts.
        cx.dispatch_action(across::RunAcross);
        wait_for_across(
            cx,
            "Last run · 2 of 2 databases finished · 1 row · 1 succeeded · 1 locked",
        );
        cx.simulate_new_path_selection(|_| Some(json.clone()));
        cx.run_until_parked();
        let report: serde_json::Value = serde_json::from_slice(&fs::read(json).unwrap()).unwrap();
        assert_eq!(report["partial"], true);
        assert_eq!(report["coverage"][1]["path"], locked.to_str().unwrap());
        assert_eq!(report["coverage"][1]["status"], "Locked");
        assert_eq!(report["rows"].as_array().unwrap().len(), 2);
        assert_eq!(report["rows"][1]["database"], "C · Agent");
        assert_eq!(report["rows"][1]["values"]["status (2)"]["type"], "NULL");
        assert!(cx.debug_bounds("across-export-preview").is_none());
        click(cx, "across-export", false);
        assert!(
            cx.debug_bounds("across-coverage-A · Agent · Locked")
                .is_some()
        );
        assert!(cx.debug_bounds("Copy all").is_some());
        click(cx, "Copy all", false);
        let copied = cx.update(|_, cx| ui::text_clipboard::read(cx)).unwrap();
        assert_eq!(copied.lines().next(), Some("database\tstatus\treplacement"));
        assert!(!copied.contains(locked.to_str().unwrap()));

        click(cx, "across-export-paths", false);
        click(cx, "Copy all", false);
        let copied = cx.update(|_, cx| ui::text_clipboard::read(cx)).unwrap();
        assert!(copied.contains(locked.to_str().unwrap()));
        press("escape", cx);
        assert!(cx.debug_bounds("across-export-preview").is_none());

        click(cx, "across-export", false);
        click(cx, "Copy all", false);
        let copied = cx.update(|_, cx| ui::text_clipboard::read(cx)).unwrap();
        assert_eq!(copied.lines().next(), Some("database\tstatus\treplacement"));
        assert!(copied.contains("A · Agent\tPartial · Locked\t"));
        assert!(!copied.contains(locked.to_str().unwrap()));
        press("escape", cx);
    }
}

#[gpui::test]
fn safe_mode_detail_copies_per_store_and_waits_for_run(cx: &mut TestAppContext) {
    use relatitor_core::result::Value;

    let dir = Temp(std::env::temp_dir().join(format!(
        "relatitor-safe-mode-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    )));
    let stores = store::agent_context(&dir.0).unwrap();
    let mut snapshot = Registry::default().scan(&Sources {
        recents: vec![stores.docs, stores.compatibility],
        ..Default::default()
    });
    snapshot.rows[0].context.correction = Some("Docs agent".into());
    snapshot.rows[1].context.correction = Some("Test run".into());
    let run = if cfg!(target_os = "macos") {
        "cmd-enter"
    } else {
        "ctrl-enter"
    };
    const QUERY: &str = "MATCH (n) RETURN n.id AS ref, $v AS version";
    const PARAMS: &str = r#"{"v":"2.4"}"#;
    const REFUSED: &str = "Last run · 2 of 2 databases finished · 0 rows · 0 succeeded · 2 errors";
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let (shell, cx) = window(choice, None, &mut app);
        shell.update(cx, |s, cx| s.fleet.replace(snapshot.clone(), cx));
        cx.run_until_parked();
        click(cx, "fleet-check-0", false);
        click(cx, "fleet-check-1", true);
        click(cx, "fleet-query", false);
        click(cx, "fleet-review-start", false);
        let (editor, params, limits) = shell.read_with(cx, |s, _| {
            let Some(Tool::QueryAcross(tab)) = &s.fleet.tool else {
                panic!()
            };
            (tab.editor.clone(), tab.params.clone(), s.fleet.limits)
        });
        assert!(limits.safe_mode);
        params.update(cx, |p, cx| p.set_text(PARAMS, cx));
        let edit = |text: &str, cx: &mut VisualTestContext| {
            editor.update_in(cx, |e, window, cx| {
                e.set_text(text, cx);
                window.focus(&e.focus_handle(cx), cx);
            });
            cx.run_until_parked();
        };
        edit(QUERY, cx);
        press(run, cx);
        wait_for_across(cx, REFUSED);

        // From the editor, Tab through Params, the results list and the source to Details.
        for (keys, selector, name) in [
            (
                "escape tab tab tab tab enter",
                "across-error-message-0",
                "A · Docs agent",
            ),
            ("tab tab space", "across-error-message-1", "B · Test run"),
        ] {
            press(keys, cx);
            let detail = cx.debug_bounds(selector).expect("open error details");
            assert!(detail.left() >= px(0.) && detail.right() <= px(1280.));
            assert!(detail.top() >= px(0.) && detail.bottom() <= px(800.));
            assert!(detail.size.height > px(80.), "wrapped {detail:?}");
            press("tab enter", cx);
            let copied = cx.update(|_, cx| ui::text_clipboard::read(cx)).unwrap();
            assert!(
                copied.starts_with(name) && copied.contains("Safe mode"),
                "{copied}"
            );
            assert!(copied.contains("LIMIT 5") && !copied.contains("syntax error"));
            press("escape", cx);
            assert!(cx.debug_bounds(selector).is_none());
            assert_eq!(editor.read_with(cx, |e, _| e.text().to_owned()), QUERY);
            assert_eq!(params.read_with(cx, |p, _| p.text().to_owned()), PARAMS);
        }

        edit(&format!("{QUERY} LIMIT 5"), cx);
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        assert!(cx.debug_bounds(REFUSED).is_some(), "no implicit rerun");
        press(run, cx);
        wait_for_across(
            cx,
            "Last run · 2 of 2 databases finished · 5 rows · 2 succeeded",
        );
        shell.read_with(cx, |s, _| {
            let Some(Tool::QueryAcross(tab)) = &s.fleet.tool else {
                panic!()
            };
            let stack = tab.run.as_ref().unwrap().stack();
            let mut ids = Vec::new();
            for i in 0..stack.len(false) {
                let entry = stack.entry(i, false).unwrap();
                let Some(Value::String(id)) = stack.cell(entry, 1) else {
                    panic!()
                };
                ids.push(id.as_str());
                assert_eq!(stack.cell(entry, 2), Some(&Value::String("2.4".into())));
            }
            ids.sort_unstable();
            assert_eq!(ids, ["D-17", "M-8", "M-9", "R-81", "S-1"]);
        });
        edit("MATCH (", cx);
        press(run, cx);
        wait_for_across(cx, REFUSED);
        press("escape tab tab tab tab enter", cx);
        press("tab enter", cx);
        let copied = cx.update(|_, cx| ui::text_clipboard::read(cx)).unwrap();
        assert!(
            copied.contains("syntax error") && !copied.contains("LIMIT 5"),
            "{copied}"
        );
        assert_eq!(shell.read_with(cx, |s, _| s.fleet.limits), limits);
    }
}

#[gpui::test]
fn query_targets_results_groups_and_stop(cx: &mut TestAppContext) {
    use relatitor_core::fleet::across::Progress;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/out");
    let recents = vec![root.join("basic.rl"), root.join("typed.rl")];
    if recents.iter().any(|p| !p.is_file()) {
        assert!(
            !std::env::var("RELATITOR_REQUIRE_FIXTURES").is_ok_and(|v| v == "1"),
            "build fixtures first"
        );
        eprintln!("SKIPPED: query fixtures missing");
        return;
    }
    let discovered = Registry::default().scan(&Sources {
        recents,
        ..Sources::default()
    });
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let (shell, cx) = window(choice, None, &mut app);
        let mut locked = discovered.clone();
        locked.rows[1].status = Status::WriterActive;
        shell.update(cx, |s, cx| s.fleet.replace(locked, cx));
        cx.run_until_parked();
        click(cx, "fleet-check-0", false);
        click(cx, "fleet-query", false);
        click(cx, "fleet-review-start", false);
        click(cx, "fleet-query-target-1", false);
        shell.update(cx, |s, cx| s.fleet.replace(discovered.clone(), cx));
        shell.update(cx, |s, cx| {
            let Some(Tool::QueryAcross(tab)) = &s.fleet.tool else {
                panic!("expected query tool");
            };
            assert!(tab.run.is_none());
            tab.editor
                .update(cx, |editor, cx| editor.set_text("RETURN $n AS value", cx));
            tab.params.update(cx, |p, cx| p.set_text(r#"{"n":42}"#, cx));
        });
        click(cx, "across-run", false);
        wait_for_across(cx, "across-cell-1-1");
        click(cx, "across-group", false);
        assert!(cx.debug_bounds("across-cell-3-1").is_some());
        shell.update(cx, |s, cx| {
            let Some(Tool::QueryAcross(tab)) = &s.fleet.tool else {
                panic!("expected query tool");
            };
            let stack = tab.run.as_ref().unwrap().stack();
            assert_eq!(stack.targets().len(), 2);
            assert!(tab.grouped);
            assert_eq!(
                stack.cell(stack.entry(0, false).unwrap(), 1),
                Some(&relatitor_core::result::Value::Integer(42))
            );
            tab.editor.update(cx, |editor, cx| {
                editor.set_text(
                    "UNWIND range(1, 1000000000) AS x WITH x WHERE x < 0 RETURN count(x) AS n",
                    cx,
                )
            });
        });
        click(cx, "across-run", false);
        click(cx, "across-stop", false);
        assert!(
            cx.debug_bounds(
                "Last run · 2 of 2 databases finished · 0 rows · 0 succeeded · 2 stopped"
            )
            .is_some()
        );
        shell.read_with(cx, |s, _| {
            let Some(Tool::QueryAcross(tab)) = &s.fleet.tool else {
                panic!("expected query tool");
            };
            let run = tab.run.as_ref().unwrap();
            assert_eq!(run.pending(), 0);
            assert!(
                run.stack()
                    .targets()
                    .iter()
                    .all(|target| target.progress == Progress::Stopped)
            );
            assert!(s.workspace().is_empty());
        });
    }
}
