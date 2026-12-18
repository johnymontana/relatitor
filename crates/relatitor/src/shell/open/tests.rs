//! Opening databases in the shell, headless (issue #17): by path, by a drop, by
//! the open dialog and from the recents; the lock and newer-format messages; the
//! mode pill and the switch to live. No graph surface is made
//! (`SurfacePolicy::Never`), so these run on every platform in CI.
//!
//! The fixture tests use copies of `basic` from `fixtures/out` in a temporary
//! folder, so nothing in `fixtures/out` is ever opened live or recorded. A
//! missing fixture skips with a message unless `RELATITOR_REQUIRE_FIXTURES=1`.

mod commit_receipt;
mod guard_quit;
mod recovery_copy;
mod reveal_problem;
mod vault_capability;

use std::path::{Path, PathBuf};

use gpui::{
    Entity, ExternalPaths, FileDropEvent, Modifiers, TestAppContext, VisualTestContext, point, px,
    size,
};
use relatitor_core::engine::ENGINE_VERSION;
use relatitor_core::session::{SessionError, StoreForm};
use relatitor_core::settings::{SettingsStore, ThemeChoice};
use relatitor_core::shell::{DatabaseId, DatabaseRef, Mode, OpenState, Scope, ShellLayout};

use super::*;
use crate::shell::pages::mode_look;
use crate::shell::tabs::failure_view;
use crate::shell::{SurfacePolicy, key_bindings};
use crate::theme;
use crate::ui;

fn open_shell(
    choice: ThemeChoice,
    store: Option<SettingsStore>,
    cx: &mut TestAppContext,
) -> (Entity<Shell>, &mut VisualTestContext) {
    cx.update(|cx| {
        theme::init_for_tests(choice, cx);
        ui::init(cx);
        cx.bind_keys(key_bindings());
        cx.bind_keys(crate::shell::registry().bindings_for("app.quit"));
        cx.on_action(crate::window::quit);
    });
    let (shell, cx) = cx.add_window_view(|window, cx| {
        let mut shell = Shell::new(
            ShellLayout::default(),
            store,
            SurfacePolicy::Never,
            window,
            cx,
        );
        shell.load_recents(cx);
        shell
    });
    cx.simulate_resize(size(px(1280.), px(800.)));
    cx.run_until_parked();
    (shell, cx)
}

/// A new, empty temporary folder for one test.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "relatitor-open-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    std::fs::create_dir_all(&dir).expect("a temporary folder");
    dir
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

/// Copies of the `basic` fixture, as a folder and as a `.rl` file, in `dir`.
fn basic_copies(dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let (folder, file) = (fixture("basic")?, fixture("basic.rl")?);
    let (to_folder, to_file) = (dir.join("basic"), dir.join("basic.rl"));
    copy_store(&folder, &to_folder);
    copy_store(&file, &to_file);
    Some((to_folder, to_file))
}

fn state(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> Option<OpenState> {
    shell.read_with(cx, |s, _| {
        s.workspace().get(id).map(|db| db.state().clone())
    })
}

/// Runs the app until `done` holds, or fails after a few seconds.
fn wait_until(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    what: &str,
    done: impl Fn(&Shell) -> bool,
) {
    for _ in 0..250 {
        cx.run_until_parked();
        if shell.read_with(cx, |s, _| done(s)) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("{what} did not happen");
}

fn settled(shell: &Shell, ids: &[DatabaseId]) -> bool {
    ids.iter().all(|id| {
        shell
            .workspace()
            .get(*id)
            .is_some_and(|db| db.state() != &OpenState::Opening)
    })
}

fn drawn(selector: &'static str, cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn redraw(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
}

fn click(selector: &'static str, cx: &mut VisualTestContext) {
    let at = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is not drawn"))
        .center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
}

fn message(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    shell.read_with(cx, |s, _| {
        s.status_bar()
            .message(s.route())
            .map(|m| m.text.to_string())
    })
}

#[test]
fn the_rejected_message_names_what_was_turned_away() {
    assert_eq!(
        rejected_message(&[PathBuf::from("/a/photo.png")]),
        "photo.png is not a Relate store: open a folder or a .rl file"
    );
    assert_eq!(
        rejected_message(&[PathBuf::from("/a/x.txt"), PathBuf::from("y.csv")]),
        "x.txt, y.csv are not Relate stores: open a folder or a .rl file"
    );
}

#[test]
fn failures_are_told_from_the_typed_error() {
    let locked = failure_view(
        "basic.rl",
        &SessionError::Locked {
            path: "/data/basic.rl".into(),
        },
    );
    assert_eq!(
        locked.title,
        "basic.rl is locked by a writer in another process"
    );
    assert!(locked.message.contains("/data/basic.rl"), "{locked:?}");
    assert!(locked.retry);
    assert!(!locked.message.contains("live") && !locked.title.contains("live"));

    let newer = failure_view(
        "future.rl",
        &SessionError::FormatTooNew {
            store_format: 9999,
            engine_version: ENGINE_VERSION.into(),
        },
    );
    assert!(newer.message.contains("9999"), "{newer:?}");
    assert!(newer.message.contains(ENGINE_VERSION), "{newer:?}");
    assert!(!newer.retry);

    let missing = failure_view(
        "gone",
        &SessionError::NotFound {
            path: "/data/gone".into(),
        },
    );
    assert!(missing.message.contains("/data/gone"));
    assert!(!missing.retry);

    let other = failure_view(
        "x",
        &SessionError::Io {
            message: "disk".into(),
        },
    );
    assert_eq!(other.message, "disk");
    assert!(other.retry);
}

#[gpui::test]
fn nothing_open_shows_the_home_screen(cx: &mut TestAppContext) {
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let (shell, cx) = open_shell(choice, None, &mut app);
        assert!(drawn("home", cx), "{choice:?}");
        // No tab row and no mode pill with nothing open (issue #270).
        assert!(!drawn("tab-Overview", cx), "{choice:?}");
        assert!(!drawn("mode-pill", cx), "{choice:?}");
        shell.update(cx, |s, cx| s.navigate(cx, |route| route.show_fleet()));
        cx.run_until_parked();
        assert!(drawn("home", cx), "fleet home shows it too");
    }
}

#[gpui::test]
fn open_paths_opens_a_folder_and_a_file_as_snapshots(cx: &mut TestAppContext) {
    let dir = scratch("paths");
    let Some((folder, file)) = basic_copies(&dir) else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, None, cx);
    let photo = dir.join("photo.png");
    std::fs::write(&photo, b"not a store").expect("a file");
    let ids = shell.update(cx, |s, cx| {
        s.open_paths(vec![folder.clone(), photo.clone(), file.clone()], cx)
    });
    assert_eq!(ids.len(), 2, "the picture is turned away");
    assert_eq!(
        message(&shell, cx).as_deref(),
        Some("photo.png is not a Relate store: open a folder or a .rl file")
    );
    wait_until(&shell, cx, "both opened", |s| settled(s, &ids));
    for (id, form) in ids.iter().zip([StoreForm::Directory, StoreForm::Bundle]) {
        shell.read_with(cx, |s, _| {
            let db = s.workspace().get(*id).unwrap();
            assert_eq!(db.state(), &OpenState::Open);
            assert_eq!(db.mode(), Mode::ReadOnlySnapshot);
            assert_eq!(db.session().unwrap().store().form, form);
        });
    }
    // The last one opened shows, and both are recorded.
    shell.read_with(cx, |s, _| {
        assert_eq!(s.route().breadcrumb()[1], "basic.rl");
        assert_eq!(s.route().mode(), Mode::ReadOnlySnapshot);
        let mut recents = s.recents().to_vec();
        recents.sort();
        assert_eq!(recents, [folder.clone(), file.clone()]);
    });
    std::fs::remove_dir_all(&dir).ok();
}

#[gpui::test]
fn cancelled_open_paths_and_mode_switch_cannot_reopen_a_closed_database(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let dir = scratch("cancel-opening");
        let Some((folder, file)) = basic_copies(&dir) else {
            return;
        };
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(theme, None, &mut app);
        let (cancelled, live) = shell.update(cx, |s, cx| {
            let cancelled = s.open_paths(vec![file.clone()], cx)[0];
            s.close_database(cancelled, cx);
            let live = s.open_paths(vec![folder.clone()], cx)[0];
            (cancelled, live)
        });
        wait_until(&shell, cx, "directory snapshot opened", |s| {
            settled(s, &[live])
        });
        shell.update(cx, |s, cx| {
            assert!(s.follow_live(live, cx));
            s.close_database(live, cx);
        });
        wait_until(&shell, cx, "directory snapshot closed", |s| {
            s.workspace().is_empty()
        });
        redraw(&shell, cx);
        assert_eq!(state(&shell, cancelled, cx), None);
        assert_eq!(state(&shell, live, cx), None);
        assert!(!drawn("cancel-open", cx));
        shell.read_with(cx, |s, _| assert_eq!(s.recents(), &[folder]));
        std::fs::remove_dir_all(dir).ok();
    }
}

#[gpui::test]
fn a_drop_on_the_window_opens_the_store(cx: &mut TestAppContext) {
    let dir = scratch("drop");
    let Some((folder, _)) = basic_copies(&dir) else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, None, cx);
    let position = point(px(640.), px(400.));
    cx.simulate_event(FileDropEvent::Entered {
        position,
        paths: ExternalPaths(vec![folder.clone()].into()),
    });
    cx.simulate_event(FileDropEvent::Pending { position });
    cx.simulate_event(FileDropEvent::Submit { position });
    cx.run_until_parked();
    wait_until(&shell, cx, "the dropped store opened", |s| {
        s.workspace()
            .active()
            .is_some_and(|db| db.state() == &OpenState::Open)
    });
    shell.read_with(cx, |s, _| {
        assert_eq!(s.workspace().active().unwrap().database().path(), folder);
        assert_eq!(s.route().scope(), Scope::Database);
    });
    std::fs::remove_dir_all(&dir).ok();
}

#[gpui::test]
fn the_open_dialog_opens_what_is_chosen(cx: &mut TestAppContext) {
    let dir = scratch("dialog");
    let Some((_, file)) = basic_copies(&dir) else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, None, cx);
    cx.dispatch_action(OpenDatabaseDialog);
    cx.run_until_parked();
    assert!(cx.did_prompt_for_paths());
    let chosen = file.clone();
    cx.simulate_path_prompt_response(move |options| {
        assert!(options.files && options.directories && !options.multiple);
        Some(vec![chosen])
    });
    wait_until(&shell, cx, "the chosen store opened", |s| {
        s.workspace()
            .active()
            .is_some_and(|db| db.state() == &OpenState::Open)
    });
    shell.read_with(cx, |s, _| {
        assert_eq!(s.workspace().active().unwrap().database().path(), file);
    });
    std::fs::remove_dir_all(&dir).ok();
}

#[gpui::test]
fn a_locked_store_shows_the_lock_with_retry_and_no_open_live(cx: &mut TestAppContext) {
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let (shell, cx) = open_shell(choice, None, &mut app);
        let path = PathBuf::from("/data/held.rl");
        shell.update(cx, |s, _| {
            let id = s
                .route
                .workspace_mut()
                .begin_open(DatabaseRef::from_path(&path));
            let leftover = s
                .route
                .workspace_mut()
                .finish_open(id, Err(SessionError::Locked { path: path.clone() }));
            assert!(leftover.is_none());
        });
        redraw(&shell, cx);
        assert!(drawn("database-failed", cx), "{choice:?}");
        assert!(drawn("database-locked", cx), "{choice:?}");
        assert!(drawn("retry-open", cx), "{choice:?}");
        // A locked file cannot follow its writer: the mode pill is a label.
        assert!(!drawn("mode-toggle", cx), "{choice:?}");
    }
}

#[gpui::test]
fn a_newer_format_names_both_versions_and_offers_no_retry(cx: &mut TestAppContext) {
    let (shell, cx) = open_shell(ThemeChoice::Dark, None, cx);
    shell.update(cx, |s, _| {
        let id = s
            .route
            .workspace_mut()
            .begin_open(DatabaseRef::from_path("/data/future.rl"));
        let _ = s.route.workspace_mut().finish_open(
            id,
            Err(SessionError::FormatTooNew {
                store_format: 9999,
                engine_version: ENGINE_VERSION.into(),
            }),
        );
    });
    redraw(&shell, cx);
    assert!(drawn("database-failed", cx));
    assert!(!drawn("database-locked", cx));
    assert!(!drawn("retry-open", cx));
}

#[gpui::test]
fn retry_opens_the_store_once_the_lock_is_gone(cx: &mut TestAppContext) {
    let dir = scratch("retry");
    let Some((_, file)) = basic_copies(&dir) else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, None, cx);
    let id = shell.update(cx, |s, _| {
        let id = s
            .route
            .workspace_mut()
            .begin_open(DatabaseRef::from_path(&file));
        let _ = s
            .route
            .workspace_mut()
            .finish_open(id, Err(SessionError::Locked { path: file.clone() }));
        id
    });
    redraw(&shell, cx);
    click("retry-open", cx);
    wait_until(&shell, cx, "the retried store opened", |s| {
        s.workspace()
            .get(id)
            .is_some_and(|db| db.state() == &OpenState::Open)
    });
    assert_eq!(shell.read_with(cx, |s, _| s.workspace().len()), 1);
    assert!(!drawn("database-failed", cx));
    std::fs::remove_dir_all(&dir).ok();
}

#[gpui::test]
fn recents_persist_across_restarts_and_drop_missing_paths(cx: &mut TestAppContext) {
    let dir = scratch("recents");
    let Some((folder, file)) = basic_copies(&dir) else {
        return;
    };
    let settings = dir.join("settings");
    {
        let store = SettingsStore::at(&settings);
        let mut app = cx.clone();
        let (shell, cx) = open_shell(ThemeChoice::Dark, Some(store.clone()), &mut app);
        // One at a time, so the order of the recents is known.
        for path in [&file, &folder] {
            let ids = shell.update(cx, |s, cx| s.open_paths(vec![path.clone()], cx));
            wait_until(&shell, cx, "opened", |s| settled(s, &ids));
        }
        store.flush().expect("the recents are saved");
    }
    // A restart: the recents are read back, most recent first.
    let store = SettingsStore::at(&settings);
    assert_eq!(store.load_app().recents, [folder.clone(), file.clone()]);

    // The folder copy goes away: the next start drops it, and saves that.
    std::fs::remove_dir_all(&folder).expect("the copy is removed");
    let store = SettingsStore::at(&settings);
    let mut app = cx.clone();
    let (shell, cx) = open_shell(ThemeChoice::Light, Some(store.clone()), &mut app);
    shell.read_with(cx, |s, _| {
        assert_eq!(s.recents(), std::slice::from_ref(&file))
    });
    assert!(drawn("recent-0", cx));
    assert!(!drawn("recent-1", cx));
    store.flush().expect("the pruned list is saved");
    assert_eq!(
        SettingsStore::at(&settings).load_app().recents,
        std::slice::from_ref(&file)
    );

    // A click on a recent opens it.
    click("recent-0", cx);
    wait_until(&shell, cx, "the recent opened", |s| {
        s.workspace()
            .active()
            .is_some_and(|db| db.state() == &OpenState::Open)
    });
    drop(store);
    std::fs::remove_dir_all(&dir).ok();
}

#[gpui::test]
fn the_mode_pill_switches_a_folder_to_live_and_back(cx: &mut TestAppContext) {
    let dir = scratch("live");
    let Some((folder, file)) = basic_copies(&dir) else {
        return;
    };
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let (shell, cx) = open_shell(choice, None, &mut app);
        let ids = shell.update(cx, |s, cx| {
            s.open_paths(vec![file.clone(), folder.clone()], cx)
        });
        wait_until(&shell, cx, "both opened", |s| settled(s, &ids));
        redraw(&shell, cx);
        // The folder shows: its pill is a control, as a snapshot.
        assert_eq!(
            shell.read_with(cx, |s, _| s.route().mode()),
            Mode::ReadOnlySnapshot
        );
        assert!(drawn("mode-toggle", cx), "{choice:?}");
        assert_eq!(
            mode_look(Mode::ReadOnlySnapshot),
            (crate::icons::Icon::Lock, crate::ui::pill::PillTone::Neutral)
        );

        click("mode-toggle", cx);
        wait_until(&shell, cx, "live", |s| {
            s.route().mode() == Mode::ReadOnlyLive
        });
        redraw(&shell, cx);
        assert!(drawn("mode-toggle", cx), "{choice:?}");
        shell.read_with(cx, |s, _| {
            let db = s.workspace().active().unwrap();
            assert_eq!(
                db.session().unwrap().kind(),
                relatitor_core::session::SessionKind::Live
            );
        });
        assert_eq!(
            mode_look(Mode::ReadOnlyLive),
            (crate::icons::Icon::Eye, crate::ui::pill::PillTone::Accent)
        );

        // Back to a snapshot, by the action.
        cx.dispatch_action(ToggleLive);
        wait_until(&shell, cx, "snapshot", |s| {
            s.route().mode() == Mode::ReadOnlySnapshot
        });
        shell.read_with(cx, |s, _| {
            let db = s.workspace().active().unwrap();
            assert_eq!(
                db.session().unwrap().kind(),
                relatitor_core::session::SessionKind::Snapshot
            );
        });

        // The file shows: its pill is a label, and the action does nothing.
        shell.update(cx, |s, cx| s.activate_database(ids[0], cx));
        redraw(&shell, cx);
        assert!(!drawn("mode-toggle", cx), "{choice:?}");
        cx.dispatch_action(ToggleLive);
        cx.run_until_parked();
        assert_eq!(
            shell.read_with(cx, |s, _| s.route().mode()),
            Mode::ReadOnlySnapshot
        );
        let _ = state(&shell, ids[0], cx);
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// A drop on the graph web view (issue #181) comes to the shell as
/// `DroppedPaths`, not as a window drop: the same handler turns a picture away
/// with the status bar message, and opens nothing. Needs no fixture.
#[gpui::test]
fn a_picture_dropped_over_the_graph_is_turned_away(cx: &mut TestAppContext) {
    let dir = scratch("graph-drop-picture");
    let photo = dir.join("photo.png");
    std::fs::write(&photo, b"not a store").expect("a file");
    let (shell, cx) = open_shell(ThemeChoice::Dark, None, cx);
    let ids = shell.update(cx, |s, cx| {
        s.on_paths_dropped_over_graph(vec![photo.clone()], cx)
    });
    assert!(ids.is_empty(), "nothing opens");
    assert_eq!(
        message(&shell, cx).as_deref(),
        Some("photo.png is not a Relate store: open a folder or a .rl file")
    );
    shell.read_with(cx, |s, _| assert!(s.workspace().active().is_none()));
    std::fs::remove_dir_all(&dir).ok();
}

/// A folder and a `.rl` file dropped over the graph open read-only, as a drop on
/// the window does; one already open is shown again, not opened twice.
#[gpui::test]
fn stores_dropped_over_the_graph_open_and_an_open_one_is_shown(cx: &mut TestAppContext) {
    let dir = scratch("graph-drop");
    let Some((folder, file)) = basic_copies(&dir) else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, None, cx);
    let ids = shell.update(cx, |s, cx| {
        s.on_paths_dropped_over_graph(vec![folder.clone(), file.clone()], cx)
    });
    assert_eq!(ids.len(), 2);
    wait_until(&shell, cx, "both dropped stores opened", |s| {
        settled(s, &ids)
    });
    for id in &ids {
        assert_eq!(state(&shell, *id, cx), Some(OpenState::Open));
        shell.read_with(cx, |s, _| {
            assert_eq!(
                s.workspace().get(*id).unwrap().mode(),
                Mode::ReadOnlySnapshot
            );
        });
    }
    shell.read_with(cx, |s, _| {
        assert_eq!(s.workspace().active().unwrap().database().path(), file);
    });
    // The folder is open already: a second drop shows it, under the same id.
    let again = shell.update(cx, |s, cx| {
        s.on_paths_dropped_over_graph(vec![folder.clone()], cx)
    });
    assert_eq!(again, [ids[0]]);
    shell.read_with(cx, |s, _| {
        assert_eq!(s.workspace().active().unwrap().id(), ids[0]);
        assert_eq!(s.route().scope(), Scope::Database);
    });
    std::fs::remove_dir_all(&dir).ok();
}

/// Issue #282: a recent whose path exists but is not a store stays in the
/// recents, as one whose path is gone does not. Opening it shows that it is
/// not a store, with Close and no Retry, and keeps it in the list.
#[gpui::test]
fn a_recent_that_is_not_a_store_is_kept_and_says_so(cx: &mut TestAppContext) {
    let dir = scratch("not-a-store");
    let junk = dir.join("damaged.rl");
    std::fs::write(&junk, vec![0x5a_u8; 4096]).expect("a junk file");
    let gone = dir.join("gone.rl");
    let settings = dir.join("settings");
    {
        let store = SettingsStore::at(&settings);
        store.update_app(|app| {
            app.push_recent(gone.clone());
            app.push_recent(junk.clone());
        });
        store.flush().expect("the recents are saved");
    }

    let store = SettingsStore::at(&settings);
    let (shell, cx) = open_shell(ThemeChoice::Dark, Some(store.clone()), cx);
    shell.read_with(cx, |s, _| {
        assert_eq!(s.recents(), std::slice::from_ref(&junk));
    });
    assert!(drawn("recent-0", cx));

    click("recent-0", cx);
    wait_until(&shell, cx, "the recent failed to open", |s| {
        s.workspace()
            .active()
            .is_some_and(|db| db.state().is_failed())
    });
    shell.read_with(cx, |s, _| {
        let db = s.workspace().active().unwrap();
        let err = SessionError::NotAStore { path: junk.clone() };
        assert_eq!(db.state(), &OpenState::Failed(err.clone()));
        assert_eq!(
            failure_view(&db.database().name, &err).title,
            "damaged.rl is not a Relate store"
        );
        assert_eq!(
            s.recents(),
            std::slice::from_ref(&junk),
            "a failed open keeps it"
        );
    });
    redraw(&shell, cx);
    assert!(drawn("database-failed", cx));
    assert!(drawn("close-failed-database", cx));
    assert!(!drawn("retry-open", cx));

    store.flush().expect("the recents are saved");
    assert_eq!(
        SettingsStore::at(&settings).load_app().recents,
        std::slice::from_ref(&junk)
    );
    assert_eq!(std::fs::read(&junk).unwrap(), vec![0x5a_u8; 4096]);
    drop(store);
    std::fs::remove_dir_all(&dir).ok();
}

fn editing(shell: &Shell) -> bool {
    shell.workspace().active().is_some_and(|db| {
        db.mode() == Mode::Editing
            && db.session().is_some_and(|session| {
                session.kind() == relatitor_core::session::SessionKind::Writer
            })
    })
}

#[gpui::test]
fn edit_takes_the_lease_and_offers_to_release_it_only_after_inactivity(cx: &mut TestAppContext) {
    use crate::shell::edit::{IDLE, ToggleEdit};
    let dir = scratch("editing");
    let Some((folder, _)) = basic_copies(&dir) else {
        return;
    };
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let (shell, cx) = open_shell(choice, None, &mut app);
        let id = shell.update(cx, |s, cx| s.open_recent(&folder, cx));
        wait_until(&shell, cx, "open", |s| settled(s, &[id]));
        redraw(&shell, cx);
        click("edit-toggle", cx);
        wait_until(&shell, cx, "editing", editing);
        redraw(&shell, cx);
        assert!(drawn("mode-pill", cx));
        assert!(!drawn("mode-toggle", cx));
        cx.dispatch_action(ToggleLive);
        cx.run_until_parked();
        assert!(shell.read_with(cx, |s, _| editing(s)));
        assert!(matches!(
            relate::Database::open(folder.to_str().unwrap()),
            Err(relate::Error::Locked(_))
        ));

        cx.executor().advance_clock(IDLE / 2);
        cx.simulate_keystrokes("tab");
        cx.executor().advance_clock(IDLE / 2);
        cx.run_until_parked();
        assert!(!drawn("edit-idle", cx), "a key reset the idle timer");
        cx.executor().advance_clock(IDLE / 2);
        cx.run_until_parked();
        assert!(drawn("edit-idle", cx));
        click("edit-keep", cx);
        assert!(!drawn("edit-idle", cx));
        assert!(shell.read_with(cx, |s, _| editing(s)));
        cx.executor().advance_clock(IDLE);
        cx.run_until_parked();
        shell.update(cx, |s, _| {
            s.edits
                .stage_mut(id)
                .unwrap()
                .create_node(vec!["Person".into()], Default::default());
        });
        click("edit-release", cx);
        assert!(message(&shell, cx).unwrap().contains("Commit or discard"));
        shell.update(cx, |s, cx| s.close_database(id, cx));
        assert!(shell.read_with(cx, |s, _| editing(s)));
        shell.update(cx, |s, _| s.edits.stage_mut(id).unwrap().clear());
        click("edit-release", cx);
        wait_until(&shell, cx, "released", |s| settled(s, &[id]));
        assert_eq!(
            shell.read_with(cx, |s, _| s.route.mode()),
            Mode::ReadOnlySnapshot
        );
        let another = relate::Database::open(folder.to_str().unwrap()).expect("another writer");
        cx.dispatch_action(ToggleEdit);
        wait_until(&shell, cx, "reader restored", |s| settled(s, &[id]));
        assert!(
            message(&shell, cx)
                .unwrap()
                .contains("holds the writer lease")
        );
        assert_eq!(
            shell.read_with(cx, |s, _| s.route.mode()),
            Mode::ReadOnlySnapshot
        );
        drop(another);
        cx.dispatch_action(ToggleEdit);
        wait_until(&shell, cx, "editing after retry", editing);
        shell.update(cx, |s, cx| s.close_database(id, cx));
        wait_until(&shell, cx, "closed", |s| s.workspace().is_empty());
        drop(relate::Database::open(folder.to_str().unwrap()).expect("released on close"));
    }
    std::fs::remove_dir_all(dir).ok();
}

#[gpui::test]
fn edit_leases_on_a_folder_and_bundle_end_on_quit(cx: &mut TestAppContext) {
    let dir = scratch("quit-edit");
    let Some((folder, file)) = basic_copies(&dir) else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, None, cx);
    for path in [&folder, &file] {
        let id = shell.update(cx, |s, cx| s.open_recent(path, cx));
        wait_until(&shell, cx, "open", |s| settled(s, &[id]));
        shell.update(cx, |s, cx| s.toggle_edit(cx));
        wait_until(&shell, cx, "editing", editing);
    }
    for path in [&folder, &file] {
        assert!(matches!(
            relate::Database::open(path.to_str().unwrap()),
            Err(relate::Error::Locked(_))
        ));
    }
    cx.cx.update(|cx| cx.shutdown());
    for path in [&folder, &file] {
        drop(relate::Database::open(path.to_str().unwrap()).expect("released on quit"));
    }
    std::fs::remove_dir_all(dir).ok();
}

#[gpui::test]
fn required_properties_link_to_review_and_reset_the_override_when_the_stage_changes(
    cx: &mut TestAppContext,
) {
    use relatitor_core::{
        edit::{Change, ElementId, Target, Validation},
        result::{Map, Value},
        session::{Params, RunOptions},
    };
    let dir = scratch("validation");
    let Some(source) = fixture("ontology.rl") else {
        return;
    };
    let file = dir.join("edits.rl");
    copy_store(&source, &file);
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let (shell, cx) = open_shell(theme, None, &mut app);
        let id = shell.update(cx, |s, cx| s.open_recent(&file, cx));
        wait_until(&shell, cx, "open", |s| settled(s, &[id]));
        redraw(&shell, cx);
        click("edit-toggle", cx);
        wait_until(&shell, cx, "editing", editing);
        let rows = shell
            .read_with(cx, |s, _| {
                s.workspace().get(id).unwrap().session().unwrap().run(
                    "MATCH (p:Person) RETURN id(p) ORDER BY p.id LIMIT 1",
                    Params::new(),
                    RunOptions::default(),
                )
            })
            .wait()
            .unwrap();
        let Value::Integer(person) = rows.rows[0][0] else {
            panic!("person id")
        };
        let target = Target::Node(ElementId::Stored(person));
        shell.update(cx, |s, cx| {
            let stage = s.edits.stage_mut(id).unwrap();
            // Keep the offending row below the first screen of statements.
            for _ in 0..5 {
                stage.create_node(
                    vec!["City".into()],
                    Map::from([("name".into(), Value::String("Lisbon".into()))]),
                );
            }
            stage.push(Change::RemoveProperty {
                target,
                key: "name".into(),
            });
            stage.create_node(
                vec!["Person".into()],
                Map::from([("id".into(), Value::Integer(7))]),
            );
            cx.notify();
        });
        wait_until(&shell, cx, "blocked", |s| {
            s.edits.validation(id).is_some_and(Validation::blocked)
        });
        redraw(&shell, cx);
        assert!(drawn("edit-problem", cx));
        assert!(!drawn("edit-override", cx));
        // Inspecting a warning while another change blocks never offers an override.
        cx.dispatch_action(crate::shell::edit::NextEditProblem);
        cx.run_until_parked();
        assert!(drawn("edit-show-field", cx));
        assert!(!drawn("edit-override", cx));
        shell.update(cx, |s, cx| {
            s.edits.stage_mut(id).unwrap().remove(6);
            assert!(s.edits.validation(id).is_none());
            cx.notify();
        });
        wait_until(&shell, cx, "warning", |s| {
            s.edits
                .validation(id)
                .is_some_and(|v| !v.blocked() && v.problems().len() == 1)
        });
        redraw(&shell, cx);
        shell.read_with(cx, |s, _| {
            let report = s.edits.validation(id).unwrap();
            let problem = &report.problems()[0];
            assert_eq!(problem.index, 5);
            assert_eq!(problem.missing_property(), Some("name"));
        });
        let bar = cx.debug_bounds("edit-checks").unwrap();
        let link = cx.debug_bounds("edit-show-field").unwrap();
        let button = cx.debug_bounds("edit-override").unwrap();
        assert!(cx.debug_bounds("edit-problem").unwrap().right() <= link.left());
        assert!(link.right() <= button.left() && button.right() <= bar.right());
        click("edit-show-field", cx);
        let marker = cx.debug_bounds("review-missing-5").unwrap();
        let panel = cx.debug_bounds("review-panel").unwrap();
        assert!(panel.top() <= marker.top() && marker.bottom() <= panel.bottom());
        // Tab from Show in Review to the override, then activate on key-up.
        cx.simulate_keystrokes("tab enter");
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("enter").unwrap(),
        });
        cx.run_until_parked();
        assert!(shell.read_with(cx, |s, _| s.edits.approval(id).is_some()));
        shell.update(cx, |s, cx| {
            s.edits.stage_mut(id).unwrap().push(Change::RemoveProperty {
                target,
                key: "age".into(),
            });
            assert!(s.edits.approval(id).is_none());
            cx.notify();
        });
        wait_until(&shell, cx, "fresh warning", |s| {
            s.edits.validation(id).is_some()
        });
        assert!(shell.read_with(cx, |s, _| s.edits.approval(id).is_none()));
        assert!(drawn("edit-override", cx));
        shell.update(cx, |s, cx| {
            s.edits.stage_mut(id).unwrap().push(Change::SetProperty {
                target,
                key: "name".into(),
                value: Value::String("Restored".into()),
            });
            cx.notify();
        });
        wait_until(&shell, cx, "clean", |s| {
            s.edits
                .validation(id)
                .is_some_and(|v| v.problems().is_empty())
        });
        redraw(&shell, cx);
        assert!(!drawn("edit-problem", cx));
        assert!(!drawn("review-missing-5", cx));
        shell.update(cx, |s, cx| {
            s.edits.stage_mut(id).unwrap().clear();
            s.close_database(id, cx);
        });
        wait_until(&shell, cx, "closed", |s| s.workspace().is_empty());
    }
    std::fs::remove_dir_all(dir).ok();
}

fn edit_copy(shell: &Entity<Shell>, file: &Path, cx: &mut VisualTestContext) -> DatabaseId {
    let id = shell.update(cx, |s, cx| s.open_recent(file, cx));
    wait_until(shell, cx, "open", |s| settled(s, &[id]));
    shell.update(cx, |s, cx| s.toggle_edit(cx));
    wait_until(shell, cx, "editing", editing);
    id
}

fn wait_for_read(shell: &Entity<Shell>, cx: &mut VisualTestContext, done: impl Fn(&Shell) -> bool) {
    for _ in 0..250 {
        cx.executor()
            .advance_clock(crate::query_runner::POLL_INTERVAL);
        cx.run_until_parked();
        if shell.read_with(cx, |s, _| done(s)) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("read did not finish");
}

fn select_people(
    shell: &Entity<Shell>,
    id: DatabaseId,
    last: &'static str,
    count: usize,
    cx: &mut VisualTestContext,
) {
    use crate::shell::tabs::query::ResultView;
    use relatitor_core::query::RunKind;
    use relatitor_core::shell::ResultSlot;
    shell.update(cx, |s, cx| {
        s.open_in_query(
            id,
            "MATCH (p:Person) RETURN p ORDER BY p.id LIMIT 5".into(),
            Default::default(),
            cx,
        );
        s.run_query(id, RunKind::Run, cx);
    });
    wait_for_read(shell, cx, |s| {
        matches!(
            s.workspace().get(id).unwrap().result(),
            ResultSlot::Ready(_)
        )
    });
    shell.update(cx, |s, cx| s.show_result_view(id, ResultView::Table, cx));
    redraw(shell, cx);
    click("chip-0-0", cx);
    let at = cx.debug_bounds(last).expect("last selected node").center();
    cx.simulate_click(
        at,
        Modifiers {
            shift: true,
            ..Modifiers::none()
        },
    );
    cx.run_until_parked();
    assert_eq!(
        shell.read_with(cx, |s, _| s
            .workspace()
            .get(id)
            .unwrap()
            .selected_elements()
            .len()),
        count
    );
}

#[gpui::test]
fn detach_impact_before_confirmation_and_in_review(cx: &mut TestAppContext) {
    let Some(source) = fixture("ontology.rl") else {
        return;
    };
    let dir = scratch("detach");
    let path = dir.join("ontology.rl");
    copy_store(&source, &path);
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let (shell, cx) = open_shell(theme, None, &mut app);
        let id = shell.update(cx, |s, cx| s.open_recent(&path, cx));
        wait_until(&shell, cx, "open", |s| settled(s, &[id]));
        shell.update(cx, |s, cx| s.toggle_edit(cx));
        wait_until(&shell, cx, "editing", editing);
        select_people(&shell, id, "chip-3-0", 4, cx);
        let propose = |cx: &mut VisualTestContext| {
            click("bulk-open", cx);
            click("bulk-action-4", cx);
            crate::shell::tests::press("tab space", cx);
            crate::shell::tests::press("tab enter", cx);
        };
        propose(cx);
        assert!(drawn("bulk-confirm", cx));
        let unchanged = shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().revision());
        click("bulk-cancel", cx);
        assert!(!drawn("bulk-confirm", cx));
        assert_eq!(
            shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().revision()),
            unchanged
        );
        propose(cx);
        assert!(drawn("bulk-confirm", cx));
        assert!(shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().is_empty()));
        let check = |selectors: &[&'static str], cx: &mut VisualTestContext| {
            for _ in 0..250 {
                cx.run_until_parked();
                if drawn(selectors[0], cx) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            for &selector in selectors {
                let bounds = cx
                    .debug_bounds(selector)
                    .unwrap_or_else(|| panic!("missing {selector}"));
                assert!(bounds.left() >= px(0.) && bounds.right() <= px(1280.));
                assert!(bounds.top() >= px(0.) && bounds.bottom() <= px(800.));
            }
        };
        check(
            &[
                "bulk-impact-4-21",
                "bulk-impact-KNOWS-13",
                "bulk-impact-WORKS_AT-4",
                "bulk-impact-LIVES_IN-4",
            ],
            cx,
        );
        click("bulk-confirm", cx);
        assert_eq!(
            shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().len()),
            4
        );
        click("review-open", cx);
        check(
            &[
                "review-impact-4-21",
                "review-impact-KNOWS-13",
                "review-impact-WORKS_AT-4",
                "review-impact-LIVES_IN-4",
            ],
            cx,
        );
        assert!(shell.read_with(cx, |s, _| s.edits.checkpoint_for_test(id)));
        assert!(cx.debug_bounds("review-commit").unwrap().bottom() < px(800.));
        click("review-remove-0", cx);
        assert!(!drawn("review-impact-4-21", cx));
        check(&["review-impact-3-16"], cx);
        click("review-discard", cx);
        click("review-discard-confirm", cx);
        assert!(!drawn("review-impact", cx));
        shell.update(cx, |s, cx| s.close_database(id, cx));
        wait_until(&shell, cx, "closed", |s| s.workspace().is_empty());
    }
    std::fs::remove_dir_all(dir).ok();
}

#[gpui::test]
fn bulk_edits_stage_a_group_from_table_rows_or_all_explore_matches(cx: &mut TestAppContext) {
    use relatitor_core::shell::DatabaseTab;
    let dir = scratch("bulk");
    let Some((folder, _)) = basic_copies(&dir) else {
        return;
    };
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let (shell, cx) = open_shell(choice, None, &mut app);
        let id = shell.update(cx, |s, cx| s.open_recent(&folder, cx));
        wait_until(&shell, cx, "open", |s| settled(s, &[id]));
        shell.update(cx, |s, cx| s.toggle_edit(cx));
        wait_until(&shell, cx, "editing", editing);
        select_people(&shell, id, "chip-2-0", 3, cx);
        click("bulk-open", cx);
        click("bulk-name", cx);
        cx.simulate_keystrokes("r a n k");
        click("bulk-value", cx);
        cx.simulate_keystrokes("a");
        click("bulk-stage", cx);
        assert_eq!(
            shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().len()),
            3
        );
        click("bulk-remove-group", cx);
        assert!(shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().is_empty()));

        shell.update(cx, |s, cx| {
            s.select_tab(DatabaseTab::Explore, cx);
            s.route.workspace_mut().get_mut(id).unwrap().select(None);
            s.route
                .workspace_mut()
                .get_mut(id)
                .unwrap()
                .explore_mut()
                .frame
                .set_label("Person");
        });
        redraw(&shell, cx);
        click("bulk-open", cx);
        assert!(!drawn("bulk-stage", cx));
        click("bulk-scope-1", cx);
        for _ in 0..250 {
            cx.run_until_parked();
            if drawn("bulk-stage", cx) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let propose = |cx: &mut VisualTestContext| {
            click("bulk-name", cx);
            cx.simulate_keystrokes("r a n k");
            click("bulk-value", cx);
            cx.simulate_keystrokes("b");
            click("bulk-stage", cx);
        };
        propose(cx);
        assert!(drawn("bulk-confirm", cx));
        let revision = shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().revision());
        shell.update(cx, |s, cx| {
            s.route
                .workspace_mut()
                .get_mut(id)
                .unwrap()
                .explore_mut()
                .frame
                .set_label("Company");
            cx.notify();
        });
        redraw(&shell, cx);
        assert!(!drawn("bulk-confirm", cx));
        click("bulk-cancel", cx);
        assert_eq!(
            shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().revision()),
            revision
        );
        shell.update(cx, |s, cx| {
            s.route
                .workspace_mut()
                .get_mut(id)
                .unwrap()
                .explore_mut()
                .frame
                .set_label("Person");
            s.open_bulk(true, cx);
        });
        for _ in 0..250 {
            cx.run_until_parked();
            if drawn("bulk-stage", cx) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        propose(cx);
        assert!(shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().is_empty()));
        click("bulk-confirm", cx);
        assert_eq!(
            shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().len()),
            30
        );
        click("bulk-remove-group", cx);
        assert!(shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().is_empty()));
        shell.update(cx, |s, cx| s.close_database(id, cx));
        wait_until(&shell, cx, "closed", |s| s.workspace().is_empty());
    }
    std::fs::remove_dir_all(dir).ok();
}

#[gpui::test]
fn pending_counts_follow_the_graph_and_keep_the_original_rows(cx: &mut TestAppContext) {
    use crate::shell::{
        tabs::query::ResultView,
        tests::{focused_label, press},
    };
    use relatitor_core::{
        edit::{Change, ElementId, canvas::graph_id},
        graph::Point,
        query::RunKind,
        shell::{DatabaseTab, Selected, SelectedElements},
    };
    let Some(source) = fixture("ontology.rl") else {
        return;
    };
    let dir = scratch("pending-counts");
    let file = dir.join("graph.rl");
    copy_store(&source, &file);
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(theme, None, &mut app);
        cx.simulate_accessibility_activation();
        let id = edit_copy(&shell, &file, cx);
        select_people(&shell, id, "chip-1-0", 2, cx);
        let (node, edge, caption) = shell.update(cx, |s, cx| {
            s.show_result_view(id, ResultView::Graph, cx);
            let stage = s.edits.stage_mut(id).unwrap();
            let element = stage.create_node(vec!["Person".into()], Default::default());
            let edge = stage.create_relationship(
                ElementId::Stored(20),
                ElementId::Stored(21),
                "KNOWS".into(),
                Default::default(),
            );
            let ElementId::Temporary(temporary) = element else {
                unreachable!()
            };
            s.edits
                .canvas_mut(id)
                .unwrap()
                .positions
                .insert(temporary, Point { x: 10., y: 20. });
            let caption = s
                .query
                .get(id)
                .unwrap()
                .views
                .graph
                .node_caption("20")
                .unwrap()
                .to_owned();
            cx.notify();
            (graph_id(element), graph_id(edge), caption)
        });
        let selected = || {
            [
                Selected::Node(node.clone()),
                Selected::Relationship(edge.clone()),
            ]
        };
        let select = |items: &[Selected], cx: &mut VisualTestContext| {
            shell.update(cx, |s, cx| {
                s.route
                    .workspace_mut()
                    .get_mut(id)
                    .unwrap()
                    .select_many(SelectedElements::from_items(items.iter().cloned()));
                cx.notify();
            });
        };
        let check_selection = |items: &[Selected], cx: &mut VisualTestContext| {
            shell.read_with(cx, |s, _| {
                assert_eq!(
                    s.workspace().get(id).unwrap().selected_elements().items(),
                    items
                );
            });
        };
        wait_until(&shell, cx, "checked", |s| s.edits.validation(id).is_some());
        let check =
            |visible: &str, label: &str, pending: &str, rows: usize, cx: &mut VisualTestContext| {
                redraw(&shell, cx);
                let tree = cx.update(|w, _| w.debug_a11y_tree_json().unwrap());
                let original =
                    format!("Original result · {rows} rows · {rows} nodes · 0 relationships");
                for text in [visible, label, &original] {
                    assert!(tree.contains(text), "missing {text}");
                }
                assert_eq!(drawn("graph-pending-counts", cx), !pending.is_empty());
                if !pending.is_empty() {
                    assert!(
                        tree.contains(&format!("Pending · {pending}\"")),
                        "{pending}"
                    );
                    let legend = cx.debug_bounds("graph-legend").unwrap();
                    let counts = cx.debug_bounds("graph-pending-counts").unwrap();
                    assert!(legend.left() <= counts.left() && counts.right() <= legend.right());
                    assert!(counts.bottom() <= legend.bottom() && legend.right() <= px(1280.));
                }
                let status = cx.debug_bounds("query-status").unwrap();
                let summary = cx.debug_bounds("query-result-summary").unwrap();
                assert!(summary.right() <= status.right() && status.bottom() < px(800.));
            };
        let all = "6 nodes · 1 relationship in view";
        let pending = "+1 Person · +1 KNOWS";
        check(all, "Person 6", pending, 5, cx);
        let tree = cx.update(|w, _| w.debug_a11y_tree_json().unwrap());
        for label in ["Create node…", "Draw edge", "Connect nodes…"] {
            assert!(tree.contains(label), "missing canvas control {label}");
        }
        shell.update(cx, |s, cx| {
            s.change_preferences(
                id,
                |p| p.graph_style.set_colour_by("Person", Some("name".into())),
                cx,
            );
        });
        redraw(&shell, cx);
        assert!(drawn("legend-other", cx));
        shell.read_with(cx, |s, _| {
            let legend = s.query.get(id).unwrap().views.graph.legend();
            assert!(matches!(
                legend,
                relatitor_core::graph::style::Legend::Groups { other: 1, .. }
            ));
        });
        shell.update(cx, |s, cx| {
            s.change_preferences(id, |p| p.graph_style.set_colour_by("Person", None), cx);
        });
        redraw(&shell, cx);
        select(&selected(), cx);
        click("graph-search", cx);
        press("tab", cx);
        assert_eq!(focused_label(cx), "Person 6");
        press("tab enter", cx);
        assert_eq!(focused_label(cx), "Show Person in the graph");
        check(
            "0 nodes · 0 relationships in view",
            "Person 6 · hidden",
            pending,
            5,
            cx,
        );
        check_selection(&selected(), cx);
        shell.read_with(cx, |s, _| {
            assert_eq!(
                s.query.get(id).unwrap().views.graph.node_caption("20"),
                Some(caption.as_str())
            );
        });
        press("enter", cx);
        check(all, "Person 6", pending, 5, cx);
        check_selection(&selected(), cx);
        let assert_pinned = |pinned, cx: &mut VisualTestContext| {
            shell.read_with(cx, |s, _| {
                let model = s
                    .workspace()
                    .get(id)
                    .unwrap()
                    .graph(DatabaseTab::Query)
                    .unwrap();
                assert_eq!(model.node(&node).unwrap().pinned, pinned);
            });
        };
        assert_pinned(Some(Point { x: 10., y: 20. }), cx);
        palette_action("Unpin every node and lay the graph out again", cx);
        assert_pinned(None, cx);
        check_selection(&selected(), cx);
        palette_action("Undo the last staged edit", cx);
        check(
            "6 nodes · 0 relationships in view",
            "Person 6",
            "+1 Person",
            5,
            cx,
        );
        check_selection(&[Selected::Node(node.clone())], cx);
        palette_action("Redo the last staged edit", cx);
        check(all, "Person 6", pending, 5, cx);
        assert_pinned(None, cx);
        palette_action("Remove the selected elements from the view", cx);
        check(
            "5 nodes · 1 relationship in view",
            "Person 6",
            pending,
            5,
            cx,
        );
        palette_action("Show the last result again", cx);
        check(all, "Person 6", pending, 5, cx);
        shell.update(cx, |s, cx| {
            s.edits.stage_mut(id).unwrap().push(Change::DeleteNode {
                id: ElementId::Stored(24),
                detach: true,
            });
            cx.notify();
        });
        check(all, "Person 6", "+1 Person · −1 Person · +1 KNOWS", 5, cx);
        shell.update(cx, |s, cx| {
            s.open_in_query(
                id,
                "MATCH (p:Person) RETURN p ORDER BY p.id LIMIT 2".into(),
                Default::default(),
                cx,
            );
            s.run_query(id, RunKind::Run, cx);
        });
        wait_for_read(&shell, cx, |s| {
            s.query
                .get(id)
                .unwrap()
                .summary
                .is_some_and(|summary| summary.rows == 2)
        });
        check(
            "3 nodes · 1 relationship in view",
            "Person 3",
            pending,
            2,
            cx,
        );
        select(&selected(), cx);
        palette_action("Discard staged changes", cx);
        click("review-discard-confirm", cx);
        check("2 nodes · 0 relationships in view", "Person 2", "", 2, cx);
        check_selection(&[], cx);
        shell.update(cx, |s, cx| s.close_database(id, cx));
        wait_until(&shell, cx, "closed", |s| s.workspace().is_empty());
    }
    std::fs::remove_dir_all(dir).ok();
}

#[gpui::test]
fn undo_off_query_drops_the_preview_before_another_writer_lease(cx: &mut TestAppContext) {
    use relatitor_core::{edit::canvas::graph_id, graph::Selection, shell::DatabaseTab};

    let dir = scratch("review-undo");
    let Some((folder, _)) = basic_copies(&dir) else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, None, cx);
    let id = shell.update(cx, |s, cx| s.open_recent(&folder, cx));
    wait_until(&shell, cx, "open", |s| settled(s, &[id]));
    shell.update(cx, |s, cx| {
        s.select_tab(DatabaseTab::Query, cx);
        s.toggle_edit(cx);
    });
    wait_until(&shell, cx, "editing", editing);
    redraw(&shell, cx);
    let create = |label: &str, cx: &mut VisualTestContext| {
        shell.update(cx, |s, cx| {
            let node = s
                .edits
                .stage_mut(id)
                .unwrap()
                .create_node(vec![label.into()], Default::default());
            cx.notify();
            graph_id(node)
        })
    };
    let old = create("Old", cx);
    redraw(&shell, cx);
    shell.update(cx, |s, cx| {
        assert!(
            s.workspace()
                .get(id)
                .unwrap()
                .graph(DatabaseTab::Query)
                .unwrap()
                .node(&old)
                .is_some()
        );
        s.record_page_selection(id, DatabaseTab::Query, Selection::of_nodes([old]), cx);
        s.select_tab(DatabaseTab::Overview, cx);
    });
    redraw(&shell, cx);
    click("review-undo", cx);
    shell.read_with(cx, |s, _| {
        let db = s.workspace().get(id).unwrap();
        assert!(db.graph(DatabaseTab::Query).unwrap().nodes().is_empty());
        assert!(db.selected_elements().is_empty());
    });
    click("edit-toggle", cx);
    wait_until(&shell, cx, "reader", |s| settled(s, &[id]));
    click("edit-toggle", cx);
    wait_until(&shell, cx, "another writer", editing);
    let next = create("New", cx);
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
    redraw(&shell, cx);
    shell.read_with(cx, |s, _| {
        let db = s.workspace().get(id).unwrap();
        let graph = db.graph(DatabaseTab::Query).unwrap();
        assert_eq!(graph.node(&next).unwrap().labels, ["New"]);
        assert!(db.selected_elements().is_empty());
    });
    shell.update(cx, |s, _| s.edits.stage_mut(id).unwrap().clear());
    shell.update(cx, |s, cx| s.close_database(id, cx));
    wait_until(&shell, cx, "closed", |s| s.workspace().is_empty());
    std::fs::remove_dir_all(dir).ok();
}

#[gpui::test]
fn typed_diff_reviews_person_fields_and_replaces_stale_values(cx: &mut TestAppContext) {
    use crate::shell::{edit::review::Review, tests::press};
    use relatitor_core::{
        edit::{Change, ElementId, Target},
        result::Value,
    };
    let Some(source) = fixture("ontology.rl") else {
        return;
    };
    let dir = scratch("typed-diff");
    let file = dir.join("edits.rl");
    copy_store(&source, &file);
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(theme, None, &mut app);
        let id = edit_copy(&shell, &file, cx);
        let checked = |cx: &mut VisualTestContext| {
            wait_until(&shell, cx, "property values", |s| {
                s.edits.validation(id).is_some()
            });
            redraw(&shell, cx);
        };
        // Person 00 in the release capture and the synthetic ontology fixture.
        let target = Target::Node(ElementId::Stored(20));
        let age = |value| Change::SetProperty {
            target,
            key: "age".into(),
            value,
        };
        let script = shell.update(cx, |s, cx| {
            let stage = s.edits.stage_mut(id).unwrap();
            stage.push(age(Value::String("22".into())));
            cx.notify();
            stage.script()
        });
        checked(cx);
        cx.dispatch_action(Review);
        cx.run_until_parked();
        shell.read_with(cx, |s, _| {
            let diff = s.edits.validation(id).unwrap().property_diff(0).unwrap();
            assert!(diff.caption.contains("Person 00"));
            assert_eq!(
                diff.review_text(false).0,
                r#"Net · INTEGER 22 → STRING "22""#
            );
        });
        press("enter", cx);
        let list = cx.debug_bounds("review-list").unwrap();
        let values = cx.debug_bounds("review-diff-0").unwrap();
        let statement = cx.debug_bounds("review-statement-0").unwrap();
        assert!(list.top() <= values.top() && values.bottom() <= statement.top());
        assert!(values.right() <= list.right() && list.right() <= px(1280.));
        assert!(list.bottom() <= cx.debug_bounds("review-commit").unwrap().top());
        assert!(cx.debug_bounds("review-commit").unwrap().bottom() < px(800.));
        click("review-copy", cx);
        assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), script);
        shell.update(cx, |s, cx| {
            s.edits.stage_mut(id).unwrap().push_group([
                age(Value::String("long value ".repeat(200))),
                Change::RemoveProperty {
                    target,
                    key: "name".into(),
                },
            ]);
            assert!(s.edits.validation(id).is_none());
            cx.notify();
        });
        checked(cx);
        cx.dispatch_action(Review);
        cx.run_until_parked();
        press("home", cx);
        assert!(drawn("review-values-0", cx));
        press("tab tab enter", cx);
        assert!(cx.debug_bounds("review-diff-0").unwrap().bottom() > list.bottom());
        assert!(!drawn("review-statement-0", cx));
        press("pagedown", cx);
        assert!(cx.debug_bounds("review-diff-0").unwrap().top() < list.top());
        press("end enter", cx);
        assert!(drawn("review-diff-2", cx) && drawn("review-statement-2", cx));
        shell.read_with(cx, |s, _| {
            let diff = s.edits.validation(id).unwrap().property_diff(2).unwrap();
            assert_eq!(
                diff.review_text(false).0,
                r#"Net · STRING "Person 00" → absent"#
            );
        });
        click("review-undo", cx);
        checked(cx);
        assert!(drawn("review-diff-0", cx) && !drawn("review-values-0", cx));
        assert!(!drawn("review-diff-2", cx));
        click("review-discard", cx);
        click("review-discard-confirm", cx);
        assert!(!drawn("review-diff-0", cx));
        shell.update(cx, |s, cx| {
            assert!(s.edits.validation(id).is_none());
            s.close_database(id, cx);
        });
        wait_until(&shell, cx, "closed", |s| s.workspace().is_empty());
    }
    std::fs::remove_dir_all(dir).ok();
}

#[gpui::test]
fn review_list_traverses_group_resizes_and_restores_focus(cx: &mut TestAppContext) {
    use crate::shell::{edit::review::Review, tests::press};
    use relatitor_core::{
        edit::{Change, ElementId, Target},
        result::Value,
    };
    let dir = scratch("review-list");
    let Some((folder, _)) = basic_copies(&dir) else {
        return;
    };
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(theme, None, &mut app);
        let id = shell.update(cx, |s, cx| s.open_recent(&folder, cx));
        wait_until(&shell, cx, "open", |s| settled(s, &[id]));
        shell.update(cx, |s, cx| s.toggle_edit(cx));
        wait_until(&shell, cx, "editing", editing);
        let before = shell.update(cx, |s, cx| {
            let stage = s.edits.stage_mut(id).unwrap();
            stage.push_group((0..30).map(|i| Change::SetProperty {
                target: Target::Node(ElementId::Stored(i)),
                key: "score".into(),
                value: if i == 0 {
                    Value::String("very long block ".repeat(180))
                } else {
                    Value::Integer(i)
                },
            }));
            cx.notify();
            (stage.revision(), stage.group(0), stage.script())
        });
        wait_until(&shell, cx, "checked", |s| s.edits.validation(id).is_some());
        redraw(&shell, cx);
        let previous = cx.update(|w, cx| w.focused(cx).unwrap());
        cx.dispatch_action(Review);
        cx.run_until_parked();
        let compact = cx.debug_bounds("review-list").unwrap();
        assert_eq!(
            cx.debug_bounds("review-scroll").unwrap().size.height,
            compact.size.height
        );
        click("review-checkpoint", cx);
        click("review-details-0", cx);
        let long = cx.debug_bounds("review-statement-0").unwrap();
        assert!(long.bottom() > compact.bottom());
        press("pagedown", cx);
        let shifted = cx.debug_bounds("review-statement-0").unwrap();
        assert!(shifted.top() < long.top() && shifted.bottom() > compact.top());
        assert!(cx.debug_bounds("review-commit").unwrap().top() >= compact.bottom());
        press("enter", cx);
        assert!(drawn("review-current-0", cx));
        press("pagedown", cx);
        assert!(!drawn("review-description-0", cx));
        press("end", cx);
        assert!(drawn("review-current-29", cx));
        press("up enter", cx);
        assert!(drawn("review-statement-28", cx));
        click("review-resize", cx);
        let large = cx.debug_bounds("review-list").unwrap();
        assert!(large.size.height > compact.size.height);
        assert!(large.bottom() <= cx.debug_bounds("review-commit").unwrap().top());
        cx.simulate_resize(size(px(1200.), px(750.)));
        cx.run_until_parked();
        assert!(drawn("review-current-28", cx));
        assert!(drawn("review-statement-28", cx));
        click("review-resize", cx);
        press("down enter", cx);
        let last = cx.debug_bounds("review-statement-29").unwrap();
        assert!(last.bottom() <= cx.debug_bounds("review-commit").unwrap().top());
        press("pageup", cx);
        assert!(!drawn("review-current-29", cx) && !drawn("review-current-0", cx));
        press("home", cx);
        assert!(drawn("review-group-0", cx) && drawn("review-current-0", cx));
        assert!(drawn("review-remove-0", cx) && drawn("review-remove-1", cx));
        press("escape", cx);
        assert!(!drawn("review-list", cx));
        assert!(cx.update(|w, _| previous.is_focused(w)));
        shell.update(cx, |s, cx| {
            assert!(s.edits.checkpoint_for_test(id));
            let stage = s.edits.stage_mut(id).unwrap();
            assert_eq!((stage.revision(), stage.group(29), stage.script()), before);
            stage.clear();
            s.close_database(id, cx);
        });
        wait_until(&shell, cx, "closed", |s| s.workspace().is_empty());
    }
    std::fs::remove_dir_all(dir).ok();
}

#[gpui::test]
fn review_rolls_back_marks_the_failed_change_and_discards_with_confirmation(
    cx: &mut TestAppContext,
) {
    use relatitor_core::{
        edit::{Change, ElementId},
        result::{Map, Value},
        session::RunOptions,
    };
    let dir = scratch("review-failure");
    let Some((folder, _)) = basic_copies(&dir) else {
        return;
    };
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let (shell, cx) = open_shell(theme, None, &mut app);
        let id = shell.update(cx, |s, cx| s.open_recent(&folder, cx));
        wait_until(&shell, cx, "open", |s| settled(s, &[id]));
        shell.update(cx, |s, cx| s.toggle_edit(cx));
        wait_until(&shell, cx, "editing", editing);
        let read = |statement: &'static str, cx: &mut VisualTestContext| {
            shell.read_with(cx, |s, _| {
                s.workspace()
                    .get(id)
                    .unwrap()
                    .session()
                    .unwrap()
                    .run(statement, Default::default(), RunOptions::default())
                    .wait()
                    .unwrap()
                    .rows
            })
        };
        let rows = read("MATCH (n)-[]->() RETURN id(n) LIMIT 1", cx);
        let Value::Integer(n) = rows[0][0] else {
            panic!("a node with an edge")
        };
        shell.update(cx, |s, cx| {
            let stage = s.edits.stage_mut(id).unwrap();
            stage.create_node(vec!["Transient".into()], Map::new());
            stage.push(Change::DeleteNode {
                id: ElementId::Stored(n),
                detach: false,
            });
            cx.notify();
        });
        wait_until(&shell, cx, "checked", |s| s.edits.validation(id).is_some());
        redraw(&shell, cx);
        click("review-open", cx);
        assert!(shell.read_with(cx, |s, _| s.edits.checkpoint_for_test(id)));
        click("review-checkpoint", cx);
        assert!(!shell.read_with(cx, |s, _| s.edits.checkpoint_for_test(id)));
        click("review-undo", cx);
        assert_eq!(
            shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().len()),
            1
        );
        click("review-redo", cx);
        wait_until(&shell, cx, "checked again", |s| {
            s.edits.validation(id).is_some()
        });
        assert!(shell.read_with(cx, |s, _| s.edits.checkpoint_for_test(id)));
        redraw(&shell, cx);
        click("review-commit", cx);
        wait_until(&shell, cx, "failed", |s| !s.edits.busy(id));
        redraw(&shell, cx);
        assert!(drawn("review-failed-1", cx), "the failing change is marked");
        assert_eq!(
            read("MATCH (p:Transient) RETURN count(p)", cx),
            [[Value::Integer(0)]]
        );
        click("review-remove-1", cx);
        assert_eq!(
            shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().len()),
            1
        );
        click("review-discard", cx);
        click("review-keep", cx);
        assert_eq!(
            shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().len()),
            1
        );
        click("review-discard", cx);
        click("review-discard-confirm", cx);
        assert!(shell.read_with(cx, |s, _| {
            let stage = s.edits.stage(id).unwrap();
            stage.is_empty() && !stage.can_undo() && !stage.can_redo()
        }));
        shell.update(cx, |s, cx| s.close_database(id, cx));
        wait_until(&shell, cx, "closed", |s| s.workspace().is_empty());
    }
    std::fs::remove_dir_all(dir).ok();
}

/// Choose a named action through the same search field and bindings as the user.
fn palette_action(title: &str, cx: &mut VisualTestContext) {
    use crate::shell::tests::press;

    press(command!("k"), cx);
    assert!(drawn("command-palette", cx));
    cx.simulate_input(title);
    press("enter", cx);
    assert!(!drawn("command-palette", cx));
}

#[gpui::test]
fn session_notices_follow_the_vault_through_fleet_and_keyboard_switches(cx: &mut TestAppContext) {
    let Some(typed) = fixture("typed.rl") else {
        return;
    };
    let dir = scratch("session-notices");
    let vault = dir.join("notes");
    std::fs::create_dir(&vault).unwrap();
    std::fs::write(vault.join("Note.md"), "# Note").unwrap();
    let file = dir.join("typed.rl");
    copy_store(&typed, &file);
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(choice, None, &mut app);
        let notes = shell.update(cx, |s, cx| s.open_recent(&vault, cx));
        wait_until(&shell, cx, "vault opened", |s| settled(s, &[notes]));
        palette_action("Enter or leave edit mode", cx);
        assert!(drawn("vault-explanation", cx));
        crate::shell::tests::press("escape", cx);
        let warning = message(&shell, cx).expect("vault edit warning");
        assert!(warning.contains("unbootstrapped"));
        let bar = cx.debug_bounds("status-bar").unwrap();
        assert_eq!(bar.size.width, px(1280.));
        assert_eq!(bar.bottom(), px(800.));
        assert!(bar.contains(&cx.debug_bounds("status-message").unwrap().center()));

        palette_action("Show fleet home", cx);
        assert!(drawn("home", cx));
        assert!(!drawn("status-message", cx), "Fleet has no vault warning");
        let typed = shell.update(cx, |s, cx| s.open_recent(&file, cx));
        assert_eq!(
            message(&shell, cx),
            None,
            "already gone before opening finishes"
        );
        wait_until(&shell, cx, "typed opened", |s| settled(s, &[typed]));
        assert_eq!(state(&shell, typed, cx), Some(OpenState::Open));
        assert!(!drawn("status-message", cx));
        palette_action("Show the previous open database", cx);
        assert_eq!(message(&shell, cx).as_ref(), Some(&warning));
        // Leave before the next frame can draw the explanation.
        shell.update(cx, |s, cx| {
            s.toggle_edit(cx);
            s.activate_database(typed, cx);
        });
        redraw(&shell, cx);
        assert!(!drawn("vault-explanation", cx));
        assert_eq!(message(&shell, cx), None);
        palette_action("Show the previous open database", cx);
        assert_eq!(message(&shell, cx), Some(warning));
        palette_action("Show the next open database", cx);
        assert_eq!(message(&shell, cx), None);
        assert!(!drawn("status-message", cx));

        shell.update(cx, |s, cx| {
            s.open_paths(vec![dir.join("photo.png")], cx);
        });
        let global = message(&shell, cx).expect("rejected path");
        assert!(global.contains("photo.png"));
        palette_action("Enter or leave edit mode", cx);
        wait_until(&shell, cx, "typed editing", editing);
        assert_eq!(message(&shell, cx).as_ref(), Some(&global));
        palette_action("Show fleet home", cx);
        assert_eq!(message(&shell, cx), Some(global));
        shell.update(cx, |s, cx| {
            s.close_database(typed, cx);
            s.close_database(notes, cx);
        });
        wait_until(&shell, cx, "closed", |s| s.workspace().is_empty());
    }
    std::fs::remove_dir_all(dir).ok();
}

#[gpui::test]
fn session_notices_route_delayed_replies_by_id_and_operation(cx: &mut TestAppContext) {
    let Some(source) = fixture("basic.rl") else {
        return;
    };
    let dir = scratch("same-name");
    let paths = ["one", "two"].map(|name| {
        let parent = dir.join(name);
        std::fs::create_dir(&parent).unwrap();
        let path = parent.join("memory.rl");
        copy_store(&source, &path);
        path
    });
    let (shell, cx) = open_shell(ThemeChoice::Light, None, cx);
    let ids = shell.update(cx, |s, cx| s.open_paths(paths.to_vec(), cx));
    wait_until(&shell, cx, "both opened", |s| settled(s, &ids));
    let (a, b) = (ids[0], ids[1]);

    // Complete A's operation after switching to B, without racing a worker.
    let pending = shell.update(cx, |s, cx| {
        s.activate_database(a, cx);
        let pending = s.begin_notice(a, cx).unwrap();
        s.activate_database(b, cx);
        s.edit_warning(b, "Second", cx);
        s.set_notice(pending, Some(StatusMessage::warning("First")), cx);
        pending
    });
    assert_eq!(message(&shell, cx).as_deref(), Some("Second"));
    click("database-menu-trigger", cx);
    click("database-menu-row-0", cx);
    assert_eq!(message(&shell, cx).as_deref(), Some("First"));
    let retry = shell.update(cx, |s, cx| {
        let retry = s.begin_notice(a, cx).unwrap();
        s.set_notice(retry, Some(StatusMessage::warning("Retry")), cx);
        s.set_notice(pending, None, cx);
        retry
    });
    assert_eq!(message(&shell, cx).as_deref(), Some("Retry"));
    shell.update(cx, |s, cx| s.close_database(a, cx));
    wait_until(&shell, cx, "first closed", |s| {
        s.workspace().get(a).is_none()
    });
    assert_eq!(message(&shell, cx).as_deref(), Some("Second"));
    let reopened = shell.update(cx, |s, cx| s.open_recent(&paths[0], cx));
    wait_until(&shell, cx, "reopened", |s| settled(s, &[reopened]));
    assert_eq!(state(&shell, reopened, cx), Some(OpenState::Open));
    assert_ne!(a, reopened);
    shell.update(cx, |s, cx| {
        s.set_notice(retry, Some(StatusMessage::warning("Closed")), cx);
    });
    assert_eq!(message(&shell, cx), None);
    shell.update(cx, |s, cx| {
        s.close_database(reopened, cx);
        s.close_database(b, cx);
    });
    wait_until(&shell, cx, "closed", |s| s.workspace().is_empty());
    std::fs::remove_dir_all(dir).ok();
}

#[gpui::test]
fn vault_dialog_shows_full_note_text_and_explains_read_only(cx: &mut TestAppContext) {
    use relatitor_core::shell::{DatabaseTab, Selected};
    let dir = scratch("vault");
    let text = format!(
        "# Note\n\n{}End of the body.",
        "This is a full paragraph.\n\n".repeat(40)
    );
    std::fs::write(dir.join("Note.md"), &text).unwrap();
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let (shell, cx) = open_shell(choice, None, &mut app);
        cx.dispatch_action(OpenDatabaseDialog);
        cx.run_until_parked();
        let chosen = dir.clone();
        cx.simulate_path_prompt_response(move |options| {
            assert!(options.directories);
            Some(vec![chosen])
        });
        wait_until(&shell, cx, "vault opened", |s| {
            s.workspace()
                .active()
                .is_some_and(|db| db.state() == &OpenState::Open)
        });
        let id = shell.read_with(cx, |s, _| {
            let db = s.workspace().active().unwrap();
            assert!(db.session().unwrap().store().unbootstrapped_vault());
            db.id()
        });
        redraw(&shell, cx);
        assert!(!drawn("mode-toggle", cx));
        click("vault-why", cx);
        assert!(drawn("vault-explanation", cx));
        crate::shell::tests::press("escape", cx);
        let read = shell.read_with(cx, |s, _| {
            s.workspace().get(id).unwrap().session().unwrap().run(
                "MATCH (n) RETURN id(n) LIMIT 1",
                Default::default(),
                Default::default(),
            )
        });
        let result = read.wait().unwrap();
        let relatitor_core::result::Value::Integer(node) = result.rows[0][0] else {
            panic!("expected a note id");
        };
        shell.update(cx, |s, cx| {
            s.select_tab(DatabaseTab::Query, cx);
            s.select_result_element(id, Some(Selected::Node(node.to_string())), cx);
        });
        for _ in 0..250 {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(30));
            cx.run_until_parked();
            if drawn("inspector-vault-body", cx) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let body = cx
            .debug_bounds("inspector-vault-body")
            .expect("the vault body");
        assert!(body.size.height > px(400.), "the note is shown in full");
        assert!(!drawn("inspector-property-body", cx));
        shell.update(cx, |s, cx| s.close_database(id, cx));
        wait_until(&shell, cx, "closed", |s| s.workspace().is_empty());
    }
    assert_eq!(std::fs::read_to_string(dir.join("Note.md")).unwrap(), text);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    std::fs::remove_dir_all(dir).ok();
}

#[gpui::test]
fn a_locked_store_connects_remotely_without_accessing_its_file(cx: &mut TestAppContext) {
    use crate::services::AppSecrets;
    use relatitor_core::settings::SecretKey;
    use relatitor_core::shell::DatabaseTab;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let dir = scratch("remote");
    let path = dir.join("locked.rl");
    for choice in [ThemeChoice::Light, ThemeChoice::Dark] {
        let mut app = cx.clone();
        let credentials = AppSecrets::memory();
        let keys = credentials.secrets.clone();
        app.update(|cx| cx.set_global(credentials));
        let (shell, cx) = open_shell(choice, None, &mut app);
        let id = shell.update(cx, |s, cx| {
            let id = s
                .route
                .workspace_mut()
                .begin_open(DatabaseRef::from_path(&path));
            let _ = s
                .route
                .workspace_mut()
                .finish_open(id, Err(SessionError::Locked { path: path.clone() }));
            cx.notify();
            id
        });
        redraw(&shell, cx);
        shell.update(cx, |s, cx| {
            s.change_preferences(
                id,
                |prefs| {
                    prefs.ai_data.sample_values = true;
                    prefs.ai_data.result_rows = true;
                    prefs.embedding_model = Some("local model".into());
                },
                cx,
            );
        });
        click("connect-served", cx);
        assert!(drawn("remote-form", cx));
        click("remote-connect", cx);
        assert!(drawn("remote-error", cx));
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            for reply in [
                r#"{"transaction":{"id":"tx-1"}}"#,
                r#"{"data":{"fields":["ready"],"values":[[{"$type":"Integer","_value":"1"}]]}}"#,
                "{}",
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(std::time::Duration::from_secs(3)))
                    .unwrap();
                let mut bytes = [0u8; 4096];
                let n = stream.read(&mut bytes).unwrap();
                assert!(n > 0);
                write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: application/vnd.neo4j.query\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",reply.len()).unwrap();
            }
        });
        shell.update(cx, |s, cx| {
            let form = s.remote.as_ref().unwrap();
            form.port
                .update(cx, |input, cx| input.set_text(&port.to_string(), cx));
            form.credential
                .update(cx, |input, cx| input.set_text("fixture:test-only", cx));
        });
        click("remote-connect", cx);
        wait_until(&shell, cx, "remote query screen", |s| {
            s.route().mode() == Mode::Remote
        });
        server.join().unwrap();
        assert!(keys.get(SecretKey::ServedHttp(port)).unwrap().is_some());
        redraw(&shell, cx);
        assert!(drawn("remote-disconnect", cx));
        assert!(!drawn("edit-toggle", cx));
        assert!(!drawn("mode-toggle", cx));
        shell.update(cx, |s, cx| {
            assert_eq!(s.route().mode().label(), "Remote · read-only");
            assert_eq!(s.route().tab(), DatabaseTab::Query);
            let active = s.workspace().active().unwrap();
            assert_ne!(active.id(), id);
            let remote = relatitor_core::query::history::store_identity(active.database());
            let local =
                relatitor_core::query::history::store_identity(&DatabaseRef::from_path(&path));
            assert_ne!(remote.key(), local.key());
            let relatitor_core::shell::PreferencesState::Loaded(prefs) = active.preferences()
            else {
                panic!("preferences unavailable")
            };
            assert!(!prefs.ai_data.sample_values && !prefs.ai_data.result_rows);
            assert!(prefs.embedding_model.is_none());
            let id = active.id();
            s.toggle_edit(cx);
            assert!(!s.start_backup(id, &dir.join("destination"), cx));
            assert!(
                s.start_serving(id, relatitor_core::serve::ServeMode::ReadOnly, cx)
                    .is_err()
            );
            s.select_tab(DatabaseTab::Operate, cx);
        });
        redraw(&shell, cx);
        assert!(drawn("remote-operate", cx));
        click("remote-disconnect", cx);
        wait_until(&shell, cx, "disconnect", |s| s.workspace().is_empty());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    }
    std::fs::remove_dir_all(dir).ok();
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn finder_reactivates_pending_and_edited_databases_and_keeps_failures_separate(
    cx: &mut TestAppContext,
) {
    use crate::finder;
    use relatitor_core::shell::{DatabaseTab, Selected};

    let Some(source) = fixture("basic.rl") else {
        return;
    };
    let dir = scratch("finder");
    let file = dir.join("Café #1 + 50%.RL");
    let other = dir.join("literal%20.rl");
    let missing = dir.join("missing.rl");
    let folder = dir.join("folder.rl");
    copy_store(&source, &file);
    copy_store(&source, &other);
    std::fs::create_dir(&folder).unwrap();
    let url = |path: &Path| url::Url::from_file_path(path).unwrap().to_string();
    let store = SettingsStore::at(dir.join("settings"));

    // Both requests are ready on the first poll, so the repeat of file
    // arrives while its snapshot is pending. It must become active again.
    let (enqueue, requests) = finder::channel();
    enqueue(vec![url(&file)]);
    enqueue(vec![url(&missing), url(&other), url(&file), url(&folder)]);
    let (shell, cx) = open_shell(ThemeChoice::Light, Some(store.clone()), cx);
    cx.deactivate_window();
    shell.update_in(cx, |_, window, cx| finder::listen(requests, window, cx));
    wait_until(&shell, cx, "Finder opens settled", |s| {
        s.workspace().len() >= 3
            && s.workspace()
                .iter()
                .all(|db| db.state() != &OpenState::Opening)
    });
    let (id, other_id, failed) = shell.read_with(cx, |s, _| {
        let workspace = s.workspace();
        assert_eq!(workspace.len(), 3);
        let id = workspace.find(&file).unwrap();
        let other_id = workspace.find(&other).unwrap();
        let failed = workspace.find(&missing).unwrap();
        assert_eq!(workspace.active_id(), Some(id));
        for opened in [id, other_id] {
            let db = workspace.get(opened).unwrap();
            assert_eq!(db.state(), &OpenState::Open);
            assert_eq!(db.tab(), DatabaseTab::Overview);
            assert_eq!(db.mode(), Mode::ReadOnlySnapshot);
        }
        assert!(workspace.get(failed).unwrap().state().is_failed());
        (id, other_id, failed)
    });
    assert_eq!(cx.windows().len(), 1);
    cx.update(|window, cx| assert_eq!(cx.active_window(), Some(window.window_handle())));
    store.flush().unwrap();
    let recents = store.load_app().recents;
    assert_eq!(recents.len(), 2);
    assert!(recents.contains(&file) && recents.contains(&other));

    shell.update(cx, |s, cx| s.toggle_edit(cx));
    wait_until(&shell, cx, "editing", editing);
    let selected = Selected::Label("Person".into());
    let staged = shell.update(cx, |s, cx| {
        s.select_tab(DatabaseTab::Query, cx);
        s.navigate(cx, |route| route.select(Some(selected.clone())));
        let stage = s.edits.stage_mut(id).unwrap();
        stage.create_node(vec!["Person".into()], Default::default());
        let changes = stage.changes().cloned().collect::<Vec<_>>();
        s.activate_database(other_id, cx);
        changes
    });
    enqueue(vec![url(&file)]);
    wait_until(&shell, cx, "Finder reactivated the writer", |s| {
        s.workspace().active_id() == Some(id)
    });
    shell.read_with(cx, |s, _| {
        assert_eq!(s.workspace().len(), 3);
        assert!(editing(s));
        assert_eq!(s.route().tab(), DatabaseTab::Query);
        assert_eq!(s.route().selection(), Some(&selected));
        assert!(s.edits.stage(id).unwrap().changes().eq(&staged));
        assert_eq!(s.recents(), recents);
        assert!(s.workspace().get(failed).unwrap().state().is_failed());
    });
    shell.update(cx, |s, cx| {
        s.edits.stage_mut(id).unwrap().clear();
        s.close_database(id, cx);
    });
    wait_until(&shell, cx, "writer closed", |s| {
        s.workspace().get(id).is_none()
    });
    std::fs::remove_dir_all(dir).ok();
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn finder_ignores_empty_batches_and_delivery_after_window_close(cx: &mut TestAppContext) {
    use crate::finder;

    let (shell, cx) = open_shell(ThemeChoice::Dark, None, cx);
    let (enqueue, requests) = finder::channel();
    shell.update_in(cx, |_, window, cx| finder::listen(requests, window, cx));
    cx.deactivate_window();
    enqueue(vec!["file://remote/path.rl".into()]);
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(cx.active_window(), None));
    cx.update(|window, _| window.remove_window());
    enqueue(vec!["file:///tmp/ignored.rl".into()]);
    cx.run_until_parked();
    assert!(cx.windows().is_empty());
    assert!(shell.read_with(cx, |s, _| s.workspace().is_empty()));
}
