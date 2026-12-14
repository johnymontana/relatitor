//! Headless value and settings checks. The cached pixel data is synthetic.
//! The real transport is tested with a loopback TLS server in the core.
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, size};
use relatitor_core::query::RunKind;
use relatitor_core::settings::ThemeChoice;
use relatitor_core::shell::{DatabaseRef, DatabaseTab, ResultSlot, Selected, ShellLayout};

use super::*;
use crate::query_runner::POLL_INTERVAL;
use crate::services::AppSecrets;
use crate::shell::{SurfacePolicy, key_bindings, tabs::query::ResultView};
use crate::{theme, ui};

const URL: &str = "https://127.0.0.1/example.png";

fn settle(view: &Entity<Shell>, cx: &mut VisualTestContext, done: impl Fn(&Shell) -> bool) {
    let start = Instant::now();
    loop {
        cx.executor().advance_clock(POLL_INTERVAL);
        cx.run_until_parked();
        if view.read_with(cx, |s, _| done(s)) {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(15));
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn click(id: &'static str, cx: &mut VisualTestContext) {
    let at = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("missing {id}"))
        .center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
}

#[gpui::test]
fn thumbnails_and_preview_require_permission_and_clear_on_switch(cx: &mut TestAppContext) {
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        cx.update(|cx| {
            theme::init_for_tests(choice, cx);
            ui::init(cx);
            cx.bind_keys(key_bindings());
            cx.set_global(AppSecrets::memory());
        });
        let dir = std::env::temp_dir().join(format!(
            "relatitor-images-{}-{:?}-{choice:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("store.rl");
        {
            let db = relate::Database::open(file.to_str().unwrap()).unwrap();
            let mut conn = db.connect().unwrap();
            conn.query("CREATE (:Example {photo: 'https://127.0.0.1/example.png'})")
                .unwrap();
            drop(conn);
            db.checkpoint().unwrap();
        }
        let store = SettingsStore::at(dir.join("app").as_path());
        let (shell, cx) = cx.add_window_view(|window, cx| {
            Shell::new(
                ShellLayout::default(),
                Some(store.clone()),
                SurfacePolicy::Never,
                window,
                cx,
            )
        });
        cx.simulate_resize(size(px(1280.), px(900.)));
        let id = shell.update(cx, |s, cx| {
            s.open_database(DatabaseRef::from_path(&file), cx)
        });
        settle(&shell, cx, |s| {
            s.workspace().get(id).is_some_and(|db| {
                db.state() == &OpenState::Open
                    && matches!(db.preferences(), PreferencesState::Loaded(_))
            })
        });
        shell.update(cx, |s, cx| {
            s.open_in_query(
                id,
                "MATCH (n:Example) RETURN n.photo LIMIT 1".into(),
                Default::default(),
                cx,
            );
            s.run_query(id, RunKind::Run, cx);
        });
        settle(&shell, cx, |s| {
            matches!(
                s.workspace().get(id).unwrap().result(),
                ResultSlot::Ready(_)
            )
        });
        shell.update(cx, |s, cx| s.show_result_view(id, ResultView::Table, cx));
        cx.run_until_parked();
        assert!(cx.debug_bounds("value-link").is_some());
        assert!(shell.read_with(cx, |s, _| s.images.access.is_none()
            && s.images.running.is_empty()));
        shell.update(cx, |s, cx| s.show_image_settings(cx));
        cx.run_until_parked();
        click("image-switch", cx);
        shell.update(cx,|s,cx|{
            assert!(matches!(s.workspace().get(id).unwrap().preferences(),PreferencesState::Loaded(p) if p.remote_images));
            s.navigate(cx,Route::show_database);
            s.prepare_images(cx);
            s.images.loaded.insert(URL.into(), (Instant::now(),Some(Arc::new(RenderImage::new([image::Frame::new(image::RgbaImage::new(10,10))])))));
            cx.refresh_windows();
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("remote-thumbnail").is_some());
        click("remote-thumbnail", cx);
        assert!(cx.debug_bounds("remote-preview").is_some());
        click("image-preview-close", cx);
        assert!(cx.debug_bounds("remote-preview").is_none());
        shell.update(cx, |s, cx| {
            s.select_tab(DatabaseTab::Overview, cx);
            s.route
                .workspace_mut()
                .get_mut(id)
                .unwrap()
                .select(Some(Selected::Node("0".into())));
            cx.notify();
        });
        settle(&shell, cx, |s| {
            s.inspector
                .get(id)
                .is_some_and(|i| i.showing() == Some(&Selected::Node("0".into())))
        });
        for _ in 0..100 {
            if cx.debug_bounds("remote-thumbnail").is_some() {
                break;
            }
            cx.executor().advance_clock(POLL_INTERVAL);
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            cx.debug_bounds("remote-thumbnail").is_some(),
            "inspector image"
        );
        shell.update(cx, |s, cx| s.show_image_settings(cx));
        cx.run_until_parked();
        click("image-switch", cx);
        click("image-clear", cx);
        settle(&shell, cx, |s| !s.images.clearing);
        shell.update(cx, |s, cx| {
            assert!(s.images.loaded.is_empty() && s.images.access.is_none());
            s.navigate(cx, Route::show_database);
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("remote-thumbnail").is_none());
        assert!(cx.debug_bounds("value-link").is_some());
        shell.update(cx, |s, cx| {
            s.close_active_database(cx);
            s.persist.store = None;
        });
        store.flush().unwrap();
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
