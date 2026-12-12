//! The guardrail pills remembered per database, headless (issue #276). No
//! graph surface is made (`SurfacePolicy::Never`), so these run on every
//! platform in CI.
//!
//! The settings are kept in a temporary folder (`SettingsStore::at`), never
//! the real settings folder. The databases are small stores the embedded
//! engine writes in other temporary folders, so no fixture is needed. Waiting
//! advances the test clock and never sleeps.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::{Entity, TestAppContext, VisualTestContext, px, size};
use relatitor_core::query::history::store_identity;
use relatitor_core::query::{QueryGuardrails, RowLimit};
use relatitor_core::settings::{
    DatabaseGuardrails, RememberedRowLimit, STORE_FILE, SettingsStore, ThemeChoice,
};
use relatitor_core::shell::{DatabaseId, DatabaseRef, DatabaseTab, OpenState, ShellLayout};

use crate::query_runner::POLL_INTERVAL;
use crate::shell::{Shell, SurfacePolicy, key_bindings};
use crate::theme;
use crate::ui;

/// How long a test waits in real time before it gives up.
const PATIENCE: Duration = Duration::from_secs(60);

/// A temporary folder, removed when dropped. (The app crate has no
/// `tempfile`.)
struct TempFolder(PathBuf);

impl TempFolder {
    fn new(what: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "relatitor-remembered-test-{what}-{}-{n}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).expect("a temporary folder");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A single-file Relate store in a temporary folder, written by the embedded
/// engine: a settings store saved once.
fn small_store(what: &str) -> (TempFolder, PathBuf) {
    let dir = TempFolder::new(what);
    let maker = SettingsStore::at(dir.path());
    maker.update_app(|app| app.theme = ThemeChoice::Light);
    maker.flush().expect("the store is written");
    drop(maker);
    let path = dir.path().join(STORE_FILE);
    assert!(path.is_file());
    (dir, path)
}

/// A shell in a window, keeping its settings in `settings`.
fn open_shell<'a>(
    settings: &SettingsStore,
    cx: &'a mut TestAppContext,
) -> (Entity<Shell>, &'a mut VisualTestContext) {
    cx.update(|cx| {
        theme::init_for_tests(ThemeChoice::Dark, cx);
        ui::init(cx);
        cx.bind_keys(key_bindings());
    });
    let store = settings.clone();
    let (shell, cx) = cx.add_window_view(|window, cx| {
        Shell::new(
            ShellLayout::default(),
            Some(store),
            SurfacePolicy::Never,
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1280.), px(800.)));
    cx.run_until_parked();
    (shell, cx)
}

/// Advances the test clock until `until` holds. The store opens on threads
/// of its own, so this yields between steps; it never sleeps.
fn settle(cx: &mut VisualTestContext, mut until: impl FnMut(&mut VisualTestContext) -> bool) {
    let started = Instant::now();
    loop {
        cx.executor().advance_clock(POLL_INTERVAL);
        cx.run_until_parked();
        if until(cx) {
            return;
        }
        assert!(started.elapsed() < PATIENCE, "did not settle");
        std::thread::yield_now();
    }
}

/// Opens `path` and makes its Query tab.
fn open_query(shell: &Entity<Shell>, path: &Path, cx: &mut VisualTestContext) -> DatabaseId {
    let id = shell.update(cx, |s, cx| {
        s.open_database(DatabaseRef::from_path(path), cx)
    });
    settle(cx, |cx| {
        shell.read_with(cx, |s, _| {
            s.workspace().get(id).map(|db| db.state().clone()) != Some(OpenState::Opening)
        })
    });
    assert_eq!(
        shell.read_with(cx, |s, _| s
            .workspace()
            .get(id)
            .map(|db| db.state().clone())),
        Some(OpenState::Open)
    );
    shell.update(cx, |s, cx| {
        s.select_tab(DatabaseTab::Query, cx);
        assert!(s.ensure_query_tab(id, cx));
    });
    cx.run_until_parked();
    id
}

/// Closes `id` and waits until its store is released.
fn close(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) {
    shell.update(cx, |s, cx| s.close_database(id, cx));
    settle(cx, |cx| {
        shell.read_with(cx, |s, _| s.workspace().get(id).is_none())
    });
}

fn guardrails(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> QueryGuardrails {
    shell.read_with(cx, |s, _| s.query.get(id).unwrap().guardrails)
}

fn safe_mode(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> bool {
    shell.read_with(cx, |s, _| {
        s.workspace()
            .get(id)
            .unwrap()
            .session()
            .unwrap()
            .safe_mode()
    })
}

#[gpui::test]
fn the_pills_come_back_when_a_database_opens_again(cx: &mut TestAppContext) {
    let (_a_dir, a_path) = small_store("a");
    let (_b_dir, b_path) = small_store("b");
    let settings_dir = TempFolder::new("settings");
    let settings = SettingsStore::at(settings_dir.path());
    let (shell, cx) = open_shell(&settings, cx);
    let defaults = QueryGuardrails::default();

    let a = open_query(&shell, &a_path, cx);
    assert_eq!(guardrails(&shell, a, cx), defaults, "nothing saved yet");
    assert!(safe_mode(&shell, a, cx), "the default");

    shell.update(cx, |s, cx| {
        s.set_query_timeout(a, Duration::from_secs(45), cx);
        s.set_query_row_limit(a, RowLimit::All, cx);
        s.set_query_safe_mode(a, false, cx);
    });
    // Safe mode opens the store again, off the UI thread.
    settle(cx, |cx| {
        shell.read_with(cx, |s, cx| !s.query.get(a).unwrap().is_busy(cx))
    });
    assert!(!safe_mode(&shell, a, cx));
    settings.flush().unwrap();
    let saved = DatabaseGuardrails {
        timeout: Duration::from_secs(45),
        safe_mode: false,
        row_limit: RememberedRowLimit::All,
    };
    let identity = store_identity(&DatabaseRef::from_path(&a_path));
    assert_eq!(settings.load_guardrails(&identity).unwrap(), Some(saved));

    // The namespace is not remembered.
    shell.update(cx, |s, cx| {
        s.set_query_namespace(a, relatitor_core::session::Namespace::System, cx)
    });
    settings.flush().unwrap();
    assert_eq!(settings.load_guardrails(&identity).unwrap(), Some(saved));
    close(&shell, a, cx);

    // Opened again: the tab starts from the pills chosen last.
    let a = open_query(&shell, &a_path, cx);
    let back = guardrails(&shell, a, cx);
    assert_eq!(back.timeout, Duration::from_secs(45));
    assert_eq!(back.row_limit, RowLimit::All);
    assert_eq!(back.namespace, defaults.namespace);
    assert!(!safe_mode(&shell, a, cx), "the session opened with it");

    // Another database is unaffected.
    let b = open_query(&shell, &b_path, cx);
    assert_eq!(guardrails(&shell, b, cx), defaults);
    assert!(safe_mode(&shell, b, cx));
    let b_identity = store_identity(&DatabaseRef::from_path(&b_path));
    assert_eq!(settings.load_guardrails(&b_identity).unwrap(), None);
}

#[gpui::test]
fn a_refused_value_saves_nothing(cx: &mut TestAppContext) {
    let (_dir, path) = small_store("refused");
    let settings_dir = TempFolder::new("settings-refused");
    let settings = SettingsStore::at(settings_dir.path());
    let (shell, cx) = open_shell(&settings, cx);
    let id = open_query(&shell, &path, cx);

    // The timeout cannot be removed (ADR-0048), and a zero row limit is
    // refused: the old values stay and nothing is saved.
    shell.update(cx, |s, cx| {
        s.set_query_timeout(id, Duration::ZERO, cx);
        s.set_query_row_limit(id, RowLimit::First(0), cx);
    });
    cx.run_until_parked();
    assert_eq!(guardrails(&shell, id, cx), QueryGuardrails::default());
    settings.flush().unwrap();
    let identity = store_identity(&DatabaseRef::from_path(&path));
    assert_eq!(settings.load_guardrails(&identity).unwrap(), None);

    // A typed row limit is saved like a preset.
    shell.update(cx, |s, cx| s.apply_query_row_limit_text(id, "2,500", cx));
    cx.run_until_parked();
    settings.flush().unwrap();
    assert_eq!(
        settings
            .load_guardrails(&identity)
            .unwrap()
            .map(|g| g.row_limit),
        Some(RememberedRowLimit::First(2_500))
    );
}
