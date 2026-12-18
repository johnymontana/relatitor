//! The Serve panel, headless (issue #332). No graph surface is made, no real
//! `relate` is started and the keychain is never reached: a fake
//! [`ServeProcess`] stands in for the supervisor, binding only 127.0.0.1 so
//! the readiness probe finds it, and secrets are kept in memory
//! ([`AppSecrets::memory`]) where a test needs them. These run on every
//! platform in CI.

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{Entity, TestAppContext, VisualTestContext, px, size};
use relatitor_core::cli::{ChildId, CliCommand, CliError, CliStatus, ExitInfo};
use relatitor_core::engine::ENGINE_VERSION;
use relatitor_core::serve::{ServeMode, ServeProcess, Surface, next_free_port};
use relatitor_core::settings::{SecretKey, ThemeChoice};
use relatitor_core::shell::{DatabaseId, DatabaseRef, DatabaseTab, Mode, OpenState, ShellLayout};

use super::{CliState, NO_SECRET_STORE, ServeStatus, StatusTone, shown_command, status_words};
use crate::services::AppSecrets;
use crate::shell::{MapsTo, Shell, SurfacePolicy, key_bindings, registry};
use crate::theme;
use crate::ui;

const PATIENCE: Duration = Duration::from_secs(60);

/// One child of the fake.
struct FakeChild {
    id: ChildId,
    args: Vec<String>,
    env_names: Vec<String>,
    running: bool,
    lines: Vec<String>,
    _listeners: Vec<TcpListener>,
}

/// A stand-in for the supervisor. It listens on 127.0.0.1 on each port it is
/// given, so the panel's readiness probe finds it, and records what it was
/// asked.
#[derive(Default)]
struct Fake {
    children: Mutex<Vec<FakeChild>>,
    next: AtomicU64,
    stopped: Mutex<Vec<ChildId>>,
    stop_alls: AtomicUsize,
    /// The commands it was given, as shown.
    shown: Mutex<Vec<String>>,
}

impl Fake {
    fn child_args(&self) -> Vec<Vec<String>> {
        self.children
            .lock()
            .unwrap()
            .iter()
            .map(|c| c.args.clone())
            .collect()
    }

    fn env_names(&self) -> Vec<Vec<String>> {
        self.children
            .lock()
            .unwrap()
            .iter()
            .map(|c| c.env_names.clone())
            .collect()
    }

    fn running(&self) -> usize {
        self.children
            .lock()
            .unwrap()
            .iter()
            .filter(|c| c.running)
            .count()
    }

    /// Ends every child on its own, after it writes `lines`.
    fn end_all(&self, lines: &[&str]) {
        for child in self.children.lock().unwrap().iter_mut() {
            child.running = false;
            child._listeners.clear();
            child.lines.extend(lines.iter().map(|l| (*l).to_owned()));
        }
    }
}

impl ServeProcess for Fake {
    fn start(&self, program: &Path, cmd: &CliCommand) -> Result<ChildId, CliError> {
        let args: Vec<String> = cmd
            .arguments()
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let listeners = args
            .windows(2)
            .filter(|w| matches!(w[0].as_str(), "--http" | "--bolt" | "--mcp"))
            .filter_map(|w| w[1].parse::<u16>().ok())
            .map(|port| TcpListener::bind(("127.0.0.1", port)).expect("a free loopback port"))
            .collect();
        let id = ChildId::from_raw(self.next.fetch_add(1, Ordering::Relaxed));
        self.shown.lock().unwrap().push(cmd.shown_as(program));
        self.children.lock().unwrap().push(FakeChild {
            id,
            env_names: cmd.child_env().set_names().map(str::to_owned).collect(),
            args,
            running: true,
            lines: vec!["auth: basic (from RELATE_AUTH)".to_owned()],
            _listeners: listeners,
        });
        Ok(id)
    }

    fn is_running(&self, id: ChildId) -> bool {
        self.children
            .lock()
            .unwrap()
            .iter()
            .any(|c| c.id == id && c.running)
    }

    fn take_output_lines(&self, id: ChildId) -> Vec<String> {
        self.children
            .lock()
            .unwrap()
            .iter_mut()
            .find(|c| c.id == id)
            .map(|c| std::mem::take(&mut c.lines))
            .unwrap_or_default()
    }

    fn stop(&self, id: ChildId, _grace: Duration) -> Option<ExitInfo> {
        let mut children = self.children.lock().unwrap();
        let at = children.iter().position(|c| c.id == id)?;
        let child = children.remove(at);
        self.stopped.lock().unwrap().push(id);
        Some(ExitInfo {
            code: Some(if child.running { 0 } else { 1 }),
            signal: None,
        })
    }

    fn stop_all(&self, _grace: Duration) {
        self.stop_alls.fetch_add(1, Ordering::Relaxed);
        self.children.lock().unwrap().clear();
    }
}

fn ready() -> CliStatus {
    CliStatus::Ready {
        program: PathBuf::from("/fake/relate"),
        version: ENGINE_VERSION.to_owned(),
    }
}

/// A shell whose Serve panels use `fake` and the CLI status `cli`, with
/// secrets in memory when `secrets` is set.
fn open_shell<'a>(
    choice: ThemeChoice,
    fake: &Arc<Fake>,
    cli: CliStatus,
    secrets: Option<AppSecrets>,
    cx: &'a mut TestAppContext,
) -> (Entity<Shell>, &'a mut VisualTestContext) {
    cx.update(|cx| {
        theme::init_for_tests(choice, cx);
        ui::init(cx);
        cx.bind_keys(key_bindings());
        if let Some(secrets) = secrets {
            cx.set_global(secrets);
        }
    });
    let process: Arc<dyn ServeProcess> = fake.clone();
    let (shell, cx) = cx.add_window_view(|window, cx| {
        let mut shell = Shell::new(
            ShellLayout::default(),
            None,
            SurfacePolicy::Never,
            window,
            cx,
        );
        shell.serve.set_process(process);
        shell.serve.cli = CliState::Known(cli);
        shell
    });
    cx.simulate_resize(size(px(1600.), px(1400.)));
    cx.run_until_parked();
    (shell, cx)
}

/// A built fixture, or None with a message; with `RELATITOR_REQUIRE_FIXTURES=1`
/// a missing one fails.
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

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn copy_of(name: &str) -> Option<(Scratch, PathBuf)> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let from = fixture(name)?;
    let dir = std::env::temp_dir().join(format!(
        "relatitor-serve-{name}-{}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    std::fs::create_dir_all(&dir).expect("a temporary folder");
    let to = dir.join(name);
    copy_store(&from, &to);
    Some((Scratch(dir), to))
}

/// A port free on loopback, in a lane of its own per test.
fn free_port(lane: u16) -> u16 {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let step = NEXT.fetch_add(1, Ordering::Relaxed) as u16;
    next_free_port(
        31_000 + (std::process::id() % 5_000) as u16 + lane * 300 + step * 3,
        &[],
    )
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

/// Advances the test clock and lets work finish until `done` holds.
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

/// Opens `path` on the Operate tab and waits for its Serve panel.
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
    settle(shell, cx, "the panel", |s, _| s.serve.get(id).is_some());
    id
}

fn status(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> ServeStatus {
    shell.read_with(cx, |s, _| s.serve.get(id).expect("a panel").status.clone())
}

fn notice(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> Option<String> {
    shell.read_with(cx, |s, _| s.serve.get(id).and_then(|p| p.notice.clone()))
}

fn running(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) {
    settle(shell, cx, "the server answering", |s, _| {
        s.serve
            .get(id)
            .is_some_and(|p| matches!(p.status, ServeStatus::Running { .. }))
    });
}

#[gpui::test]
fn the_panel_comes_first_and_shows_the_command(cx: &mut TestAppContext) {
    let Some((_scratch, store)) = copy_of("basic") else {
        return;
    };
    let fake = Arc::new(Fake::default());
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let (shell, cx) = open_shell(choice, &fake, ready(), None, cx);
        let id = open_operate(&shell, &store, cx);
        for selector in [
            "serve-panel",
            "serve-cli",
            "serve-surface-bolt",
            "serve-surface-http",
            "serve-surface-mcp",
            "serve-command",
            "serve-credential",
            "serve-start",
            "serve-stop",
            "serve-status",
        ] {
            assert!(drawn(selector, cx), "{selector}");
        }
        let serve = cx.debug_bounds("serve-panel").unwrap();
        let backup = cx.debug_bounds("backup-panel").unwrap();
        assert!(serve.origin.y < backup.origin.y, "Serve comes first");
        let (on, mode) = shell.read_with(cx, |s, _| {
            let p = s.serve.get(id).unwrap();
            (p.on, p.mode)
        });
        assert_eq!(on, [false; 3], "every surface starts off");
        assert_eq!(mode, ServeMode::ReadOnly, "read-only by default");
        // Nothing on: Start says so and starts nothing.
        click("serve-start", cx);
        assert!(notice(&shell, id, cx).unwrap().contains("at least one"));
        assert_eq!(fake.running(), 0);
    }
}

#[gpui::test]
fn with_no_secret_store_nothing_starts(cx: &mut TestAppContext) {
    let Some((_scratch, store)) = copy_of("basic") else {
        return;
    };
    let fake = Arc::new(Fake::default());
    let (shell, cx) = open_shell(ThemeChoice::Dark, &fake, ready(), None, cx);
    let id = open_operate(&shell, &store, cx);
    let port = free_port(0);
    let result = shell.update(cx, |s, cx| {
        s.set_serve_port(id, Surface::Http, port, cx);
        s.start_serving(id, ServeMode::ReadOnly, cx)
    });
    assert_eq!(result, Err(NO_SECRET_STORE.to_owned()));
    assert_eq!(notice(&shell, id, cx).as_deref(), Some(NO_SECRET_STORE));
    assert!(fake.child_args().is_empty(), "nothing was started");
}

#[gpui::test]
fn a_missing_cli_turns_start_off(cx: &mut TestAppContext) {
    let Some((_scratch, store)) = copy_of("basic") else {
        return;
    };
    let fake = Arc::new(Fake::default());
    let (shell, cx) = open_shell(
        ThemeChoice::Dark,
        &fake,
        CliStatus::Missing,
        Some(AppSecrets::memory()),
        cx,
    );
    let id = open_operate(&shell, &store, cx);
    let port = free_port(1);
    let result = shell.update(cx, |s, cx| {
        s.set_serve_port(id, Surface::Http, port, cx);
        s.start_serving(id, ServeMode::ReadOnly, cx)
    });
    assert!(result.unwrap_err().contains("not found"));
    assert!(fake.child_args().is_empty());
}

#[gpui::test]
fn another_cli_version_serves_read_only_only(cx: &mut TestAppContext) {
    let Some((_scratch, store)) = copy_of("basic") else {
        return;
    };
    let fake = Arc::new(Fake::default());
    let mismatch = CliStatus::Mismatch {
        program: PathBuf::from("/fake/relate"),
        found: "9.9.9".to_owned(),
        expected: ENGINE_VERSION,
    };
    let (shell, cx) = open_shell(
        ThemeChoice::Dark,
        &fake,
        mismatch,
        Some(AppSecrets::memory()),
        cx,
    );
    let id = open_operate(&shell, &store, cx);
    let port = free_port(2);
    let refused = shell.update(cx, |s, cx| {
        s.set_serve_port(id, Surface::Http, port, cx);
        s.start_serving(id, ServeMode::ReadWrite, cx)
    });
    let words = refused.unwrap_err();
    assert!(
        words.contains("9.9.9") && words.contains(ENGINE_VERSION),
        "{words}"
    );
    assert!(words.contains("Read-write serving is refused"), "{words}");
    let started = shell.update(cx, |s, cx| s.start_serving(id, ServeMode::ReadOnly, cx));
    assert_eq!(started, Ok(()));
    running(&shell, id, cx);
    shell.update(cx, |s, cx| s.stop_serving(id, cx));
    settle(&shell, cx, "the stop", |s, _| s.serve_settled(id));
}

#[gpui::test]
fn read_only_serving_starts_answers_and_stops(cx: &mut TestAppContext) {
    let Some((_scratch, store)) = copy_of("basic") else {
        return;
    };
    let fake = Arc::new(Fake::default());
    let secrets = AppSecrets::memory();
    let kept = secrets.secrets.clone();
    let (shell, cx) = open_shell(ThemeChoice::Dark, &fake, ready(), Some(secrets), cx);
    let id = open_operate(&shell, &store, cx);
    let port = free_port(3);
    shell.update(cx, |s, cx| s.set_serve_port(id, Surface::Http, port, cx));
    cx.run_until_parked();
    click("serve-start", cx);
    running(&shell, id, cx);
    assert!(drawn("serve-running", cx));
    assert!(drawn("serve-log", cx));
    assert!(
        drawn("serve-snippets", cx),
        "the snippets show while it serves"
    );

    // The command: --read-only, loopback, the credential in RELATE_AUTH only.
    let args = fake.child_args().remove(0);
    assert!(args.contains(&"--read-only".to_owned()), "{args:?}");
    assert!(args.windows(2).any(|w| w == ["--host", "127.0.0.1"]));
    assert!(
        args.windows(2)
            .any(|w| w[0] == "--http" && w[1] == port.to_string())
    );
    assert_eq!(fake.env_names().remove(0), ["RELATE_AUTH"]);
    let credential = kept
        .get(SecretKey::ServeCredential)
        .unwrap()
        .expect("a credential was made and kept");
    assert_eq!(credential.expose().len(), 43);
    assert!(args.iter().all(|a| !a.contains(credential.expose())));
    let shown = fake.shown.lock().unwrap().remove(0);
    assert!(
        shown.starts_with("RELATE_AUTH=<secret> /fake/relate serve"),
        "{shown}"
    );
    assert!(!shown.contains(credential.expose()));
    let panel_shown = shell.read_with(cx, |s, _| {
        s.serve
            .get(id)
            .unwrap()
            .active
            .as_ref()
            .unwrap()
            .shown
            .clone()
    });
    assert_eq!(panel_shown, shown, "the panel shows what runs");

    // The credential is masked until Show.
    let masked = shell.read_with(cx, |s, _| s.serve.get(id).unwrap().reveal);
    assert!(!masked);
    click("serve-credential-show", cx);
    assert!(shell.read_with(cx, |s, _| s.serve.get(id).unwrap().reveal));
    click("serve-credential-show", cx);
    assert!(!shell.read_with(cx, |s, _| s.serve.get(id).unwrap().reveal));

    // Read-only serving leaves the app's own mode alone.
    let mode = shell.read_with(cx, |s, _| s.workspace().get(id).unwrap().mode());
    assert_eq!(mode, Mode::ReadOnlySnapshot);
    assert!(!drawn("served-read-write", cx));

    click("serve-stop", cx);
    settle(&shell, cx, "the stop", |s, _| s.serve_settled(id));
    assert!(matches!(
        status(&shell, id, cx),
        ServeStatus::Stopped { last: Some(_) }
    ));
    assert_eq!(fake.running(), 0);
    assert_eq!(fake.stopped.lock().unwrap().len(), 1);

    // The same credential is used again on the next Start.
    shell
        .update(cx, |s, cx| s.start_serving(id, ServeMode::ReadOnly, cx))
        .unwrap();
    running(&shell, id, cx);
    let again = kept.get(SecretKey::ServeCredential).unwrap().unwrap();
    assert_eq!(again, credential);
    shell.update(cx, |s, cx| s.stop_serving(id, cx));
    settle(&shell, cx, "the stop", |s, _| s.serve_settled(id));
}

#[gpui::test]
fn read_write_asks_first_then_follows_live(cx: &mut TestAppContext) {
    let Some((_scratch, store)) = copy_of("basic") else {
        return;
    };
    let fake = Arc::new(Fake::default());
    let (shell, cx) = open_shell(
        ThemeChoice::Light,
        &fake,
        ready(),
        Some(AppSecrets::memory()),
        cx,
    );
    let id = open_operate(&shell, &store, cx);
    let port = free_port(4);
    shell.update(cx, |s, cx| {
        s.set_serve_port(id, Surface::Bolt, port, cx);
        super::set_mode(s, id, ServeMode::ReadWrite, cx);
    });
    cx.run_until_parked();
    click("serve-start", cx);
    assert!(drawn("serve-confirm", cx), "Start asks first");
    assert!(
        fake.child_args().is_empty(),
        "nothing starts before the answer"
    );
    click("serve-confirm-cancel", cx);
    assert!(!drawn("serve-confirm", cx));
    assert!(fake.child_args().is_empty());

    click("serve-start", cx);
    click("serve-confirm-start", cx);
    running(&shell, id, cx);
    let args = fake.child_args().remove(0);
    assert!(!args.contains(&"--read-only".to_owned()), "{args:?}");
    settle(&shell, cx, "following live", |s, _| {
        s.workspace()
            .get(id)
            .is_some_and(|db| db.mode() == Mode::ReadOnlyLive)
    });
    assert!(drawn("served-read-write", cx), "the header says so");
    assert!(shell.read_with(cx, |s, _| s.serve.served_read_write(id)));
    shell.update(cx, |s, cx| s.toggle_edit(cx));
    assert_eq!(
        shell.read_with(cx, |s, _| s.route().mode()),
        Mode::ReadOnlyLive
    );
    assert!(shell.read_with(cx, |s, _| {
        s.status_bar()
            .message(s.route())
            .unwrap()
            .text
            .contains("Stop read-write serving")
    }));

    click("serve-stop", cx);
    settle(&shell, cx, "the stop", |s, _| s.serve_settled(id));
    assert!(!drawn("served-read-write", cx));
    let mode = shell.read_with(cx, |s, _| s.workspace().get(id).unwrap().mode());
    assert_eq!(
        mode,
        Mode::ReadOnlyLive,
        "it keeps following live after Stop"
    );
}

#[gpui::test]
fn read_write_of_a_single_file_store_is_refused(cx: &mut TestAppContext) {
    let Some((_scratch, store)) = copy_of("basic.rl") else {
        return;
    };
    let fake = Arc::new(Fake::default());
    let (shell, cx) = open_shell(
        ThemeChoice::Dark,
        &fake,
        ready(),
        Some(AppSecrets::memory()),
        cx,
    );
    let id = open_operate(&shell, &store, cx);
    let port = free_port(5);
    let refused = shell.update(cx, |s, cx| {
        s.set_serve_port(id, Surface::Http, port, cx);
        s.start_serving(id, ServeMode::ReadWrite, cx)
    });
    assert!(refused.unwrap_err().contains("directory store"));
    assert!(drawn("serve-notice", cx));
    assert!(fake.child_args().is_empty());
}

#[gpui::test]
fn show_full_log_restores_folded_lines_and_keeps_the_credential_masked(cx: &mut TestAppContext) {
    let Some((_scratch, store)) = copy_of("basic") else {
        return;
    };
    let fake = Arc::new(Fake::default());
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let (shell, cx) = open_shell(choice, &fake, ready(), Some(AppSecrets::memory()), cx);
        let id = open_operate(&shell, &store, cx);
        shell.update(cx, |s, cx| {
            let credential = super::SecretValue::new("test-password");
            let cmd = super::command(&super::ServePlan::new(&store), &credential);
            s.serve.credential = Some(credential);
            // The supervisor redacts every line before handing it to the panel.
            s.serve.get_mut(id).unwrap().log.push_lines(vec![
                "hint: report failing or confusing commands".to_owned(),
                cmd.redact("    auth relatitor:test-password"),
            ]);
            cx.notify();
        });
        cx.run_until_parked();
        // Even an all-hint log has a way to read it.
        assert!(!drawn("serve-log", cx));
        click("serve-log-toggle", cx);
        assert!(drawn("serve-log", cx));
        shell.read_with(cx, |s, _| {
            let panel = s.serve.get(id).unwrap();
            assert!(!panel.reveal);
            assert_eq!(
                panel.log.shown_lines(),
                [
                    "hint: report failing or confusing commands",
                    "    auth <redacted>"
                ]
            );
        });
        click("serve-log-toggle", cx);
        assert!(!drawn("serve-log", cx));
    }
}

#[gpui::test]
fn a_child_that_ends_on_its_own_is_shown_failed_with_why(cx: &mut TestAppContext) {
    let Some((_scratch, store)) = copy_of("basic") else {
        return;
    };
    let fake = Arc::new(Fake::default());
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let (shell, cx) = open_shell(choice, &fake, ready(), Some(AppSecrets::memory()), cx);
        let id = open_operate(&shell, &store, cx);
        let port = free_port(6);
        shell
            .update(cx, |s, cx| {
                s.set_serve_port(id, Surface::Http, port, cx);
                s.start_serving(id, ServeMode::ReadOnly, cx)
            })
            .unwrap();
        running(&shell, id, cx);
        let mut lines = vec!["Error: Failed to open Relate: storage locked: /x/.relate.writer"];
        lines.extend(["hint: report failing or confusing commands"; super::log::SHOWN_LOG]);
        fake.end_all(&lines);
        settle(&shell, cx, "the failure", |s, _| {
            s.serve
                .get(id)
                .is_some_and(|p| matches!(p.status, ServeStatus::Failed { .. }))
        });
        let ServeStatus::Failed { why } = status(&shell, id, cx) else {
            unreachable!()
        };
        // A read-only server never tries to take the writer lease. Misleading
        // human output is still displayed, but cannot change the diagnosis.
        assert!(why.contains("exited with code 1"), "{why}");
        assert!(!why.contains("writer lease"), "{why}");
        let tail = shell.read_with(cx, |s, _| s.serve.get(id).unwrap().log.shown_lines());
        assert!(tail.iter().any(|line| line.contains("storage locked")));
        assert!(!tail.iter().any(|line| line.contains("hint:")));
        assert!(drawn("serve-failed", cx));
        assert_eq!(fake.running(), 0, "it is never restarted");
    }
}

#[gpui::test]
fn closing_the_database_and_quitting_stop_the_children(cx: &mut TestAppContext) {
    let Some((_scratch, store)) = copy_of("basic") else {
        return;
    };
    let Some((_scratch2, other)) = copy_of("typed") else {
        return;
    };
    let fake = Arc::new(Fake::default());
    let (shell, cx) = open_shell(
        ThemeChoice::Dark,
        &fake,
        ready(),
        Some(AppSecrets::memory()),
        cx,
    );
    let first = open_operate(&shell, &store, cx);
    let second = open_operate(&shell, &other, cx);
    for (id, lane) in [(first, 7), (second, 8)] {
        let port = free_port(lane);
        shell
            .update(cx, |s, cx| {
                s.set_serve_port(id, Surface::Http, port, cx);
                s.start_serving(id, ServeMode::ReadOnly, cx)
            })
            .unwrap();
        running(&shell, id, cx);
    }
    assert_eq!(fake.running(), 2);
    shell.update(cx, |s, cx| s.close_database(first, cx));
    let start = Instant::now();
    while fake.stopped.lock().unwrap().is_empty() {
        assert!(start.elapsed() < PATIENCE, "closing stops its child");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(fake.running(), 1);
    // Quitting stops every child that is left.
    cx.cx.update(|cx| cx.shutdown());
    assert_eq!(fake.stop_alls.load(Ordering::Relaxed), 1);
    assert_eq!(fake.running(), 0);
}

#[gpui::test]
fn the_action_shows_the_panel_and_starts_nothing(cx: &mut TestAppContext) {
    let entry = registry().get("operate.serve").expect("registered");
    assert_eq!(entry.maps_to, MapsTo::Relate("relate serve"));
    assert!(entry.shortcuts.is_empty());
    let Some((_scratch, store)) = copy_of("basic") else {
        return;
    };
    let fake = Arc::new(Fake::default());
    let (shell, cx) = open_shell(ThemeChoice::Dark, &fake, ready(), None, cx);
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
    cx.dispatch_action(super::super::Serve);
    cx.run_until_parked();
    assert_eq!(
        shell.read_with(cx, |s, _| s.route().tab()),
        DatabaseTab::Operate
    );
    assert!(drawn("serve-panel", cx));
    assert!(fake.child_args().is_empty());
}

#[test]
fn status_words_say_what_runs_and_when_it_does_not_answer() {
    let mut plan = relatitor_core::serve::ServePlan::new("/data/movies");
    plan.http = Some(7474);
    let now = Instant::now();
    let (_, tone, words) = status_words(&ServeStatus::Stopped { last: None }, None, now);
    assert_eq!((tone, words.as_str()), (StatusTone::Muted, "Not serving."));
    let (_, tone, words) = status_words(&ServeStatus::Running { since: now }, Some(&plan), now);
    assert_eq!(tone, StatusTone::Ok);
    assert_eq!(words, "Serving on 127.0.0.1 (HTTP 7474).");
    let (_, tone, words) = status_words(&ServeStatus::Starting { since: now }, Some(&plan), now);
    assert_eq!(tone, StatusTone::Muted);
    assert!(words.starts_with("Starting"), "{words}");
    let later = now + relatitor_core::serve::READY_TIMEOUT;
    let (_, tone, words) = status_words(&ServeStatus::Starting { since: now }, Some(&plan), later);
    assert_eq!(tone, StatusTone::Warn);
    assert!(words.contains("not answering yet"), "{words}");
    let (_, tone, _) = status_words(
        &ServeStatus::Failed {
            why: "no".to_owned(),
        },
        None,
        now,
    );
    assert_eq!(tone, StatusTone::Danger);
}

#[test]
fn the_shown_command_names_the_variable_not_a_value() {
    let mut plan = relatitor_core::serve::ServePlan::new("/data/movies");
    plan.mcp = Some(7475);
    assert_eq!(
        shown_command(&plan, None),
        "RELATE_AUTH=<secret> relate serve --database /data/movies --host 127.0.0.1 \
         --mcp 7475 --read-only"
    );
}

#[test]
fn the_shown_command_names_the_program_found() {
    let plan = relatitor_core::serve::ServePlan::new("/data/movies");
    let shown = shown_command(&plan, Some(Path::new("/opt/homebrew/bin/relate")));
    assert!(
        shown.starts_with("RELATE_AUTH=<secret> /opt/homebrew/bin/relate serve"),
        "{shown}"
    );
}

#[gpui::test]
fn edit_mode_prevents_a_second_writer_in_serve(cx: &mut TestAppContext) {
    let Some((_scratch, store)) = copy_of("basic") else {
        return;
    };
    let fake = Arc::new(Fake::default());
    let (shell, cx) = open_shell(
        ThemeChoice::Light,
        &fake,
        ready(),
        Some(AppSecrets::memory()),
        cx,
    );
    let id = open_operate(&shell, &store, cx);
    shell.update(cx, |s, cx| s.toggle_edit(cx));
    settle(&shell, cx, "editing", |s, _| {
        s.route().mode() == Mode::Editing
    });
    let reason = shell
        .update(cx, |s, cx| s.start_serving(id, ServeMode::ReadWrite, cx))
        .unwrap_err();
    assert!(reason.contains("Leave edit mode"), "{reason}");
    assert!(fake.child_args().is_empty());
}

#[gpui::test]
fn read_write_serving_cannot_bootstrap_a_note_folder(cx: &mut TestAppContext) {
    let Some((scratch, _)) = copy_of("basic") else {
        return;
    };
    let notes = scratch.0.join("notes");
    std::fs::create_dir(&notes).unwrap();
    std::fs::write(notes.join("First.md"), "# First\n").unwrap();
    let fake = Arc::new(Fake::default());
    let (shell, cx) = open_shell(
        ThemeChoice::Light,
        &fake,
        ready(),
        Some(AppSecrets::memory()),
        cx,
    );
    let id = open_operate(&shell, &notes, cx);
    let reason = shell
        .update(cx, |s, cx| s.start_serving(id, ServeMode::ReadWrite, cx))
        .unwrap_err();
    assert!(reason.contains("unbootstrapped"), "{reason}");
    assert!(fake.child_args().is_empty());
}
#[gpui::test]
fn operate_navigation_leaves_a_review_and_running_child_in_place(cx: &mut TestAppContext) {
    use super::super::tests::{heading_visible, jump_to};
    use crate::shell::Side;
    use gpui::Focusable as _;
    use relatitor_core::shell::INSPECTOR;

    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let Some((_scratch, store)) = copy_of("basic") else {
            return;
        };
        let mut app = cx.new_app();
        let fake = Arc::new(Fake::default());
        let (shell, cx) = open_shell(choice, &fake, ready(), Some(AppSecrets::memory()), &mut app);
        cx.simulate_resize(size(px(1280.), px(800.)));
        let id = open_operate(&shell, &store, cx);
        let port = free_port(9);
        let field = shell.update(cx, |s, cx| {
            s.set_serve_port(id, Surface::Bolt, port, cx);
            super::set_mode(s, id, ServeMode::ReadWrite, cx);
            s.serve.get(id).unwrap().ports[0].clone()
        });
        cx.run_until_parked();
        click("serve-start", cx);
        assert!(cx.update(|window, cx| shell.focus_handle(cx).is_focused(window)));
        heading_visible("serve-panel", cx);
        assert!(drawn("tab-Serve · Review", cx));
        jump_to("limits", cx);
        heading_visible("limits-panel", cx);
        assert!(drawn("tab-Serve · Review", cx));
        jump_to("serve", cx);
        heading_visible("serve-panel", cx);
        assert!(drawn("serve-confirm", cx) && fake.child_args().is_empty());
        click("serve-confirm-cancel", cx);
        assert!(cx.update(|window, cx| shell.focus_handle(cx).is_focused(window)));
        jump_to("serve", cx);

        shell
            .update(cx, |s, cx| s.start_serving(id, ServeMode::ReadOnly, cx))
            .unwrap();
        jump_to("import", cx);
        running(&shell, id, cx);
        heading_visible("import-panel", cx);
        assert!(drawn("tab-Serve · Running", cx));
        shell.update(cx, |s, cx| {
            s.set_panel_width(Side::Right, INSPECTOR.max, cx)
        });
        cx.run_until_parked();
        heading_visible("import-panel", cx);
        jump_to("serve", cx);
        heading_visible("serve-panel", cx);
        assert!(drawn("serve-running", cx));
        shell.read_with(cx, |s, cx| {
            assert_eq!(s.serve.get(id).unwrap().ports[0], field);
            assert_eq!(field.read(cx).text(), port.to_string());
        });
        assert_eq!(fake.running(), 1);
        assert_eq!(fake.child_args().len(), 1);
        shell.update(cx, |s, cx| s.stop_serving(id, cx));
        settle(&shell, cx, "the stop", |s, _| s.serve_settled(id));
    }
}

#[gpui::test]
fn operate_navigation_review_respects_the_field_picker_and_explicit_blur(cx: &mut TestAppContext) {
    use super::super::tests::jump_to;
    use crate::shell::{keys, tests::press};
    use gpui::Focusable as _;

    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let Some((_scratch, store)) = copy_of("basic") else {
            return;
        };
        let mut app = cx.new_app();
        let fake = Arc::new(Fake::default());
        let (shell, cx) = open_shell(choice, &fake, ready(), Some(AppSecrets::memory()), &mut app);
        cx.simulate_resize(size(px(1280.), px(800.)));
        let id = open_operate(&shell, &store, cx);
        shell.update(cx, |s, cx| {
            s.set_serve_port(id, Surface::Bolt, free_port(10), cx);
            super::set_mode(s, id, ServeMode::ReadWrite, cx);
        });
        cx.run_until_parked();
        jump_to("settings", cx);
        let search = shell.read_with(cx, |s, cx| {
            s.operate
                .engine_settings
                .get(id)
                .unwrap()
                .search
                .focus_handle(cx)
        });
        shell
            .update(cx, |s, cx| super::start(s, id, false, cx))
            .unwrap_err();
        cx.run_until_parked();
        assert!(drawn("tab-Serve · Review", cx));
        assert!(cx.update(|window, _| search.is_focused(window)));

        press(keys("cmd-shift-o", "ctrl-shift-o"), cx);
        let picker = cx.update(|window, cx| window.focused(cx).unwrap());
        assert_ne!(picker, search);
        shell.update(cx, |s, cx| super::set_mode(s, id, ServeMode::ReadOnly, cx));
        cx.run_until_parked();
        assert!(drawn("operate-section-picker", cx));
        assert!(cx.update(|window, _| picker.is_focused(window)));
        press("escape", cx);
        assert!(cx.update(|window, _| search.is_focused(window)));
        assert!(fake.child_args().is_empty());

        // No control disappeared. A deliberate blur must stay a blur.
        cx.update(|window, cx| window.blur(cx));
        cx.run_until_parked();
        assert!(cx.update(|window, cx| window.focused(cx).is_none()));
    }
}
