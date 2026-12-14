//! Exercise both palette actions on a temporary local store. The CLI check
//! never touches a real executable, settings folder or keychain here.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{TestAppContext, VisualTestContext, px, size};
use relatitor_core::cli::CliStatus;
use relatitor_core::settings::{SettingsStore, ThemeChoice};
use relatitor_core::shell::{DatabaseRef, OpenState, ShellLayout};

use super::*;
use crate::services::CliCheck;
use crate::shell::{SurfacePolicy, key_bindings};
use crate::{theme, ui};

fn wait_for(cx: &mut VisualTestContext, mut done: impl FnMut(&mut VisualTestContext) -> bool) {
    let start = Instant::now();
    loop {
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
        if done(cx) {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(45));
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn edit(
    shell: &Entity<Shell>,
    id: Option<DatabaseId>,
    fields: &[(usize, &str)],
    cx: &mut VisualTestContext,
) {
    shell.read_with(cx, |s, _| {
        assert!(
            s.limits.forms.contains_key(&id),
            "missing form {id:?} in {:?}",
            s.route().scope()
        )
    });
    for selector in [
        "limit-field-0",
        "limit-field-1",
        "limit-field-2",
        "limit-field-3",
        "limit-field-4",
        "limit-field-5",
    ] {
        assert!(
            cx.debug_bounds(selector).is_some(),
            "{selector}, {id:?}, {fields:?}"
        );
    }
    cx.update(|window, cx| {
        shell.update(cx, |s, cx| {
            for &(index, value) in fields {
                s.limits.forms[&id].fields[index].update(cx, |input, cx| input.set_text(value, cx));
            }
            s.apply_limits(id, window, cx);
        })
    });
    cx.run_until_parked();
}

#[gpui::test]
fn adjust_session_and_defaults_with_a_missing_cli(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        cx.update(|cx| {
            theme::init_for_tests(theme, cx);
            ui::init(cx);
            cx.bind_keys(key_bindings());
            cx.set_global(CliCheck(Arc::new(|| CliStatus::Missing)));
        });
        let dir = std::env::temp_dir().join(format!(
            "relatitor-limits-{}-{:?}-{theme:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("local.rl");
        {
            let db = relate::Database::open(path.to_str().unwrap()).unwrap();
            db.connect().unwrap().query("CREATE (:Item)").unwrap();
            db.checkpoint().unwrap();
        }
        let store = SettingsStore::at(&dir);
        let (shell, cx) = cx.add_window_view(|window, cx| {
            Shell::new(
                ShellLayout::default(),
                Some(store.clone()),
                SurfacePolicy::Never,
                window,
                cx,
            )
        });
        cx.simulate_resize(size(px(1280.), px(800.)));
        wait_for(cx, |cx| cx.debug_bounds("status-item-skill").is_some());
        shell.read_with(cx, |s, _| {
            assert_eq!(s.status.items()[1].label.as_ref(), "CLI missing")
        });
        cx.dispatch_action(DefaultLimits);
        cx.run_until_parked();
        edit(&shell, None, &[(1, "10"), (4, "0")], cx);
        assert!(cx.debug_bounds("limits-message").is_some());
        assert_eq!(store.load_app().default_limits, LimitChoices::default());
        edit(&shell, None, &[(4, "12 s"), (5, "17")], cx);
        assert_eq!(store.load_app().default_limits.traversal_depth, Some(10));
        let id = shell.update(cx, |s, cx| {
            s.open_database(DatabaseRef::from_path(&path), cx)
        });
        wait_for(cx, |cx| {
            shell.read_with(cx, |s, _| {
                s.workspace().get(id).unwrap().state() != &OpenState::Opening
            })
        });
        shell.read_with(cx, |s, _| {
            let values = s.limit_values(Some(id)).unwrap().0;
            assert_eq!(values.limits.traversal_depth, Some(10));
            assert_eq!(values.query.timeout, Duration::from_secs(12));
            assert_eq!(values.query.row_limit, RowLimit::First(17));
        });
        cx.dispatch_action(SessionLimits);
        cx.run_until_parked();
        edit(&shell, Some(id), &[(1, "2"), (4, "500 ms"), (5, "6")], cx);
        wait_for(cx, |cx| {
            shell.read_with(cx, |s, _| {
                !s.limits.forms.get(&Some(id)).is_some_and(|f| f.applying)
            })
        });
        shell.update(cx, |s, cx| {
            assert!(
                !s.limits.forms.contains_key(&Some(id)),
                "{:?}",
                s.limits.messages
            );
            let values = s.limit_values(Some(id)).unwrap().0;
            assert_eq!(values.limits.traversal_depth, Some(2));
            assert_eq!(values.query.timeout, Duration::from_millis(500));
            assert_eq!(values.query.row_limit, RowLimit::First(6));
            assert_eq!(store.load_app().default_limits.traversal_depth, Some(10));
            s.close_database(id, cx);
            assert!(!s.limits.messages.contains_key(&Some(id)));
            s.persist.store = None;
        });
        wait_for(cx, |cx| {
            shell.read_with(cx, |s, _| s.workspace().get(id).is_none())
        });
        store.flush().unwrap();
        drop(store);
        let _ = std::fs::remove_dir_all(dir);
    }
}
