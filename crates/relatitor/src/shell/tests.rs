//! The shell driven headless through GPUI's test platform: every tab by mouse and
//! by keyboard, the rail, panels collapsing, restoring and resizing, in both
//! themes. The graph surface is left out (it needs a real window); the Query tab
//! then shows its empty state.

use gpui::{
    Bounds, Entity, KeyUpEvent, Keystroke, Modifiers, MouseButton, Pixels, TestAppContext,
    VisualTestContext, point, px, size,
};
use relatitor_core::settings::ThemeChoice;
use relatitor_core::shell::{
    DatabaseRef, DatabaseTab, INSPECTOR, MIN_CENTRE_WIDTH, MIN_WINDOW, SIDEBAR, Scope, ShellLayout,
};

use super::*;
use crate::theme::{self, ActiveTheme, Appearance};

/// The command modifier as keystrokes spell it on this platform.
const CMD: &str = if cfg!(target_os = "macos") {
    "cmd"
} else {
    "ctrl"
};

fn open(choice: ThemeChoice, cx: &mut TestAppContext) -> (Entity<Shell>, &mut VisualTestContext) {
    cx.update(|cx| {
        theme::init_for_tests(choice, cx);
        ui::init(cx);
        cx.bind_keys(key_bindings());
    });
    let (shell, cx) = cx.add_window_view(|window, cx| {
        Shell::new(
            ShellLayout::default(),
            None,
            SurfacePolicy::Never,
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1280.), px(800.)));
    cx.run_until_parked();
    (shell, cx)
}

/// As [`open`], with one database entry in the workspace, so that the tab bar
/// is drawn (issue #270). The entry stays opening: nothing opens it, so no
/// store is read.
fn open_with_a_database(
    choice: ThemeChoice,
    cx: &mut TestAppContext,
) -> (Entity<Shell>, &mut VisualTestContext) {
    let (shell, cx) = open(choice, cx);
    shell.update(cx, |s, cx| {
        s.route
            .workspace_mut()
            .begin_open(DatabaseRef::from_path("/data/movies.rl"));
        cx.notify();
    });
    cx.run_until_parked();
    (shell, cx)
}

/// `keys` after the platform's command modifier, such as `cmd-2`.
fn cmd(keys: &str) -> &'static str {
    Box::leak(format!("{CMD}-{keys}").into_boxed_str())
}

pub(super) fn press(keys: &'static str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(keys);
    // GPUI clicks a focused element on key-up.
    if let Some(last) = keys.split(' ').next_back() {
        cx.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse(last).expect("a keystroke"),
        });
    }
    cx.run_until_parked();
}

pub(super) fn focused_label(cx: &mut VisualTestContext) -> String {
    let tree = cx.update(|w, _| w.debug_a11y_tree_json().unwrap());
    let tree: serde_json::Value = serde_json::from_str(&tree).unwrap();
    let focus = tree["gpui_focus"].as_str().expect("keyboard focus");
    tree["nodes"][focus]["aria"]["label"]
        .as_str()
        .expect("accessible name of focused element")
        .to_owned()
}

fn tab_of(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> (Scope, DatabaseTab) {
    shell.read_with(cx, |shell, _| (shell.route().scope(), shell.route().tab()))
}

fn bounds(selector: &'static str, cx: &mut VisualTestContext) -> Option<Bounds<Pixels>> {
    cx.debug_bounds(selector)
}

fn click(selector: &'static str, cx: &mut VisualTestContext) {
    let at = bounds(selector, cx)
        .unwrap_or_else(|| panic!("{selector} is not drawn"))
        .center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
}

fn tab_selector(tab: DatabaseTab) -> &'static str {
    match tab {
        DatabaseTab::Overview => "tab-Overview",
        DatabaseTab::Query => "tab-Query",
        DatabaseTab::Ask => "tab-Ask",
        DatabaseTab::Explore => "tab-Explore",
        DatabaseTab::Ontology => "tab-Ontology",
        DatabaseTab::Schema => "tab-Schema",
        DatabaseTab::Operate => "tab-Operate",
    }
}

/// Whether `binding` may be installed (ADR-0010): one with no key context is a
/// command shortcut, which reaches GPUI while the graph page has the keyboard;
/// one scoped to a component's key context may be any key.
fn binding_is_allowed(binding: &KeyBinding) -> bool {
    binding.predicate().is_some()
        || binding
            .keystrokes()
            .iter()
            .all(|keystroke| crate::graph::keys::is_command(keystroke.inner()))
}

/// Issue #216: the rule, read from the bindings themselves, with no list of
/// which scoped shortcuts are allowed.
#[test]
fn every_shortcut_has_a_modifier_or_a_context() {
    for binding in key_bindings() {
        assert!(
            binding_is_allowed(&binding),
            "{} is bound to a plain key with no key context",
            binding.action().name()
        );
    }
}

#[test]
fn the_rule_refuses_a_plain_key_with_no_context() {
    assert!(!binding_is_allowed(&KeyBinding::new("a", ShowQuery, None)));
    assert!(!binding_is_allowed(&KeyBinding::new(
        "escape", ShowQuery, None
    )));
    assert!(!binding_is_allowed(&KeyBinding::new(
        "alt-b", ShowQuery, None
    )));
    assert!(binding_is_allowed(&KeyBinding::new(
        "escape",
        ShowQuery,
        Some("Popover")
    )));
    assert!(binding_is_allowed(&KeyBinding::new(
        cmd("j"),
        ShowQuery,
        None
    )));
    // The registry refuses one too, before it could be bound.
    let mut registry = ActionRegistry::new();
    let refused = registry.register(
        ActionEntry::new::<ShowQuery>("t.plain", "t", ActionScope::Always, MapsTo::AppOnly)
            .shortcut("a", None, "A"),
    );
    assert!(matches!(
        refused,
        Err(RegistryError::UnscopedPlainKey { .. })
    ));
}

/// Issue #275: the shortcut map (Settings, keyboard shortcuts) lists the keys
/// that open completion, in the editor's group; Option-Escape on macOS only.
#[test]
fn the_shortcut_map_lists_the_completion_keys() {
    let rows: Vec<_> = shortcuts::rows(registry())
        .into_iter()
        .filter(|row| row.id == "editor.show_completions")
        .collect();
    let keys: Vec<&str> = rows.iter().map(|row| row.keys).collect();
    assert!(keys.contains(&"ctrl-space"), "{keys:?}");
    assert_eq!(
        keys.contains(&"alt-escape"),
        cfg!(target_os = "macos"),
        "{keys:?}"
    );
    for row in &rows {
        assert_eq!(row.context, Some(ui::code_editor::CONTEXT));
        assert_eq!(row.title, "Show completions");
    }
    // The window binds them, in the editor's key context.
    let bound: Vec<String> = key_bindings()
        .iter()
        .filter(|binding| {
            binding.action().name() == gpui::Action::name(&ui::code_editor::ShowCompletions)
        })
        .map(|binding| binding.predicate().expect("a context").to_string())
        .collect();
    assert_eq!(bound.len(), rows.len());
    assert!(
        bound
            .iter()
            .all(|context| context == ui::code_editor::CONTEXT)
    );
}

#[gpui::test]
fn every_tab_is_reachable_by_mouse(cx: &mut TestAppContext) {
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let (shell, cx) = open_with_a_database(choice, &mut app);
        for tab in DatabaseTab::ALL.iter().rev() {
            click(tab_selector(*tab), cx);
            assert_eq!(tab_of(&shell, cx), (Scope::Database, *tab), "{choice:?}");
        }
    }
}

#[gpui::test]
fn every_tab_is_reachable_by_its_shortcut(cx: &mut TestAppContext) {
    let (shell, cx) = open(ThemeChoice::Dark, cx);
    for (index, tab) in DatabaseTab::ALL.iter().enumerate().rev() {
        press(cmd(&(index + 1).to_string()), cx);
        assert_eq!(tab_of(&shell, cx), (Scope::Database, *tab));
    }
}

#[gpui::test]
fn ctrl_tab_walks_every_tab_and_wraps(cx: &mut TestAppContext) {
    let (shell, cx) = open(ThemeChoice::Light, cx);
    let mut seen = vec![tab_of(&shell, cx).1];
    for _ in 0..DatabaseTab::ALL.len() {
        press("ctrl-tab", cx);
        seen.push(tab_of(&shell, cx).1);
    }
    let mut expected = DatabaseTab::ALL.to_vec();
    expected.push(DatabaseTab::Overview);
    assert_eq!(seen, expected);
    press("ctrl-shift-tab", cx);
    assert_eq!(tab_of(&shell, cx).1, DatabaseTab::Operate);
    press(cmd("alt-left"), cx);
    assert_eq!(tab_of(&shell, cx).1, DatabaseTab::Schema);
    press(cmd("alt-right"), cx);
    assert_eq!(tab_of(&shell, cx).1, DatabaseTab::Operate);
}

#[gpui::test]
fn tab_and_enter_reach_every_tab(cx: &mut TestAppContext) {
    let (shell, cx) = open_with_a_database(ThemeChoice::Dark, cx);
    // Walk the focus forward until Enter picks the first tab; from there each
    // further Tab and Enter picks the next one.
    press("ctrl-tab", cx); // Leave Overview, so that picking it shows.
    let mut stops = 0;
    while tab_of(&shell, cx).1 != DatabaseTab::Overview {
        stops += 1;
        assert!(stops < 30, "Tab never reached the Overview tab");
        press("tab", cx);
        // Enter on the search field or a rail item does not change the tab,
        // except Ask, which toggles a panel; undo that if it happens.
        let ask_before = shell.read_with(cx, |s, _| s.route().ask_open());
        press("enter", cx);
        if shell.read_with(cx, |s, _| s.route().ask_open()) != ask_before {
            press("enter", cx);
        }
        // Enter on the database name opens the menu of open databases
        // (issue #166); Escape closes it.
        if shell.read_with(cx, |s, _| s.database_menu().is_open()) {
            press("escape", cx);
        }
        if shell.read_with(cx, |s, _| s.route().scope()) != Scope::Database {
            shell.update(cx, |s, cx| s.navigate(cx, Route::show_database));
            cx.run_until_parked();
        }
    }
    for tab in &DatabaseTab::ALL[1..] {
        press("tab", cx);
        press("enter", cx);
        assert_eq!(tab_of(&shell, cx), (Scope::Database, *tab));
    }
}

#[gpui::test]
fn the_rail_switches_scope(cx: &mut TestAppContext) {
    let (shell, cx) = open(ThemeChoice::Dark, cx);
    click("rail-fleet", cx);
    assert_eq!(tab_of(&shell, cx).0, Scope::Fleet);
    click("rail-settings", cx);
    assert_eq!(tab_of(&shell, cx).0, Scope::Settings);
    click("rail-database", cx);
    assert_eq!(tab_of(&shell, cx).0, Scope::Database);
    click("rail-ask", cx);
    assert!(shell.read_with(cx, |s, _| s.route().ask_open()));
    click("rail-ask", cx);
    assert!(!shell.read_with(cx, |s, _| s.route().ask_open()));
    press(cmd(","), cx);
    assert_eq!(tab_of(&shell, cx).0, Scope::Settings);
}

#[gpui::test]
fn fleet_home_uses_its_own_preview_and_keeps_ask_available(cx: &mut TestAppContext) {
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let (_shell, cx) = open(choice, &mut app);
        press(cmd("2"), cx);
        assert!(bounds("home", cx).is_some());
        assert!(bounds("sidebar", cx).is_none());
        assert!(bounds("right-panel", cx).is_none());
        click("rail-ask", cx);
        assert!(bounds("right-panel", cx).is_some());
        click("rail-ask", cx);
        assert!(bounds("right-panel", cx).is_none());
    }
}

#[gpui::test]
fn panels_collapse_and_restore(cx: &mut TestAppContext) {
    let (shell, cx) = open_with_a_database(ThemeChoice::Dark, cx);
    // No sidebar outside Query, and its shortcut does nothing there.
    assert!(bounds("sidebar", cx).is_none());
    press(cmd("b"), cx);
    assert!(!shell.read_with(cx, |s, _| s.layout().sidebar.collapsed));

    press(cmd("2"), cx);
    assert!(bounds("sidebar", cx).is_some());
    assert!(bounds("right-panel", cx).is_some());
    press(cmd("b"), cx);
    assert!(bounds("sidebar", cx).is_none());
    press(cmd("alt-b"), cx);
    assert!(bounds("right-panel", cx).is_none());
    // Collapsed panels stay collapsed on another tab.
    press(cmd("1"), cx);
    assert!(bounds("right-panel", cx).is_none());
    press(cmd("alt-b"), cx);
    assert!(bounds("right-panel", cx).is_some());
    press(cmd("2"), cx);
    press(cmd("b"), cx);
    let sidebar = bounds("sidebar", cx).expect("the sidebar is back");
    assert_eq!(sidebar.size.width, px(SIDEBAR.default));
}

#[gpui::test]
fn dragging_an_edge_resizes_its_panel(cx: &mut TestAppContext) {
    let (shell, cx) = open_with_a_database(ThemeChoice::Light, cx);
    press(cmd("2"), cx);
    let drag = |selector: &'static str, by: f32, cx: &mut VisualTestContext| {
        let start = bounds(selector, cx).expect("an edge").center();
        let end = point(start.x + px(by), start.y);
        cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(
            point(start.x + px(by / 2.), start.y),
            MouseButton::Left,
            Modifiers::none(),
        );
        cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
    };
    let widths = |cx: &mut VisualTestContext| {
        shell.read_with(cx, |s, _| {
            (s.layout().sidebar.width, s.layout().inspector.width)
        })
    };
    let (sidebar, inspector) = widths(cx);
    drag(Side::Left.edge_selector(), 60., cx);
    let (sidebar_after, _) = widths(cx);
    assert!(
        (sidebar_after - (sidebar + 60.)).abs() < 4.,
        "{sidebar} -> {sidebar_after}"
    );
    drag(Side::Right.edge_selector(), -40., cx);
    let (_, inspector_after) = widths(cx);
    assert!(
        (inspector_after - (inspector + 40.)).abs() < 4.,
        "{inspector} -> {inspector_after}"
    );
    assert_eq!(
        bounds("right-panel", cx).unwrap().size.width,
        px(inspector_after)
    );
    // Dragging far past a limit stops at it.
    drag(Side::Left.edge_selector(), -500., cx);
    assert_eq!(widths(cx).0, SIDEBAR.min);
    drag(Side::Right.edge_selector(), -2000., cx);
    assert_eq!(widths(cx).1, INSPECTOR.max);
}

#[gpui::test]
fn edges_move_by_keyboard(cx: &mut TestAppContext) {
    let (shell, cx) = open_with_a_database(ThemeChoice::Dark, cx);
    press(cmd("2"), cx);
    // Walk the focus until the arrow keys move the sidebar's edge, which comes
    // after the search field and the rail. No other stop answers the arrows.
    let mut stops = 0;
    let before = shell.read_with(cx, |s, _| s.layout().sidebar.width);
    while shell.read_with(cx, |s, _| s.layout().sidebar.width) == before {
        stops += 1;
        assert!(stops < 12, "no stop moved the sidebar edge");
        press("tab", cx);
        press("right", cx);
    }
    assert_eq!(
        shell.read_with(cx, |s, _| s.layout().sidebar.width),
        before + EDGE_STEP
    );
    press("left", cx);
    press("left", cx);
    assert_eq!(
        shell.read_with(cx, |s, _| s.layout().sidebar.width),
        before - EDGE_STEP
    );
}

#[gpui::test]
fn the_smallest_window_keeps_the_layout_intact(cx: &mut TestAppContext) {
    let (shell, cx) = open_with_a_database(ThemeChoice::Dark, cx);
    press(cmd("2"), cx);
    shell.update(cx, |s, cx| {
        s.set_panel_width(Side::Left, SIDEBAR.max, cx);
        s.set_panel_width(Side::Right, INSPECTOR.max, cx);
    });
    cx.simulate_resize(size(px(MIN_WINDOW.0), px(MIN_WINDOW.1)));
    cx.run_until_parked();
    let sidebar = bounds("sidebar", cx).unwrap();
    let right = bounds("right-panel", cx).unwrap();
    assert!(sidebar.size.width >= px(SIDEBAR.min - 0.5));
    assert!(right.size.width >= px(INSPECTOR.min - 0.5));
    assert!(right.right() <= px(MIN_WINDOW.0 + 0.5), "{right:?}");
    let centre = right.left() - sidebar.right();
    assert!(centre >= px(MIN_CENTRE_WIDTH - 0.5), "{centre:?}");
    // The chosen widths are kept for when the window grows again.
    assert_eq!(
        shell.read_with(cx, |s, _| s.layout().sidebar.width),
        SIDEBAR.max
    );
    // Every tab still has its bar entry on screen.
    for tab in DatabaseTab::ALL {
        let b = bounds(tab_selector(tab), cx).unwrap();
        assert!(
            b.right() <= right.left(),
            "{tab:?} is cut off: {b:?} {right:?} {sidebar:?}"
        );
        assert!(b.bottom() <= sidebar.bottom(), "{tab:?} {b:?}");
    }
    // The status bar is inside the window, along its bottom, and the panels end
    // above it.
    let status = bounds("status-bar", cx).expect("the status bar");
    assert!(
        (status.bottom() - px(MIN_WINDOW.1)).abs() < px(0.5),
        "{status:?}"
    );
    assert_eq!(status.size.width, px(MIN_WINDOW.0));
    let height = relatitor_core::shell::STATUS_BAR_HEIGHT;
    assert!(status.size.height >= px(height - 0.5));
    assert!(sidebar.bottom() <= status.top() + px(0.5), "{sidebar:?}");
    assert!(right.bottom() <= status.top() + px(0.5), "{right:?}");
    assert!(bounds("status-item-engine-version", cx).is_some());
}

#[gpui::test]
fn every_scope_draws_in_both_themes(cx: &mut TestAppContext) {
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let (shell, cx) = open(choice, &mut app);
        let want = match choice {
            ThemeChoice::Light => Appearance::Light,
            _ => Appearance::Dark,
        };
        assert_eq!(cx.update(|_, cx| cx.theme().appearance), want);
        for start in [
            "overview",
            "query",
            "ask",
            "explore",
            "ontology",
            "schema",
            "operate",
            "fleet",
            "settings",
            "ask-panel",
        ] {
            shell.update(cx, |s, cx| {
                s.start_at(start);
                cx.notify();
            });
            cx.run_until_parked();
            assert!(bounds("title-bar", cx).is_some(), "{start}");
            assert!(bounds("rail-settings", cx).is_some(), "{start}");
        }
        // The Ask panel takes the right in the settings scope too.
        assert!(bounds("right-panel", cx).is_some());
    }
}

#[gpui::test]
fn a_graph_selection_fills_the_inspector(cx: &mut TestAppContext) {
    let (shell, cx) = open_with_a_database(ThemeChoice::Dark, cx);
    shell.update(cx, |s, cx| {
        s.navigate(cx, |route| {
            route.select(Some(relatitor_core::shell::Selected::Node("c1".into())))
        })
    });
    cx.run_until_parked();
    assert_eq!(
        shell.read_with(cx, |s, _| s.route().selection().cloned()),
        Some(relatitor_core::shell::Selected::Node("c1".into()))
    );
    // The inspector draws it without a graph surface present.
    assert!(bounds("right-panel", cx).is_some());
}
