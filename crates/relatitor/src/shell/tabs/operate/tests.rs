//! The Operate tab's Back up and convert panel, headless (issue #56). No graph
//! surface is made (`SurfacePolicy::Never`), so these run on every platform in
//! CI.
//!
//! Each test opens a copy of a fixture from `fixtures/out` in a temporary
//! folder and writes its copies there too. A missing fixture skips with a
//! message unless `RELATITOR_REQUIRE_FIXTURES=1`, as in CI.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext, px, size};
use relatitor_core::operate::clone::{
    CloneError, StoreCounts, TargetCheck, TargetForm, equivalent_command,
};
use relatitor_core::session::{SessionError, SnapshotFormat};
use relatitor_core::settings::ThemeChoice;
use relatitor_core::shell::{DatabaseId, DatabaseRef, DatabaseTab, OpenState, ShellLayout};

use super::backup::{self, failure_words};
use super::engine_settings;
use crate::shell::tabs::query::namespace::settings_viewer;
use crate::shell::{MapsTo, Shell, SurfacePolicy, key_bindings, registry};
use crate::theme;
use crate::ui;

/// How long a test waits in real time before it gives up.
const PATIENCE: Duration = Duration::from_secs(60);

fn open_shell(
    choice: ThemeChoice,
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
            None,
            SurfacePolicy::Never,
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1600.), px(900.)));
    cx.run_until_parked();
    (shell, cx)
}

/// A built fixture in `fixtures/out`, or None, with a message, when it is not
/// built. With `RELATITOR_REQUIRE_FIXTURES=1` a missing fixture fails.
fn fixture(name: &str) -> Option<PathBuf> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("the app crate is two folders below the repository root")
        .join("fixtures")
        .join("out")
        .join(name);
    if path.exists() {
        return Some(path);
    }
    let reason = format!("fixture `{name}` has not been built; run scripts/build-fixtures.sh");
    if std::env::var("RELATITOR_REQUIRE_FIXTURES").is_ok_and(|v| v == "1") {
        panic!("{reason} (RELATITOR_REQUIRE_FIXTURES=1)");
    }
    eprintln!("SKIPPED: {reason}");
    None
}

/// Copies the store at `from` (a folder or a file) to `to`.
fn copy_store(from: &Path, to: &Path) {
    if from.is_file() {
        std::fs::copy(from, to).expect("the file copies");
        return;
    }
    std::fs::create_dir_all(to).expect("the folder is made");
    for entry in std::fs::read_dir(from).expect("a readable folder") {
        let entry = entry.expect("a folder entry");
        copy_store(&entry.path(), &to.join(entry.file_name()));
    }
}

/// A temporary folder, removed when dropped.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A copy of fixture `name` in a new temporary folder, kept until the
/// returned guard is dropped. Returns the folder too.
fn copy_of(name: &str) -> Option<(Scratch, PathBuf)> {
    // Tests run side by side and the clock can read the same for two of them.
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let from = fixture(name)?;
    let dir = std::env::temp_dir().join(format!(
        "relatitor-operate-{name}-{}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    std::fs::create_dir_all(&dir).expect("a temporary folder");
    let to = dir.join(name);
    copy_store(&from, &to);
    Some((Scratch(dir), to))
}

fn drawn(selector: &'static str, cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn click(selector: &'static str, cx: &mut VisualTestContext) {
    let at = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is not drawn"))
        .center();
    cx.simulate_click(at, gpui::Modifiers::none());
    cx.run_until_parked();
}

/// Advances the test clock and lets work finish, until `done` holds. Fails
/// after [`PATIENCE`].
fn settle(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    what: &str,
    done: impl Fn(&Shell, &gpui::App) -> bool,
) {
    let started = Instant::now();
    loop {
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
        if cx.update(|_, cx| done(shell.read(cx), cx)) {
            return;
        }
        if started.elapsed() > PATIENCE {
            panic!("{what} did not happen");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Opens `path` on the Operate tab and waits until it is open and its panel
/// is made.
fn open_operate(shell: &Entity<Shell>, path: &Path, cx: &mut VisualTestContext) -> DatabaseId {
    let id = shell.update(cx, |s, cx| {
        let id = s.open_database(DatabaseRef::from_path(path), cx);
        s.select_tab(DatabaseTab::Operate, cx);
        id
    });
    settle(shell, cx, "the open", |s, _| {
        s.workspace()
            .get(id)
            .is_some_and(|db| db.state() != &OpenState::Opening)
    });
    assert_eq!(
        shell.read_with(cx, |s, _| s.workspace().get(id).map(|d| d.state().clone())),
        Some(OpenState::Open)
    );
    settle(shell, cx, "the panel", |s, _| s.operate.get(id).is_some());
    id
}

/// The target path the panel of `id` holds.
fn target(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> PathBuf {
    cx.update(|_, cx| {
        shell
            .read(cx)
            .operate
            .get(id)
            .expect("a panel")
            .plan(cx)
            .target
    })
}

fn backup_then_wait(
    shell: &Entity<Shell>,
    id: DatabaseId,
    to: &Path,
    cx: &mut VisualTestContext,
) -> bool {
    let started = shell.update(cx, |s, cx| s.start_backup(id, to, cx));
    if started {
        settle(shell, cx, "the copy", |s, _| s.backup_ended(id));
    }
    started
}

#[gpui::test]
fn the_panel_shows_the_command_for_a_free_default_target(cx: &mut TestAppContext) {
    let Some((scratch, store)) = copy_of("basic") else {
        return;
    };
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let (shell, cx) = open_shell(choice, cx);
        let id = open_operate(&shell, &store, cx);
        assert!(drawn("operate", cx));
        assert!(drawn("backup-panel", cx));
        assert!(drawn("backup-command", cx));
        assert!(drawn("backup-path", cx));
        assert!(drawn("backup-run", cx));
        assert!(drawn("serve-panel", cx), "Serve is drawn beside it (#332)");
        assert!(!drawn("backup-exists", cx));
        let to = target(&shell, id, cx);
        assert_eq!(to.parent(), Some(scratch.0.as_path()));
        let name = to.file_name().and_then(|n| n.to_str()).expect("a name");
        assert!(name.starts_with("basic-backup-"), "{name}");
        assert_eq!(TargetForm::of(&to), TargetForm::Directory);
        cx.update(|_, cx| {
            let panel = shell.read(cx).operate.get(id).expect("a panel");
            assert_eq!(panel.check, TargetCheck::Free);
            let command = equivalent_command(&panel.plan(cx));
            assert!(command.starts_with("relate clone "), "{command}");
        });
        // Nothing was written by showing the panel.
        assert!(!to.exists());
    }
}

#[gpui::test]
fn the_form_and_format_choices_change_the_path_and_the_command(cx: &mut TestAppContext) {
    let Some((_scratch, store)) = copy_of("basic") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, cx);
    let id = open_operate(&shell, &store, cx);
    shell.update(cx, |s, cx| {
        backup::set_form(s, id, TargetForm::Bundle, cx);
        backup::set_format(s, id, Some(SnapshotFormat::Json), cx);
    });
    cx.run_until_parked();
    let to = target(&shell, id, cx);
    assert_eq!(TargetForm::of(&to), TargetForm::Bundle);
    cx.update(|_, cx| {
        let plan = shell.read(cx).operate.get(id).expect("a panel").plan(cx);
        assert!(equivalent_command(&plan).contains("--to-snapshot-format json"));
    });
    shell.update(cx, |s, cx| {
        backup::set_form(s, id, TargetForm::Directory, cx)
    });
    assert_eq!(
        TargetForm::of(&target(&shell, id, cx)),
        TargetForm::Directory
    );
}

#[gpui::test]
fn only_markdown_shows_the_copy_time_note(cx: &mut TestAppContext) {
    let Some((_scratch, store)) = copy_of("basic") else {
        return;
    };
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let (shell, cx) = open_shell(choice, cx);
        let id = open_operate(&shell, &store, cx);
        for format in backup::FORMATS.into_iter().rev() {
            let markdown = format == Some(SnapshotFormat::Markdown);
            shell.update(cx, |s, cx| backup::set_format(s, id, format, cx));
            cx.run_until_parked();
            assert_eq!(drawn("backup-markdown-note", cx), markdown);
        }
    }
}

#[gpui::test]
fn an_existing_target_shows_its_notice_and_starts_nothing(cx: &mut TestAppContext) {
    let Some((scratch, store)) = copy_of("basic") else {
        return;
    };
    let there = scratch.0.join("there.rl");
    std::fs::write(&there, b"keep these bytes").expect("a file");
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let (shell, cx) = open_shell(choice, cx);
        let id = open_operate(&shell, &store, cx);
        shell.update(cx, |s, cx| backup::set_path(s, id, &there, cx));
        cx.run_until_parked();
        assert!(drawn("backup-exists", cx));
        assert!(drawn("backup-next-free", cx));
        // The button is disabled, and starting by hand is refused too.
        click("backup-run", cx);
        assert!(shell.read_with(cx, |s, _| s.backup_ended(id)));
        assert!(!backup_then_wait(&shell, id, &there, cx));
        assert!(shell.read_with(cx, |s, _| {
            s.operate.get(id).is_some_and(|p| p.outcome.is_none())
        }));
        assert_eq!(
            std::fs::read(&there).expect("still there"),
            b"keep these bytes"
        );
        // The next free name is offered, and taking it clears the notice.
        click("backup-next-free", cx);
        assert_eq!(target(&shell, id, cx), scratch.0.join("there-2.rl"));
        assert!(!drawn("backup-exists", cx));
        assert!(!scratch.0.join("there-2.rl").exists());
    }
}

#[gpui::test]
fn a_backup_ends_with_matching_counts(cx: &mut TestAppContext) {
    let Some((scratch, store)) = copy_of("basic") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, cx);
    let id = open_operate(&shell, &store, cx);
    let to = scratch.0.join("copy.rl");
    assert!(backup_then_wait(&shell, id, &to, cx));
    cx.run_until_parked();
    let words = shell.read_with(cx, |s, _| s.backup_outcome_words(id));
    assert!(drawn("backup-matched", cx), "{words:?}");
    let report = shell.read_with(cx, |s, _| {
        s.operate
            .get(id)
            .and_then(|p| p.outcome.clone())
            .expect("an outcome")
            .1
            .expect("the copy is made")
    });
    let counts = StoreCounts {
        nodes: 50,
        relationships: 120,
    };
    assert_eq!((report.source, report.target), (counts, counts));
    assert!(to.is_file());
    // The same path is now taken by the copy: Back up is refused, and the
    // result, not the "already there" notice, says why.
    assert_eq!(
        shell.read_with(cx, |s, _| s.operate.get(id).map(|p| p.check)),
        Some(TargetCheck::Exists)
    );
    assert!(!drawn("backup-exists", cx));
    assert!(!backup_then_wait(&shell, id, &to, cx));
    // Another path brings the notice back when it is taken.
    let there = scratch.0.join("there");
    std::fs::create_dir(&there).expect("a folder");
    shell.update(cx, |s, cx| backup::set_path(s, id, &there, cx));
    cx.run_until_parked();
    assert!(drawn("backup-exists", cx));
}

/// The app holds the `.rl` file open as its snapshot while it copies it, on
/// every platform.
#[gpui::test]
fn a_bundle_the_app_has_open_still_backs_up(cx: &mut TestAppContext) {
    let Some((scratch, store)) = copy_of("basic.rl") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, cx);
    let id = open_operate(&shell, &store, cx);
    let to = scratch.0.join("copy");
    shell.update(cx, |s, cx| {
        backup::set_format(s, id, Some(SnapshotFormat::Json), cx)
    });
    assert!(backup_then_wait(&shell, id, &to, cx));
    cx.run_until_parked();
    assert!(drawn("backup-matched", cx));
    assert!(to.is_dir());
    let words = shell
        .read_with(cx, |s, _| s.backup_outcome_words(id))
        .expect("words");
    assert!(words.starts_with("counts match"), "{words}");
}

#[gpui::test]
fn the_action_shows_the_panel_with_its_path_focused(cx: &mut TestAppContext) {
    let entry = registry().get("operate.back_up").expect("registered");
    assert_eq!(entry.maps_to, MapsTo::Relate("relate clone"));
    assert!(entry.shortcuts.is_empty());
    let Some((_scratch, store)) = copy_of("basic") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, cx);
    let id = shell.update(cx, |s, cx| {
        let id = s.open_database(DatabaseRef::from_path(&store), cx);
        s.select_tab(DatabaseTab::Query, cx);
        id
    });
    settle(&shell, cx, "the open", |s, _| {
        s.workspace()
            .get(id)
            .is_some_and(|db| db.state() == &OpenState::Open)
    });
    cx.dispatch_action(super::BackUp);
    cx.run_until_parked();
    assert_eq!(
        shell.read_with(cx, |s, _| s.route().tab()),
        DatabaseTab::Operate
    );
    assert!(drawn("backup-panel", cx));
    let focused = cx.update(|window, cx| {
        shell
            .read(cx)
            .operate
            .get(id)
            .expect("a panel")
            .path
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
    });
    assert!(focused, "the path field has the focus");
}

/// Whether the Limits and durability panel of `id` has read its settings.
fn settings_read(id: DatabaseId) -> impl Fn(&Shell, &gpui::App) -> bool {
    move |s, cx| {
        s.operate
            .engine_settings
            .get(id)
            .is_some_and(|p| !p.is_loading(cx) && !p.settings.is_empty())
    }
}

fn redraw(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
}

/// Puts `text` in the panel's search field.
fn search_for(shell: &Entity<Shell>, id: DatabaseId, text: &str, cx: &mut VisualTestContext) {
    let input = shell.read_with(cx, |s, _| {
        s.operate
            .engine_settings
            .get(id)
            .expect("a panel")
            .search
            .clone()
    });
    input.update(cx, |input, cx| input.set_text(text, cx));
    redraw(shell, cx);
}

/// Issue #232: the panel lists the settings after the read, the headline
/// settings and the preview features first, with the preview mark beside the
/// ontology preview, which app sessions open with (ADR-0035).
#[gpui::test]
fn the_limits_panel_lists_the_engine_settings(cx: &mut TestAppContext) {
    let Some((_scratch, store)) = copy_of("basic") else {
        return;
    };
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let (shell, cx) = open_shell(choice, cx);
        let id = open_operate(&shell, &store, cx);
        settle(&shell, cx, "the settings read", settings_read(id));
        redraw(&shell, cx);
        assert!(drawn("limits-panel", cx));
        assert!(
            drawn("engine-settings", cx),
            "the full viewer is in the panel"
        );
        assert!(drawn("engine-setting-db.format", cx));
        assert!(drawn("engine-setting-relate.preview.ontology", cx));
        assert!(drawn("engine-setting-preview-relate.preview.ontology", cx));
        assert!(!drawn("engine-setting-preview-db.format", cx));
        for name in relatitor_core::query::show::HEADLINE_SETTINGS
            .iter()
            .map(|(n, _)| *n)
        {
            let selector: &'static str = Box::leak(format!("limits-{name}").into_boxed_str());
            assert!(drawn(selector, cx), "{name} is a headline line");
        }
        assert!(drawn("limits-preview-on", cx));
        assert!(!drawn("limits-preview-none", cx));
        assert!(!drawn("engine-settings-empty", cx));
        let (words, count) = shell.read_with(cx, |s, _| {
            let panel = s.operate.engine_settings.get(id).expect("a panel");
            (
                engine_settings::preview_words(&panel.settings),
                panel.settings.len(),
            )
        });
        assert_eq!(words, "ontology");
        assert_eq!(count, 16);
        // Showing the panel changed nothing in the store: it was only read.
        assert_eq!(
            shell.read_with(cx, |s, _| s.workspace().get(id).map(|d| d.state().clone())),
            Some(OpenState::Open)
        );
    }
}

#[gpui::test]
fn the_limits_panel_search_filters_the_settings(cx: &mut TestAppContext) {
    let Some((_scratch, store)) = copy_of("basic") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, cx);
    let id = open_operate(&shell, &store, cx);
    settle(&shell, cx, "the settings read", settings_read(id));
    search_for(&shell, id, "checkpoint", cx);
    assert!(drawn("engine-setting-db.checkpoint", cx));
    assert!(drawn("engine-setting-db.checkpoint.interval.tx", cx));
    assert!(!drawn("engine-setting-db.format", cx));
    assert!(!drawn("engine-setting-relate.preview.ontology", cx));
    // The headline lines stay: the search narrows only the full list.
    assert!(drawn("limits-db.format", cx));
    search_for(&shell, id, "PREVIEW", cx);
    assert!(drawn("engine-setting-relate.preview.ontology", cx));
    assert!(!drawn("engine-setting-db.checkpoint", cx));
    search_for(&shell, id, "-nothing-matches-", cx);
    assert!(drawn("engine-settings-empty", cx));
    search_for(&shell, id, "", cx);
    assert!(drawn("engine-setting-db.format", cx));
    assert!(!drawn("engine-settings-empty", cx));
}

/// A read that fails shows why, in the list's place, and no headline lines.
#[gpui::test]
fn a_failed_settings_read_shows_the_reason(cx: &mut TestAppContext) {
    let Some((_scratch, store)) = copy_of("basic") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, cx);
    let id = open_operate(&shell, &store, cx);
    settle(&shell, cx, "the settings read", settings_read(id));
    let limit = Duration::from_secs(30);
    let ended = shell.update(cx, |s, _| {
        let panel = s.operate.engine_settings.get_mut(id).expect("a panel");
        panel.settings.clear();
        engine_settings::take_outcome(
            panel,
            crate::query_runner::RunState::TimedOut { limit },
            None,
        )
    });
    assert!(ended);
    redraw(&shell, cx);
    assert!(drawn("engine-settings-empty", cx));
    assert!(!drawn("limits-db.format", cx));
    assert!(!drawn("limits-preview-on", cx));
    let words = cx.update(|_, cx| {
        let panel = shell
            .read(cx)
            .operate
            .engine_settings
            .get(id)
            .expect("a panel");
        assert_eq!(panel.error, Some(SessionError::TimedOut { limit }));
        let search = panel.search.clone();
        let viewer = settings_viewer::SettingsViewer {
            settings: &panel.settings,
            error: panel.error.as_ref(),
            loading: false,
            search: &search,
            needle: "",
            max_height: engine_settings::LIST_HEIGHT,
        };
        settings_viewer::placeholder(&viewer, 0).expect("words")
    });
    assert!(
        words.starts_with("The settings could not be read: "),
        "{words}"
    );
    // A state that is not an end leaves the panel as it is.
    let ended = shell.update(cx, |s, _| {
        let panel = s.operate.engine_settings.get_mut(id).expect("a panel");
        engine_settings::take_outcome(panel, crate::query_runner::RunState::Idle, None)
    });
    assert!(!ended);
}

/// A safe-mode reopen gives the session a new snapshot time. The panel
/// shows the options of the new handle and reads the settings again.
#[gpui::test]
fn a_safe_mode_reopen_reads_the_settings_again(cx: &mut TestAppContext) {
    let Some((_scratch, store)) = copy_of("basic") else {
        return;
    };
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let (shell, cx) = open_shell(choice, cx);
        check_reopened_settings(shell, &store, cx);
    }
}

fn check_reopened_settings(shell: Entity<Shell>, store: &Path, cx: &mut VisualTestContext) {
    let id = open_operate(&shell, store, cx);
    settle(&shell, cx, "the settings read", settings_read(id));
    redraw(&shell, cx);
    let check_opening = |cx: &mut VisualTestContext| {
        let limits = shell.read_with(cx, |s, _| {
            s.workspace()
                .get(id)
                .unwrap()
                .session()
                .unwrap()
                .open_limits()
                .unwrap()
        });
        for (name, value) in [
            (
                "Graph size limit",
                engine_settings::byte_limit(limits.graph_bytes.value),
            ),
            (
                "Max traversal depth",
                limits.traversal_depth.value.to_string(),
            ),
            (
                "Memory per expression value",
                engine_settings::byte_limit(limits.expression_bytes.value),
            ),
            (
                "Concurrent workspace limit",
                engine_settings::byte_limit(limits.workspace_bytes.value),
            ),
        ] {
            let selector = Box::leak(format!("opening-{name}-{value}").into_boxed_str());
            assert!(drawn(selector, cx), "{selector}");
        }
        for selector in [
            "opening-Access-Read-only · snapshot",
            "opening-Ontology preview requested-on",
            "opening-Total process memory limit-not reported",
            "limits-db.format",
        ] {
            assert!(drawn(selector, cx), "{selector}");
        }
    };
    check_opening(cx);
    assert!(drawn("opening-Safe mode-on", cx));
    assert!(!drawn("opening-Safe mode-off", cx));
    let before = shell.read_with(cx, |s, _| {
        s.operate
            .engine_settings
            .get(id)
            .and_then(|p| p.loaded_for())
    });
    assert!(before.is_some());
    search_for(&shell, id, "checkpoint", cx);
    // Forget the settings, so that seeing them again shows they were read
    // again.
    shell.update(cx, |s, _| {
        s.operate
            .engine_settings
            .get_mut(id)
            .expect("a panel")
            .settings
            .clear()
    });

    // The Query tab's safe mode pill opens the store again.
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
    redraw(&shell, cx);
    // The pill is refused while the tab runs something: wait until it is made
    // and idle (issue #419).
    settle(&shell, cx, "the query tab", |s, cx| {
        s.query.get(id).is_some_and(|t| !t.is_busy(cx))
    });
    let started = shell.update(cx, |s, cx| {
        s.set_query_safe_mode(id, false, cx);
        s.query.get(id).unwrap().reopen.read(cx).is_busy()
    });
    assert!(started, "the safe mode pill started a reopen");
    settle(&shell, cx, "the reopen", |s, cx| {
        let session = s.workspace().get(id).unwrap().session().unwrap();
        !session.safe_mode() && !s.query.get(id).unwrap().reopen.read(cx).is_busy()
    });

    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Operate, cx));
    redraw(&shell, cx);
    settle(&shell, cx, "the second read", settings_read(id));
    redraw(&shell, cx);
    check_opening(cx);
    assert!(drawn("opening-Safe mode-off", cx));
    assert!(!drawn("opening-Safe mode-on", cx));
    let (after, now, needle) = cx.update(|_, cx| {
        let s = shell.read(cx);
        let panel = s.operate.engine_settings.get(id).expect("a panel");
        (
            panel.loaded_for(),
            s.workspace()
                .get(id)
                .and_then(|d| d.session())
                .map(|session| session.snapshot_time()),
            panel.search.read(cx).text().to_owned(),
        )
    });
    assert_ne!(after, before, "read again for the new snapshot");
    assert_eq!(after, now);
    assert_eq!(needle, "checkpoint", "the search is kept across reads");

    shell.update(cx, |s, cx| s.toggle_live(cx));
    settle(&shell, cx, "the live session", |s, _| {
        s.workspace().get(id).unwrap().session().unwrap().kind()
            == relatitor_core::session::SessionKind::Live
    });
    redraw(&shell, cx);
    assert!(drawn("opening-Access-Read-only · live", cx));
    assert!(!drawn("opening-Access-Read-only · snapshot", cx));
    assert!(drawn("opening-Safe mode-off", cx));
}

#[test]
fn opening_limits_keep_exact_bytes_and_distinguish_no_cap() {
    assert_eq!(engine_settings::byte_limit(0), "none");
    assert_eq!(engine_settings::byte_limit(256 << 20), "256 MiB");
    assert_eq!(engine_settings::byte_limit(1_234_567), "1234567 B");
}

#[test]
fn the_preview_words_name_each_feature_on_or_say_none() {
    use relatitor_core::query::show::EngineSetting;
    let setting = |name: &str, preview: bool| EngineSetting {
        name: name.to_owned(),
        value: preview.to_string(),
        default_value: "false".to_owned(),
        description: String::new(),
        dynamic: false,
        preview,
    };
    assert_eq!(engine_settings::preview_words(&[]), "none");
    assert_eq!(
        engine_settings::preview_words(&[setting("relate.preview.ontology", false)]),
        "none"
    );
    assert_eq!(
        engine_settings::preview_words(&[
            setting("relate.preview.ontology", true),
            setting("relate.preview.vectors", true),
        ]),
        "ontology, vectors"
    );
}

#[test]
fn a_locked_source_is_told_in_words_with_its_path() {
    let path = PathBuf::from("held.rl");
    let words = failure_words(&CloneError::Clone(SessionError::Locked { path }));
    assert!(words.contains("held.rl"), "{words}");
    assert!(words.contains("writer"), "{words}");
    assert!(words.contains("nothing was written"), "{words}");
    let words = failure_words(&CloneError::Target(TargetCheck::Exists));
    assert!(words.contains("never overwrites"), "{words}");
}

#[test]
fn the_scroll_word_names_the_panels_top_to_bottom() {
    use super::{OPERATE_PANELS, operate_panel_index};
    assert_eq!(operate_panel_index("serve-panel"), Some(0));
    assert_eq!(operate_panel_index("backup-panel"), Some(1));
    assert_eq!(operate_panel_index("sync-panel"), Some(2));
    assert_eq!(operate_panel_index("import-panel"), Some(3));
    assert_eq!(operate_panel_index("extensions-panel"), Some(4));
    assert_eq!(operate_panel_index("limits-panel"), Some(5));
    assert_eq!(operate_panel_index("Limits-Panel"), Some(5));
    assert_eq!(operate_panel_index("nope"), None);
    assert_eq!(operate_panel_index(""), None);
    assert_eq!(OPERATE_PANELS.len(), 6);
}

/// Issue #392: the start word `scroll:` brings the Limits and durability
/// panel into a window too short to show it, and refuses a name the tab
/// does not have, listing those it has.
#[gpui::test]
fn scrolling_to_a_panel_brings_it_into_view(cx: &mut TestAppContext) {
    let Some((_scratch, store)) = copy_of("basic") else {
        return;
    };
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let (shell, cx) = open_shell(choice, cx);
        cx.simulate_resize(size(px(1600.), px(500.)));
        let id = open_operate(&shell, &store, cx);
        settle(&shell, cx, "the panels' content", move |s, _| {
            s.operate.get(id).is_some()
                && s.serve.get(id).is_some()
                && s.serve.cli != super::serve::CliState::Checking
        });
        settle(&shell, cx, "the settings read", settings_read(id));
        redraw(&shell, cx);
        let view = cx.debug_bounds("operate").expect("the tab is drawn");
        let in_view = |cx: &mut VisualTestContext| {
            let panel = cx.debug_bounds("limits-panel").expect("the panel is drawn");
            panel.top() >= view.top() && panel.top() < view.bottom()
        };
        assert!(!in_view(cx), "the panel starts below the fold");

        let refused = shell.update(cx, |s, cx| s.scroll_to_panel("nope", cx));
        let why = refused.expect_err("an unknown panel is refused");
        assert!(why.contains("no panel named nope"), "{why}");
        assert!(
            why.contains("serve-panel, backup-panel, sync-panel, import-panel, extensions-panel, limits-panel"),
            "{why}"
        );

        shell
            .update(cx, |s, cx| s.scroll_to_panel("limits-panel", cx))
            .expect("the Operate tab has the panel");
        redraw(&shell, cx);
        assert!(in_view(cx), "the panel is in view after the scroll");

        shell
            .update(cx, |s, cx| s.scroll_to_panel("serve-panel", cx))
            .expect("the Operate tab has the panel");
        redraw(&shell, cx);
        let serve = cx.debug_bounds("serve-panel").expect("the panel is drawn");
        assert!(serve.top() >= view.top(), "back at the top");
        assert!(!in_view(cx), "the Limits panel is below the fold again");

        // Another tab has no panels to scroll to.
        shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
        let why = shell
            .update(cx, |s, cx| s.scroll_to_panel("limits-panel", cx))
            .expect_err("the Query tab has no panels");
        assert!(why.contains("the Query tab has no panel"), "{why}");
    }
}

#[gpui::test]
fn import_columns_edits_both_views_and_requires_a_new_check(cx: &mut TestAppContext) {
    use super::import;
    use crate::shell::tests::press;
    use relatitor_core::{
        cli::{CliRunner, SystemCli},
        operate::import::Source,
    };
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
        assert!(!target.exists());
        shell.update(cx, |s, cx| {
            import::start(s, id, true, cx);
            assert_eq!(import::stage(s, id), "mapping");
        });
    }
}

#[gpui::test]
fn import_checks_before_writing_in_both_themes(cx: &mut TestAppContext) {
    use super::import;
    use relatitor_core::{
        cli::{CliRunner, SystemCli},
        operate::import::Source,
    };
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

#[gpui::test]
fn sync_needs_a_review_before_confirmation(cx: &mut TestAppContext) {
    use super::sync;
    use relatitor_core::cli::{CliRunner, SystemCli};
    let installed = SystemCli::find().status().is_ready();
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let Some((_tmp, store)) = copy_of("basic") else {
            return;
        };
        let (shell, cx) = open_shell(choice, cx);
        let id = open_operate(&shell, &store, cx);
        shell.update(cx, |s, cx| s.show_sync(cx));
        redraw(&shell, cx);
        assert!(drawn("sync-use-new", cx));
        assert!(!drawn("sync-confirm", cx));
        shell.update(cx, |s, cx| sync::preview_for_test(s, id, installed, cx));
        if installed {
            settle(&shell, cx, "dry run", |s, _| sync::preview_ready(s, id));
            redraw(&shell, cx);
            assert!(drawn("sync-confirm", cx));
        } else {
            redraw(&shell, cx);
            assert!(drawn("sync-preview", cx));
            assert!(!drawn("sync-confirm", cx));
        }
    }
}

#[gpui::test]
fn extension_command_is_reviewed_in_both_themes(cx: &mut TestAppContext) {
    use super::extensions;
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let Some((_tmp, path)) = copy_of("basic") else {
            return;
        };
        let (shell, cx) = open_shell(theme, cx);
        let id = open_operate(&shell, &path, cx);
        shell.update(cx, |s, cx| s.show_extensions(cx));
        settle(&shell, cx, "extension list", |s, _| {
            extensions::finished(s, id)
        });
        redraw(&shell, cx);
        assert!(drawn("extensions-panel", cx));
        assert!(!drawn("ext-confirm", cx));
        let reviewing = shell.update(cx, |s, cx| extensions::choose_for_test(s, id, cx));
        if reviewing {
            settle(&shell, cx, "extension review", |s, _| {
                extensions::finished(s, id)
            });
            redraw(&shell, cx);
            assert!(drawn("ext-confirm", cx));
            assert!(!path.with_file_name("extension.rl").exists());
        } else {
            eprintln!("No fs-to-graph installed for this run. Checked the initial view only.");
        }
    }
}

/// A section jump places the heading in the viewport, below the fixed
/// navigation and above the status bar, even after a layout change.
pub(super) fn heading_visible(selector: &'static str, cx: &mut VisualTestContext) {
    let bar = cx.debug_bounds("operate-navigation").unwrap();
    let view = cx.debug_bounds("operate").unwrap();
    let panel = cx.debug_bounds(selector).unwrap();
    assert!(bar.bottom() <= view.top() && view.bottom() <= px(800.));
    assert!(
        panel.top() >= view.top() && panel.top() + px(48.) < view.bottom(),
        "{selector}: {panel:?} outside {view:?}"
    );
}

pub(super) fn jump_to(query: &str, cx: &mut VisualTestContext) {
    use crate::shell::tests::press;
    press(crate::shell::keys("cmd-shift-o", "ctrl-shift-o"), cx);
    assert!(
        drawn("operate-section-picker", cx),
        "picker did not open for {query}"
    );
    cx.simulate_input(query);
    press("enter", cx);
    assert!(!drawn("operate-section-picker", cx));
}

#[gpui::test]
fn operate_navigation_preserves_forms_search_and_each_database_position(cx: &mut TestAppContext) {
    use crate::shell::{Side, tests::press};
    use relatitor_core::{operate::import::Source, shell::INSPECTOR};
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let Some((tmp, store)) = copy_of("basic") else {
            return;
        };
        let Some((_other, second)) = copy_of("basic.rl") else {
            return;
        };
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(choice, &mut app);
        cx.simulate_resize(size(px(1280.), px(800.)));
        let id = open_operate(&shell, &store, cx);
        settle(&shell, cx, "settings", settings_read(id));
        for tab in [
            "tab-Serve",
            "tab-Back up",
            "tab-Sync",
            "tab-Import",
            "tab-Extensions",
            "tab-Limits",
        ] {
            let bar = cx.debug_bounds("operate-navigation").unwrap();
            let bounds = cx.debug_bounds(tab).unwrap();
            assert!(
                bar.contains(&bounds.center()),
                "{tab} {bounds:?} outside {bar:?}"
            );
        }
        click("tab-Limits", cx);
        heading_visible("limits-panel", cx);
        jump_to("settings", cx);
        heading_visible("engine-settings", cx);
        let search = shell.read_with(cx, |shell, _| {
            shell
                .operate
                .engine_settings
                .get(id)
                .unwrap()
                .search
                .clone()
        });
        assert!(cx.update(|window, cx| search.focus_handle(cx).is_focused(window)));
        cx.simulate_input("snapshot");
        press(crate::shell::keys("cmd-shift-o", "ctrl-shift-o"), cx);
        press("escape", cx);
        assert!(cx.update(|window, cx| search.focus_handle(cx).is_focused(window)));
        jump_to("import", cx);
        heading_visible("import-panel", cx);

        let path = tmp.0.join("People.csv");
        std::fs::write(&path, "id,name\n1,A\n2,B\n").unwrap();
        shell.update(cx, |s, cx| {
            super::import::add_for_test(s, id, Source::inspect(&path).unwrap(), cx)
        });
        redraw(&shell, cx);
        click("import-name-1", cx);
        press(crate::shell::keys("cmd-a", "ctrl-a"), cx);
        cx.simulate_input("person");
        let header = |cx: &mut VisualTestContext| {
            shell.read_with(cx, |s, cx| super::import::header_for_test(s, id, cx))
        };
        let draft = header(cx);
        assert!(draft.contains("person"));
        click("import-type-1", cx);
        press("down down down enter", cx);
        assert!(drawn("import-error-1", cx));
        heading_visible("import-panel", cx);

        shell.update(cx, |s, cx| {
            s.set_panel_width(Side::Right, INSPECTOR.max, cx)
        });
        cx.run_until_parked();
        assert!(!drawn("tab-Serve", cx));
        heading_visible("import-panel", cx);
        jump_to("serve", cx);
        heading_visible("serve-panel", cx);
        jump_to("engine settings", cx);
        heading_visible("engine-settings", cx);
        assert!(cx.update(|window, cx| search.focus_handle(cx).is_focused(window)));
        shell.read_with(cx, |s, cx| {
            assert_eq!(s.operate.engine_settings.get(id).unwrap().search, search);
            assert_eq!(search.read(cx).text(), "snapshot");
        });
        let second_id = open_operate(&shell, &second, cx);
        heading_visible("serve-panel", cx);
        click("operate-jump", cx);
        assert!(drawn("operate-section-picker", cx));
        cx.simulate_input("convert");
        press("tab enter", cx);
        heading_visible("backup-panel", cx);

        // A manual scroll must release the heading and retain the new
        // position even after switching to another store and back.
        let before = cx.debug_bounds("backup-panel").unwrap();
        let bar = cx.debug_bounds("operate-navigation");
        cx.simulate_event(gpui::ScrollEvent {
            position: before.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-60.))),
            ..Default::default()
        });
        redraw(&shell, cx);
        let scrolled = cx.debug_bounds("backup-panel").unwrap();
        assert!(scrolled.top() < before.top());
        assert_eq!(bar, cx.debug_bounds("operate-navigation"));
        shell.update(cx, |s, cx| s.activate_database(id, cx));
        cx.run_until_parked();
        heading_visible("engine-settings", cx);
        jump_to("csv", cx);
        heading_visible("import-panel", cx);
        assert!(drawn("import-error-1", cx));
        assert!(header(cx).contains("person:int"));
        shell.update(cx, |s, cx| s.activate_database(second_id, cx));
        cx.run_until_parked();
        assert_eq!(
            cx.debug_bounds("backup-panel").unwrap().top(),
            scrolled.top()
        );
        shell.update(cx, |s, cx| s.close_database(id, cx));
        assert!(shell.read_with(cx, |s, _| !s.operate.navigation.contains_key(&id)));
    }
}
