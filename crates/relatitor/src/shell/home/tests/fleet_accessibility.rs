//! #667. The keyboard cursor, preview and action targets have different jobs.
use super::*;
use crate::shell::tests::press;
use relatitor_core::fleet::table::GroupBy;
use serde_json::Value;

fn snapshot(count: usize) -> Snapshot {
    let rows = (0..count)
        .map(|i| {
            let group = format!("store-{i:03}");
            let mut row = Row {
                path: PathBuf::from(format!("/watch-{}/{group}.rl", i % 2)),
                form: StoreForm::Bundle,
                group,
                status: Status::Idle,
                tags: vec![],
                metadata: None,
                cached_while_locked: false,
                context: Default::default(),
            };
            row.context.correction = Some(format!("Agent {i:03}"));
            row
        })
        .collect();
    Snapshot {
        rows,
        issues: vec![],
    }
}

pub(super) fn tree(cx: &mut VisualTestContext) -> Value {
    cx.update(|window, _| serde_json::from_str(&window.debug_a11y_tree_json().unwrap()).unwrap())
}

fn by_name<'a>(tree: &'a Value, label: &str) -> &'a Value {
    tree["nodes"]
        .as_object()
        .unwrap()
        .values()
        .find(|n| n["aria"]["label"] == label)
        .unwrap_or_else(|| panic!("missing {label}"))
}

pub(super) fn active(tree: &Value) -> &Value {
    let nodes = &tree["nodes"];
    assert_eq!(
        nodes[tree["gpui_focus"].as_str().unwrap()]["aria"]["role"],
        "Grid"
    );
    &nodes[tree["active_descendant_focus"].as_str().unwrap()]["aria"]
}

pub(super) fn tab_to_grid(cx: &mut VisualTestContext) {
    for _ in 0..20 {
        press("tab", cx);
        if cx.debug_bounds("fleet-cursor").is_some() {
            return;
        }
    }
    panic!("Fleet table was not a visible tab stop");
}

#[gpui::test]
fn fleet_accessibility_names_checked_paths_and_group_state(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let (shell, cx) = window(theme, None, &mut app);
        cx.simulate_accessibility_activation();
        shell.update(cx, |s, cx| s.fleet.replace(snapshot(10), cx));
        cx.run_until_parked();
        tab_to_grid(cx);
        press("space down space down space down", cx);
        let ten = tree(cx);
        assert_eq!(active(&ten)["label"], "Select Agent 003 · store-003.rl");
        assert_eq!(
            by_name(&ten, "Fleet selection")["aria"]["value"],
            "3 selected"
        );
        assert_eq!(by_name(&ten, "Fleet databases")["aria"]["row_count"], 10);
        for i in 0..10 {
            let name = format!("Agent {i:03} · store-{i:03}.rl");
            let row = by_name(&ten, &name);
            assert_eq!(row["aria"]["role"], "Row");
            let children = row["children"].as_array().unwrap();
            let [check, preview] =
                [0, 1].map(|i| &ten["nodes"][children[i].as_str().unwrap()]["aria"]);
            assert_eq!(check["role"], "CheckBox");
            assert_eq!(check["label"], format!("Select {name}"));
            assert_eq!(
                check["description"],
                format!("/watch-{}/store-{i:03}.rl", i % 2)
            );
            assert_eq!(check["toggled"], if i < 3 { "True" } else { "False" });
            assert_eq!(preview["role"], "Button");
            assert_eq!(preview["label"], format!("Preview {name}"));
            assert_eq!(preview["value"] == "Current preview", i == 3);
            for control in [check, preview] {
                assert!(control["on_action"].to_string().contains("Click"));
            }
        }
        shell.read_with(cx, |s, _| {
            assert_eq!(s.fleet.table.preview().unwrap().context_name(), "Agent 003");
            assert_eq!(s.fleet.table.selected().len(), 3);
        });

        // Changing the preview via a control leaves the three targets alone.
        click(cx, "fleet-cell-4-1", false);
        let preview = tree(cx);
        assert_eq!(
            by_name(&preview, "Preview Agent 004 · store-004.rl")["aria"]["value"],
            "Current preview"
        );
        assert_eq!(
            by_name(&preview, "Fleet selection")["aria"]["value"],
            "3 selected"
        );

        shell.update(cx, |s, cx| s.fleet.group(GroupBy::Ontology, cx));
        cx.run_until_parked();
        press("home", cx);
        let expanded = tree(cx);
        assert_eq!(active(&expanded)["toggled"], "Mixed");
        assert_eq!(
            active(&expanded)["label"],
            "Select Not checked · 10 databases · expanded · mixed · 3 checked"
        );
        assert_eq!(
            by_name(&expanded, "Collapse Not checked · 10 databases")["aria"]["expanded"],
            true
        );
        press("enter", cx);
        let folded = tree(cx);
        assert_eq!(active(&folded)["toggled"], "Mixed");
        assert_eq!(
            by_name(&folded, "Expand Not checked · 10 databases")["aria"]["expanded"],
            false
        );
        assert_eq!(by_name(&folded, "Fleet databases")["aria"]["row_count"], 1);
        assert!(!folded.to_string().contains("Select Agent 000"));
        press("space", cx);
        assert_eq!(active(&tree(cx))["toggled"], "True");
        press("space enter down", cx);
        assert_eq!(active(&tree(cx))["toggled"], "False");
        assert_eq!(
            by_name(&tree(cx), "Fleet selection")["aria"]["value"],
            "0 selected"
        );
    }
}

#[gpui::test]
fn fleet_accessibility_filter_and_scroll_keep_the_target_visible(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let (shell, cx) = window(theme, None, &mut app);
        cx.simulate_accessibility_activation();
        shell.update(cx, |s, cx| s.fleet.replace(snapshot(500), cx));
        cx.run_until_parked();
        click(cx, "fleet-check-0", false);
        let first = tree(cx);
        assert!(!first.to_string().contains("Select Agent 499"));
        press("end space up", cx);
        let last = tree(cx);
        assert_eq!(active(&last)["label"], "Select Agent 498 · store-498.rl");
        assert_eq!(
            by_name(&last, "Select Agent 499 · store-499.rl")["aria"]["toggled"],
            "True"
        );
        assert!(!last.to_string().contains("Select Agent 000"));
        assert!(cx.debug_bounds("fleet-cursor").unwrap().bottom() < px(800.));

        click(cx, "fleet-filter", false);
        press("down space", cx);
        assert_eq!(
            shell.read_with(cx, |s, _| s.fleet.table.selected().len()),
            2
        );
        cx.simulate_input("Agent 000");
        cx.run_until_parked();
        let typing = tree(cx);
        assert!(typing["active_descendant_focus"].is_null());
        assert_eq!(
            typing["nodes"][typing["gpui_focus"].as_str().unwrap()]["aria"]["role"],
            "TextInput"
        );
        assert_eq!(
            by_name(&typing, "Fleet selection")["aria"]["value"],
            "1 selected"
        );
        tab_to_grid(cx);
        let filtered = tree(cx);
        assert_eq!(
            active(&filtered)["label"],
            "Select Agent 000 · store-000.rl"
        );
        assert_eq!(active(&filtered)["toggled"], "True");
        press("space", cx);
        shell.read_with(cx, |s, _| {
            assert!(s.fleet.table.selected().is_empty());
            assert_eq!(s.fleet.table.preview().unwrap().context_name(), "Agent 000");
            assert!(s.workspace().is_empty());
        });
        click(cx, "fleet-filter", false);
        cx.simulate_input("absent");
        cx.run_until_parked();
        let empty = tree(cx);
        assert_eq!(
            empty["nodes"][empty["gpui_focus"].as_str().unwrap()]["aria"]["role"],
            "TextInput"
        );
        assert!(!empty.to_string().contains("Select Agent"));
    }
}

#[gpui::test]
fn fleet_accessibility_follows_reordered_columns(cx: &mut TestAppContext) {
    use super::table::{
        GridColumn,
        GridColumn::{Data, Select},
        render_columns,
    };
    use relatitor_core::fleet::table::Column;

    const COLUMNS: &[(GridColumn, &str, f32)] = &[
        (Data(Column::Nodes), "Nodes", 120.),
        (Select, "", 36.),
        (Data(Column::Name), "Name", 210.),
        (Data(Column::Path), "Path", 320.),
    ];
    struct Reordered(Entity<Shell>);
    impl gpui::Render for Reordered {
        fn render(&mut self, _: &mut gpui::Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.0.update(cx, |s, cx| render_columns(s, cx, COLUMNS))
        }
    }

    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        app.update(|cx| {
            theme::init_for_tests(theme, cx);
            ui::init(cx);
            cx.bind_keys(key_bindings());
        });
        let (grid, cx) = app.add_window_view(|window, cx| {
            let shell = cx.new(|cx| {
                let mut s = Shell::new(
                    ShellLayout::default(),
                    None,
                    SurfacePolicy::Never,
                    window,
                    cx,
                );
                s.fleet.replace(snapshot(4), cx);
                s
            });
            cx.observe(&shell, |_, _, cx| cx.notify()).detach();
            Reordered(shell)
        });
        cx.simulate_resize(size(px(1280.), px(800.)));
        cx.simulate_accessibility_activation();
        let shell = grid.read_with(cx, |g, _| g.0.clone());
        let nodes = cx.debug_bounds("table-header-0").unwrap();
        let title = cx.debug_bounds("table-header-title-0").unwrap();
        assert!(title.left() - nodes.left() > nodes.right() - title.right());
        assert!(COLUMNS[0].0.align_end());
        assert!(!COLUMNS[3].0.align_end());

        let before_sort = tree(cx);
        let original = by_name(&before_sort, "Agent 002 · store-002.rl");
        assert_eq!(original["aria"]["row_index"], 2);
        let revision = shell.read_with(cx, |s, _| s.fleet.table.revision());

        // Path sort puts watch-0's second store ahead of watch-1's first.
        click(cx, "table-header-3", false);
        click(cx, "table-header-1", false);
        let path = cx.debug_bounds("table-header-3").unwrap();
        let arrow = cx.debug_bounds("sorted-ascending").unwrap();
        assert!(path.left() <= arrow.left() && arrow.right() <= path.right());
        cx.update(|window, cx| {
            shell.update(cx, |s, cx| {
                super::table::dispatch_entry(
                    s,
                    revision,
                    2,
                    super::table::EntryAction::Toggle,
                    window,
                    cx,
                );
                assert!(s.fleet.table.selected().is_empty());
            })
        });
        let after_sort = tree(cx);
        let moved = by_name(&after_sort, "Agent 002 · store-002.rl");
        assert_eq!(moved["aria"]["row_index"], 1);
        assert!(original["element_id"].is_string());
        assert_eq!(moved["element_id"], original["element_id"]);
        click(cx, "fleet-cell-1-2", false);
        shell.read_with(cx, |s, _| {
            let table = &s.fleet.table;
            assert_eq!(table.sort().0, Column::Path);
            assert_eq!(table.preview().unwrap().context_name(), "Agent 002");
            assert!(table.selected().is_empty());
            let tip = COLUMNS[3].0.tooltip(table, &table.entries()[1]);
            assert_eq!(tip.as_deref(), Some("Agent 002 · /watch-0/store-002.rl"));
        });
        click(cx, "fleet-cell-2-1", false);
        let state = tree(cx);
        assert_eq!(active(&state)["label"], "Select Agent 001 · store-001.rl");
        assert_eq!(active(&state)["toggled"], "True");
        let preview = &by_name(&state, "Preview Agent 002 · store-002.rl")["aria"];
        assert_eq!(preview["description"], "/watch-0/store-002.rl");
        assert_eq!(preview["value"], "Current preview");

        click(cx, "fleet-cell-3-2", true);
        shell.read_with(cx, |s, _| {
            let names: Vec<_> = s.fleet.table.targets().iter().map(Row::name).collect();
            assert_eq!(names, ["store-001.rl", "store-003.rl"]);
        });
        shell.update(cx, |s, cx| {
            s.fleet.table.filter("Agent 003");
            s.fleet.sync_list(cx);
            s.fleet.reveal_cursor();
            cx.notify();
        });
        cx.run_until_parked();
        let filtered = tree(cx);
        let remaining = by_name(&filtered, "Agent 003 · store-003.rl");
        assert_eq!(remaining["aria"]["row_index"], 0);
        assert_eq!(
            remaining["element_id"],
            by_name(&state, "Agent 003 · store-003.rl")["element_id"]
        );
        assert_eq!(
            by_name(&filtered, "Select Agent 003 · store-003.rl")["aria"]["toggled"],
            "True"
        );
    }
}
