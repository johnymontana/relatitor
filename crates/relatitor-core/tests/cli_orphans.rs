//! A `relate` child never outlives the app, and stops cleanly where the platform
//! allows (issue #358, ADR-0046, ADR-0054).
//!
//! The child is the stub CLI (`tests/stub/relate_stub.rs`), copied into a temporary
//! folder as `relate`. To stand in for an app that crashes, the
//! `relatitor-supervisor-helper` binary starts the stub through `Supervisor::start`
//! and is then killed, so it drops nothing and runs no exit handler. These tests run
//! in CI on macOS, Windows and Linux; nothing binds a socket and no secret is passed.
//!
//! Every test holds a [`Guard`] that kills the helper and, if they are still
//! running, the stub and any watchdog it found, pass or fail, so no process
//! outlives a test.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use relatitor_core::cli::{
    CliCommand, Supervisor, SystemCli, clean_stop_available, executable_name,
};
use relatitor_core::engine::ENGINE_VERSION;

/// How long anything here may take. Generous, so a slow runner does not fail.
const DEADLINE: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(20);

/// A copy of the stub CLI in its own temporary folder.
struct Stub {
    dir: tempfile::TempDir,
    program: PathBuf,
}

impl Stub {
    fn new(mode: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join(executable_name());
        std::fs::copy(env!("CARGO_BIN_EXE_relatitor-relate-stub"), &program).unwrap();
        let config = serde_json::json!({ "version": ENGINE_VERSION, "mode": mode });
        std::fs::write(dir.path().join("stub.json"), config.to_string()).unwrap();
        Self { dir, program }
    }

    fn read(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.dir.path().join(name))
            .ok()
            .filter(|text| !text.is_empty())
    }

    /// The serving stub's process id, once it has written it.
    fn wait_for_pid(&self) -> u32 {
        let start = Instant::now();
        loop {
            if let Some(pid) = self.read("pid").and_then(|text| text.trim().parse().ok()) {
                return pid;
            }
            assert!(start.elapsed() < DEADLINE, "the stub never wrote its pid");
            std::thread::sleep(POLL);
        }
    }

    fn wait_for_heartbeat(&self) {
        let start = Instant::now();
        while self.read("heartbeat").is_none() {
            assert!(start.elapsed() < DEADLINE, "the stub never started serving");
            std::thread::sleep(POLL);
        }
    }

    /// Whether the heartbeat stops changing for 500 ms within the deadline.
    fn heartbeat_stops(&self) -> bool {
        let start = Instant::now();
        let mut last = self.read("heartbeat");
        let mut since = Instant::now();
        while start.elapsed() < DEADLINE {
            std::thread::sleep(Duration::from_millis(50));
            let now = self.read("heartbeat");
            if now != last {
                last = now;
                since = Instant::now();
            } else if since.elapsed() >= Duration::from_millis(500) {
                return true;
            }
        }
        false
    }

    /// Whether the stub ran its clean-stop handler.
    fn exited_cleanly(&self) -> bool {
        self.read("clean-exit").is_some()
    }

    fn cli(&self) -> SystemCli {
        SystemCli::at(&self.program)
    }
}

/// Kills the helper and, if they are still running, the stub and the watchdogs,
/// when dropped.
#[derive(Default)]
struct Guard {
    helper: Option<Child>,
    stub: Option<u32>,
    /// Watchdog processes found by a test (Linux), killed after the stub.
    watchdogs: Vec<u32>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        if let Some(mut helper) = self.helper.take() {
            let _ = helper.kill();
            let _ = helper.wait();
        }
        if let Some(pid) = self.stub.take()
            && running(pid)
        {
            force_kill(pid);
        }
        for pid in self.watchdogs.drain(..) {
            if running(pid) {
                force_kill(pid);
            }
        }
    }
}

/// Starts the helper with `stub` and waits until it has started the stub. Returns
/// the stub's pid; the helper and the stub are in `guard`.
fn start_helper(stub: &Stub, guard: &mut Guard) -> u32 {
    let mut command = Command::new(env!("CARGO_BIN_EXE_relatitor-supervisor-helper"));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows::Win32::System::Threading::DETACHED_PROCESS;
        // Exercise both Stop and Job Object cleanup with no parent console.
        command.creation_flags(DETACHED_PROCESS.0);
    }
    let mut helper = command
        .arg(&stub.program)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let stdout = helper.stdout.take().unwrap();
    guard.helper = Some(helper);
    let (sender, lines) = mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(stdout).read_line(&mut line);
        let _ = sender.send(line);
    });
    let line = lines
        .recv_timeout(DEADLINE)
        .expect("the helper said nothing");
    assert_eq!(line.trim(), "started", "the helper did not start the stub");
    let pid = stub.wait_for_pid();
    guard.stub = Some(pid);
    stub.wait_for_heartbeat();
    pid
}

/// Kills the helper as a crash would end it: no destructor, no exit handler.
fn kill_helper(guard: &mut Guard) {
    let helper = guard.helper.as_mut().unwrap();
    helper.kill().unwrap();
    helper.wait().unwrap();
}

/// Waits until process `pid` has ended. Returns whether it did within the deadline.
fn ends(pid: u32) -> bool {
    let start = Instant::now();
    while start.elapsed() < DEADLINE {
        if !running(pid) {
            return true;
        }
        std::thread::sleep(POLL);
    }
    false
}

/// Whether process `pid` is running. A zombie waiting to be reaped is not.
#[cfg(unix)]
fn running(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    // SAFETY: signal 0 only checks that the process exists; nothing is sent.
    let exists = unsafe { libc::kill(pid, 0) } == 0;
    if !exists {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        // The third field of /proc/<pid>/stat is the state: Z and X have ended.
        if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat"))
            && let Some(state) = stat
                .rsplit(')')
                .next()
                .and_then(|rest| rest.split_whitespace().next())
        {
            return state != "Z" && state != "X";
        }
    }
    true
}

#[cfg(unix)]
fn force_kill(pid: u32) {
    if let Ok(pid) = libc::pid_t::try_from(pid) {
        // SAFETY: plain integers; the process was just seen running.
        unsafe {
            libc::kill(pid, libc::SIGKILL);
        }
    }
}

#[cfg(windows)]
fn running(pid: u32) -> bool {
    use windows::Win32::Foundation::{CloseHandle, WAIT_TIMEOUT};
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };
    // SAFETY: the handle is used only here and closed after.
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else {
            return false;
        };
        let running = WaitForSingleObject(handle, 0) == WAIT_TIMEOUT;
        let _ = CloseHandle(handle);
        running
    }
}

#[cfg(windows)]
fn force_kill(pid: u32) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess};
    // SAFETY: the handle is used only here and closed after.
    unsafe {
        if let Ok(handle) = OpenProcess(PROCESS_TERMINATE, false, pid) {
            let _ = TerminateProcess(handle, 1);
            let _ = CloseHandle(handle);
        }
    }
}

#[test]
fn the_child_ends_when_its_parent_is_killed() {
    let stub = Stub::new("serve");
    let mut guard = Guard::default();
    let pid = start_helper(&stub, &mut guard);
    assert!(running(pid));
    assert!(!stub.heartbeat_stops_within(Duration::from_millis(300)));

    kill_helper(&mut guard);
    assert!(ends(pid), "the stub outlived the process that started it");
    assert!(stub.heartbeat_stops());
    // Unix asks first: SIGTERM by the parent-death signal (Linux) or the watchdog
    // (macOS). Windows ends the job's processes with TerminateProcess.
    #[cfg(unix)]
    assert!(
        stub.exited_cleanly(),
        "the stub was not asked to end cleanly"
    );
}

/// A child that ignores the clean stop is still forced after the app died: by the
/// watchdog's SIGKILL on macOS and Linux (after the parent-death SIGTERM, which this
/// stub ignores, on Linux), and by the Job Object on Windows.
#[test]
fn a_child_that_ignores_the_clean_stop_still_ends_with_its_parent() {
    let stub = Stub::new("serve-stubborn");
    let mut guard = Guard::default();
    let pid = start_helper(&stub, &mut guard);
    kill_helper(&mut guard);
    assert!(
        ends(pid),
        "the stubborn stub outlived the process that started it"
    );
    assert!(stub.heartbeat_stops());
    assert!(!stub.exited_cleanly());
}

/// On Windows the helper checks it has no console before and after Stop (#376).
#[test]
fn the_helper_stops_its_child_cleanly_even_when_detached_on_windows() {
    let stub = Stub::new("serve");
    let mut guard = Guard::default();
    let pid = start_helper(&stub, &mut guard);
    let helper = guard.helper.as_mut().unwrap();
    writeln!(helper.stdin.as_mut().unwrap(), "stop").unwrap();
    let start = Instant::now();
    while helper.try_wait().unwrap().is_none() {
        assert!(start.elapsed() < DEADLINE, "the helper did not finish Stop");
        std::thread::sleep(POLL);
    }
    assert!(helper.wait().unwrap().success(), "the helper failed");
    assert!(stub.exited_cleanly(), "the stub's exit handler did not run");
    assert!(!running(pid), "the helper left its child running");
}

#[test]
fn a_clean_stop_lets_the_child_run_its_exit_handler() {
    let stub = Stub::new("serve");
    let mut guard = Guard::default();
    let supervisor = Supervisor::new();
    let id = stub
        .cli()
        .start(&supervisor, &CliCommand::new().arg("serve"))
        .unwrap();
    guard.stub = Some(stub.wait_for_pid());
    stub.wait_for_heartbeat();

    let exit = supervisor
        .stop(id, Duration::from_secs(10))
        .expect("a child to stop");
    assert!(stub.heartbeat_stops());
    assert!(clean_stop_available());
    assert!(stub.exited_cleanly(), "the stub's exit handler did not run");
    assert_eq!(exit.code, Some(0), "{exit:?}");
    assert_eq!(exit.signal, None, "{exit:?}");
}

#[test]
fn a_child_that_ignores_the_clean_stop_is_forced_after_the_grace() {
    let stub = Stub::new("serve-stubborn");
    let mut guard = Guard::default();
    let supervisor = Supervisor::new();
    let id = stub
        .cli()
        .start(&supervisor, &CliCommand::new().arg("serve"))
        .unwrap();
    guard.stub = Some(stub.wait_for_pid());
    stub.wait_for_heartbeat();

    let grace = Duration::from_secs(1);
    let start = Instant::now();
    let exit = supervisor.stop(id, grace).expect("a child to stop");
    let took = start.elapsed();
    assert!(stub.heartbeat_stops());
    assert!(!stub.exited_cleanly());
    if clean_stop_available() {
        // It was asked first, and killed only once the grace had passed.
        assert!(took >= grace, "forced after {took:?}, before the grace");
    }
    #[cfg(unix)]
    assert_eq!(exit.signal, Some(libc::SIGKILL), "{exit:?}");
    // `Child::kill` is TerminateProcess with exit code 1.
    #[cfg(windows)]
    assert_eq!(exit.code, Some(1), "{exit:?}");
    #[cfg(not(any(unix, windows)))]
    let _ = exit;
}

impl Stub {
    /// Whether the heartbeat stays unchanged for `window` (it should not while
    /// serving).
    fn heartbeat_stops_within(&self, window: Duration) -> bool {
        let before = self.read("heartbeat");
        std::thread::sleep(window);
        self.read("heartbeat") == before
    }
}

/// The processes other than this test that hold a pidfd on process `pid`, read
/// from `/proc/*/fdinfo`: the watchdog that guards it (the app closes its own
/// pidfds before `start` returns).
#[cfg(target_os = "linux")]
fn pidfd_holders(pid: u32) -> Vec<u32> {
    let me = std::process::id();
    let wanted = pid.to_string();
    let mut holders = Vec::new();
    let Ok(procs) = std::fs::read_dir("/proc") else {
        return holders;
    };
    for entry in procs.flatten() {
        let Some(holder) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u32>().ok())
        else {
            continue;
        };
        if holder == me {
            continue;
        }
        let Ok(fds) = std::fs::read_dir(format!("/proc/{holder}/fd")) else {
            continue;
        };
        let holds = fds.flatten().any(|fd| {
            let is_pidfd = std::fs::read_link(fd.path())
                .is_ok_and(|target| target.to_string_lossy() == "anon_inode:[pidfd]");
            is_pidfd
                && std::fs::read_to_string(format!(
                    "/proc/{holder}/fdinfo/{}",
                    fd.file_name().to_string_lossy()
                ))
                .is_ok_and(|info| {
                    info.lines()
                        .any(|line| line.strip_prefix("Pid:").map(str::trim) == Some(&wanted))
                })
        });
        if holds {
            holders.push(holder);
        }
    }
    holders
}

/// Waits for the watchdog of stub `pid` to be seen, records it in `guard` and
/// returns it.
#[cfg(target_os = "linux")]
fn watchdogs_of(pid: u32, guard: &mut Guard) -> Vec<u32> {
    let start = Instant::now();
    loop {
        let found = pidfd_holders(pid);
        if !found.is_empty() {
            guard.watchdogs.extend(&found);
            return found;
        }
        assert!(start.elapsed() < DEADLINE, "no watchdog guards the stub");
        std::thread::sleep(POLL);
    }
}

/// Linux: the pidfd watchdog exists while its child runs, and ends with it, both
/// when the app is killed and when the supervisor stops the child.
#[cfg(target_os = "linux")]
#[test]
fn no_linux_watchdog_outlives_its_child() {
    {
        let stub = Stub::new("serve-stubborn");
        let mut guard = Guard::default();
        let pid = start_helper(&stub, &mut guard);
        let watchdogs = watchdogs_of(pid, &mut guard);
        assert!(!watchdogs.contains(&pid));
        kill_helper(&mut guard);
        assert!(ends(pid), "the stubborn stub outlived the helper");
        for watchdog in watchdogs {
            assert!(ends(watchdog), "watchdog {watchdog} outlived its child");
        }
    }
    {
        let stub = Stub::new("serve");
        let mut guard = Guard::default();
        let supervisor = Supervisor::new();
        let id = stub
            .cli()
            .start(&supervisor, &CliCommand::new().arg("serve"))
            .unwrap();
        let pid = stub.wait_for_pid();
        guard.stub = Some(pid);
        stub.wait_for_heartbeat();
        let watchdogs = watchdogs_of(pid, &mut guard);
        supervisor
            .stop(id, Duration::from_secs(10))
            .expect("a child to stop");
        assert!(ends(pid));
        for watchdog in watchdogs {
            assert!(ends(watchdog), "watchdog {watchdog} outlived its child");
        }
    }
}
