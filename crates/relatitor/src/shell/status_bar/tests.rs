//! The status bar, as a value and drawn headless in the shell, in both themes.

use std::path::PathBuf;

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use relatitor_core::settings::{STORE_FILE, ThemeChoice};
use relatitor_core::shell::{STATUS_BAR_HEIGHT, Scope, ShellLayout};

use super::*;
use crate::shell::key_bindings;
use crate::theme;
use crate::ui;

const THEMES: [ThemeChoice; 2] = [ThemeChoice::Dark, ThemeChoice::Light];

fn open(choice: ThemeChoice, cx: &mut TestAppContext) -> (Entity<Shell>, &mut VisualTestContext) {
    open_with(choice, None, cx)
}

fn open_with(
    choice: ThemeChoice,
    store: Option<SettingsStore>,
    cx: &mut TestAppContext,
) -> (Entity<Shell>, &mut VisualTestContext) {
    cx.update(|cx| {
        theme::init_for_tests(choice, cx);
        ui::init(cx);
        cx.bind_keys(key_bindings());
    });
    let (shell, cx) = cx.add_window_view(|window, cx| {
        Shell::new(
            ShellLayout::default(),
            store,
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
    assert_eq!(bar.message(&Route::new()), None);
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
            bar.set_global_message(Some(StatusMessage {
                text: "Settings are not saved this session".into(),
                icon: Icon::Warning,
                tone: PillTone::Warning,
            }))
        });
        let bar = cx.debug_bounds("status-bar").unwrap();
        let message = cx.debug_bounds("status-message").expect("the message");
        assert!(bar.contains(&message.center()), "{choice:?}");
        assert!(message.center().x < bar.center().x, "{choice:?}");
        update(&shell, cx, |bar| bar.set_global_message(None));
        assert!(cx.debug_bounds("status-message").is_none(), "{choice:?}");
    }
}

/// One notice of each kind.
fn every_notice() -> Vec<SettingsNotice> {
    vec![
        SettingsNotice::Locked {
            path: PathBuf::from("settings.rl"),
        },
        SettingsNotice::NewerApp {
            found: 9,
            supported: 1,
        },
        SettingsNotice::NewerEngine {
            message: "format 99".into(),
        },
        SettingsNotice::MovedAside {
            moved_to: PathBuf::from("settings.rl.corrupt-1"),
            reason: "not a store".into(),
        },
        SettingsNotice::Unavailable {
            message: "permission denied".into(),
        },
    ]
}

fn set_message() -> StatusMessage {
    StatusMessage {
        text: "Something else".into(),
        icon: Icon::Check,
        tone: PillTone::Confirmed,
    }
}

/// A new, empty folder for one test.
fn temp_folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "relatitor-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_settings_notice_is_shown_ahead_of_the_message() {
    let route = Route::new();
    let mut bar = StatusBar::new();
    assert_eq!(
        bar.shown_message(&route),
        None,
        "nothing set, nothing shown"
    );
    bar.set_global_message(Some(set_message()));
    assert_eq!(bar.shown_message(&route), Some(set_message()));
    for notice in every_notice() {
        bar.set_settings_notice(Some(notice.clone()));
        assert_eq!(bar.settings_notice(), Some(&notice));
        let shown = bar.shown_message(&route).expect("the notice");
        assert_eq!(shown.text, SharedString::from(notice.message()));
        assert_eq!(shown.icon, Icon::Warning, "{notice:?}");
        assert_eq!(shown.tone, PillTone::Warning, "{notice:?}");
        // The global message is kept behind the settings notice.
        assert_eq!(bar.message(&route), Some(&set_message()));
    }
    bar.set_settings_notice(None);
    assert_eq!(bar.settings_notice(), None);
    assert_eq!(bar.shown_message(&route), Some(set_message()));
    bar.set_global_message(None);
    assert_eq!(bar.shown_message(&route), None);
}

#[gpui::test]
fn each_settings_notice_shows_on_the_left(cx: &mut TestAppContext) {
    for choice in THEMES {
        let mut app = cx.clone();
        let (shell, cx) = open(choice, &mut app);
        // No store, so no notice: nothing on the left.
        assert_eq!(
            shell.read_with(cx, |s, _| s.status_bar().settings_notice().cloned()),
            None
        );
        assert!(cx.debug_bounds("status-message").is_none(), "{choice:?}");
        for notice in every_notice() {
            update(&shell, cx, |bar| {
                bar.set_settings_notice(Some(notice.clone()))
            });
            let bar = cx.debug_bounds("status-bar").unwrap();
            let message = cx
                .debug_bounds("status-message")
                .unwrap_or_else(|| panic!("{choice:?} {notice:?} is not drawn"));
            assert!(bar.contains(&message.center()), "{choice:?} {notice:?}");
            assert!(message.left() < bar.center().x, "{choice:?} {notice:?}");
            let engine = cx.debug_bounds("status-item-engine-version").unwrap();
            assert!(message.right() <= engine.left(), "{choice:?} {notice:?}");
        }
        update(&shell, cx, |bar| bar.set_settings_notice(None));
        assert!(cx.debug_bounds("status-message").is_none(), "{choice:?}");
    }
}

#[gpui::test]
fn a_notice_from_the_shells_store_shows_at_start(cx: &mut TestAppContext) {
    for choice in THEMES {
        // A store file that is not a store: the store moves it aside and says so.
        let dir = temp_folder("status-notice");
        let garbage: Vec<u8> = (0..4096u32)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
            .collect();
        std::fs::write(dir.join(STORE_FILE), &garbage).unwrap();

        let mut app = cx.clone();
        let (shell, cx) = open_with(choice, Some(SettingsStore::at(&dir)), &mut app);
        let notice = shell.read_with(cx, |s, _| s.status_bar().settings_notice().cloned());
        let Some(notice @ SettingsNotice::MovedAside { .. }) = notice else {
            panic!("{choice:?}: {notice:?}");
        };
        let shown = shell.read_with(cx, |s, _| s.status_bar().shown_message(s.route()));
        assert_eq!(
            shown.map(|m| m.text),
            Some(SharedString::from(notice.message()))
        );
        assert!(cx.debug_bounds("status-message").is_some(), "{choice:?}");

        // A refresh with the notice unchanged keeps it.
        shell.update(cx, |s, cx| s.refresh_settings_notice(cx));
        assert_eq!(
            shell.read_with(cx, |s, _| s.status_bar().settings_notice().cloned()),
            Some(notice)
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}

#[gpui::test]
fn a_store_with_no_notice_changes_nothing(cx: &mut TestAppContext) {
    let dir = temp_folder("status-no-notice");
    let (shell, cx) = open_with(ThemeChoice::Dark, Some(SettingsStore::at(&dir)), cx);
    assert_eq!(
        shell.read_with(cx, |s, _| s.status_bar().settings_notice().cloned()),
        None
    );
    assert!(cx.debug_bounds("status-message").is_none());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn version_probe_never_infers_a_release_or_a_skill_from_human_output() {
    use relatitor_core::engine::ENGINE_VERSION;

    let mut status = StatusBar::new();
    status.cli(None);
    assert_eq!(status.items()[1].label.as_ref(), "Checking CLI…");
    for (cli, label) in [
        (
            CliStatus::Ready {
                program: "relate".into(),
                version: ENGINE_VERSION.into(),
            },
            format!("CLI v{ENGINE_VERSION}"),
        ),
        (CliStatus::Missing, "CLI missing".into()),
        (
            CliStatus::Mismatch {
                program: "relate".into(),
                found: "1.5.0".into(),
                expected: ENGINE_VERSION,
            },
            "CLI v1.5.0 · mismatch".into(),
        ),
        (
            CliStatus::Unreadable {
                program: "relate".into(),
                reason: "bad output".into(),
            },
            "CLI unreadable".into(),
        ),
    ] {
        status.cli(Some(&cli));
        let items = status.items();
        assert_eq!(items.len(), 4);
        assert_eq!(items[0].id, ENGINE_ITEM);
        assert_eq!(items[1].label.as_ref(), label);
        assert_eq!(items[2].label.as_ref(), "Upgrade status unknown");
        assert_eq!(items[3].label.as_ref(), "Skill status unknown");
        for (item, command) in [
            (&items[2], "relate upgrade --check"),
            (&items[3], "relate skill check"),
        ] {
            assert!(item.action.is_none());
            let detail = item.detail.as_ref().unwrap();
            assert!(detail.contains(command));
            assert_eq!(
                detail.contains("No machine-readable status"),
                cli.is_ready()
            );
        }
    }
}
