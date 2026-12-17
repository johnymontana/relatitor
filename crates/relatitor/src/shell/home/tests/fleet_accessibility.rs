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
