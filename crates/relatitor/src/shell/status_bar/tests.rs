//! The status bar, as a value and drawn headless in the shell, in both themes.

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use relatitor_core::settings::ThemeChoice;
use relatitor_core::shell::{STATUS_BAR_HEIGHT, Scope, ShellLayout};

use super::*;
use crate::shell::key_bindings;
use crate::theme;
use crate::ui;

const THEMES: [ThemeChoice; 2] = [ThemeChoice::Dark, ThemeChoice::Light];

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
            crate::shell::SurfacePolicy::Never,
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1280.), px(800.)));
    cx.run_until_parked();
    (shell, cx)
}

fn update(shell: &Entity<Shell>, cx: &mut VisualTestContext, change: impl FnOnce(&mut StatusBar)) {
    shell.update(cx, |shell, cx| shell.update_status_bar(cx, change));
    cx.run_until_parked();
}

#[test]
fn a_new_bar_holds_only_the_engine_version() {
    let bar = StatusBar::new();
    assert_eq!(bar.items().len(), 1);
    assert_eq!(bar.items()[0].id, ENGINE_ITEM);
    assert_eq!(bar.items()[0].label, SharedString::from(engine_label()));
    assert_eq!(bar.items()[0].action, None);
    assert_eq!(bar.message(), None);
}

#[test]
fn a_duplicate_id_and_an_unknown_action_are_refused() {
    let mut bar = StatusBar::new();
    assert_eq!(
        bar.add_item(StatusItem::new(ENGINE_ITEM, "again")),
        Err(StatusItemError::DuplicateId(ENGINE_ITEM))
    );
    assert_eq!(
        bar.add_item(StatusItem::new("cli", "relate").action("nowhere.nothing")),
        Err(StatusItemError::UnknownAction("nowhere.nothing"))
    );
    assert_eq!(bar.items().len(), 1, "a refused item is not added");
    assert_eq!(
        bar.add_item(StatusItem::new("cli", "relate").action("shell.show_settings")),
        Ok(())
    );
    assert_eq!(
        bar.add_item(StatusItem::new("cli", "other")),
        Err(StatusItemError::DuplicateId("cli"))
    );
    assert!(
        StatusItemError::UnknownAction("x.y")
            .to_string()
            .contains("x.y")
    );
}

#[test]
fn items_are_removed_by_id() {
    let mut bar = StatusBar::new();
    bar.add_item(StatusItem::new("one", "One").icon(Icon::Check))
        .unwrap();
    bar.add_item(StatusItem::new("two", "Two")).unwrap();
    let ids = |bar: &StatusBar| bar.items().iter().map(|i| i.id).collect::<Vec<_>>();
    assert_eq!(ids(&bar), [ENGINE_ITEM, "one", "two"]);
    assert!(bar.remove_item("one"));
    assert!(!bar.remove_item("one"));
    assert_eq!(ids(&bar), [ENGINE_ITEM, "two"]);
}

#[gpui::test]
fn the_engine_version_is_on_the_status_bar_not_the_title_bar(cx: &mut TestAppContext) {
    for choice in THEMES {
        let mut app = cx.clone();
        let (shell, cx) = open(choice, &mut app);
        for start in ["overview", "query", "fleet", "settings", "ask-panel"] {
            shell.update(cx, |s, cx| {
                s.start_at(start);
                cx.notify();
            });
            cx.run_until_parked();
            let bar = cx.debug_bounds("status-bar").expect("the status bar");
            let title = cx.debug_bounds("title-bar").expect("the title bar");
            let engine = cx
                .debug_bounds("status-item-engine-version")
                .expect("the engine item");
            // The bar runs along the bottom of the window, full width.
            assert_eq!(bar.bottom(), px(800.), "{choice:?} {start}");
            assert_eq!(bar.size.width, px(1280.), "{choice:?} {start}");
            assert_eq!(bar.size.height, px(STATUS_BAR_HEIGHT), "{choice:?} {start}");
            // The engine item is inside it, at the right, and not in the title bar.
            assert!(bar.contains(&engine.center()), "{choice:?} {start}");
            assert!(engine.left() > bar.center().x, "{choice:?} {start}");
            assert!(engine.top() >= title.bottom(), "{choice:?} {start}");
        }
    }
}

#[gpui::test]
fn an_item_added_through_the_api_appears_and_can_be_removed(cx: &mut TestAppContext) {
    for choice in THEMES {
        let mut app = cx.clone();
        let (shell, cx) = open(choice, &mut app);
        assert!(cx.debug_bounds("status-item-test-cli").is_none());
        update(&shell, cx, |bar| {
            bar.add_item(StatusItem::new("test-cli", "relate CLI 1.6.0").icon(Icon::Check))
                .unwrap()
        });
        let bar = cx.debug_bounds("status-bar").unwrap();
        let item = cx
            .debug_bounds("status-item-test-cli")
            .expect("the new item is drawn");
        let engine = cx.debug_bounds("status-item-engine-version").unwrap();
        assert!(bar.contains(&item.center()), "{choice:?}");
        assert!(item.left() >= engine.right(), "added items go on the right");
        assert!(shell.read_with(cx, |s, _| s.status_bar().items().len()) == 2);

        let mut removed = false;
        update(&shell, cx, |bar| removed = bar.remove_item("test-cli"));
        assert!(removed);
        assert!(
            cx.debug_bounds("status-item-test-cli").is_none(),
            "{choice:?}"
        );
        assert!(cx.debug_bounds("status-item-engine-version").is_some());
    }
}

#[gpui::test]
fn clicking_an_item_runs_its_action(cx: &mut TestAppContext) {
    let (shell, cx) = open(ThemeChoice::Dark, cx);
    update(&shell, cx, |bar| {
        bar.add_item(StatusItem::new("go-settings", "Settings").action("shell.show_settings"))
            .unwrap()
    });
    assert_eq!(
        shell.read_with(cx, |s, _| s.route().scope()),
        Scope::Database
    );
    let at = cx.debug_bounds("status-item-go-settings").unwrap().center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        shell.read_with(cx, |s, _| s.route().scope()),
        Scope::Settings
    );
    // An item with no action is a label: a click changes nothing.
    let at = cx
        .debug_bounds("status-item-engine-version")
        .unwrap()
        .center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        shell.read_with(cx, |s, _| s.route().scope()),
        Scope::Settings
    );
}

#[gpui::test]
fn a_message_shows_on_the_left(cx: &mut TestAppContext) {
    for choice in THEMES {
        let mut app = cx.clone();
        let (shell, cx) = open(choice, &mut app);
        assert!(cx.debug_bounds("status-message").is_none());
        update(&shell, cx, |bar| {
            bar.set_message(Some(StatusMessage {
                text: "Settings are not saved this session".into(),
                icon: Icon::Warning,
                tone: PillTone::Warning,
            }))
        });
        let bar = cx.debug_bounds("status-bar").unwrap();
        let message = cx.debug_bounds("status-message").expect("the message");
        assert!(bar.contains(&message.center()), "{choice:?}");
        assert!(message.center().x < bar.center().x, "{choice:?}");
        update(&shell, cx, |bar| bar.set_message(None));
        assert!(cx.debug_bounds("status-message").is_none(), "{choice:?}");
    }
}
