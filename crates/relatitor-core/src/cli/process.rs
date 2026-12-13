//! Spawning and stopping `relate` child processes, shared by the runner and the
//! supervisor. Every child is tied to the app's life by the guard (`super::guard`):
//! it ends when the app dies, however the app ends.

use std::io;
use std::process::{Child, Command, ExitStatus};
use std::thread;
use std::time::{Duration, Instant};

use super::guard;

/// Spawns `command`, tied to the app's life (see `super::guard`).
///
/// On Linux the spawn happens on one process-wide thread that lives as long as the
/// app, because the parent-death signal follows the thread that forked the child:
/// a child started on a short-lived thread would be signalled when that thread
/// ended.
pub(crate) fn spawn(command: Command) -> io::Result<Child> {
    #[cfg(target_os = "linux")]
    {
        spawner::spawn(command)
    }
    #[cfg(not(target_os = "linux"))]
    {
        spawn_here(command)
    }
}

/// Spawns `command` on this thread. A program that is still open for writing
/// elsewhere (Linux: `ETXTBSY`, as while a `relate` upgrade writes it, or a copy
/// another thread's fork briefly holds) is tried again a few times before the error
/// is returned.
fn spawn_here(mut command: Command) -> io::Result<Child> {
    guard::prepare(&mut command);
    unblock_signals(&mut command);
    let mut tries = 0;
    loop {
        match command.spawn() {
            Err(err) if err.kind() == io::ErrorKind::ExecutableFileBusy && tries < 20 => {
                tries += 1;
                thread::sleep(Duration::from_millis(50));
            }
            Err(err) => return Err(err),
            Ok(child) => {
                guard::after_spawn(&child);
                return Ok(child);
            }
        }
    }
}

/// Clears the child's signal mask before it runs. A child inherits the mask of
/// the thread that forks it, and the app may start children from threads that
/// block signals (the macOS dispatch queues behind GPUI's background executor
/// do): such a child would never see the SIGTERM of a clean stop and would only
/// end by the kill after the grace period (found with `relate serve`, issue #332).
#[cfg(unix)]
fn unblock_signals(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: only async-signal-safe calls between fork and exec.
    unsafe {
        command.pre_exec(|| {
            let mut empty: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut empty);
            if libc::pthread_sigmask(libc::SIG_SETMASK, &empty, std::ptr::null_mut()) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

#[cfg(not(unix))]
fn unblock_signals(_command: &mut Command) {}

#[cfg(target_os = "linux")]
mod spawner {
    use std::io;
    use std::process::{Child, Command};
    use std::sync::OnceLock;
    use std::sync::mpsc::{Sender, channel};
    use std::thread;

    type Request = (Command, Sender<io::Result<Child>>);

    /// Spawns `command` on the spawner thread, or on this thread if the spawner
    /// could not be started.
    pub(super) fn spawn(command: Command) -> io::Result<Child> {
        static SPAWNER: OnceLock<Option<Sender<Request>>> = OnceLock::new();
        let spawner = SPAWNER.get_or_init(|| {
            let (requests, incoming) = channel::<Request>();
            thread::Builder::new()
                .name("relate-cli-spawner".to_owned())
                .spawn(move || {
                    for (command, reply) in incoming {
                        let _ = reply.send(super::spawn_here(command));
                    }
                })
                .map_err(|err| log::warn!("relate CLI: no spawner thread: {err}"))
                .ok()
                .map(|_| requests)
        });
        let Some(spawner) = spawner else {
            return super::spawn_here(command);
        };
        let (reply, result) = channel();
        if let Err(returned) = spawner.send((command, reply)) {
            return super::spawn_here(returned.0.0);
        }
        result
            .recv()
            .unwrap_or_else(|_| Err(io::Error::other("the spawner thread ended")))
    }
}

/// How often a waiting loop looks at its children.
pub(crate) const POLL: Duration = Duration::from_millis(20);

/// Stops every child in `children` and reaps it. Each that is still running is
/// asked to end cleanly and given up to `grace` in all; any still running then is
/// killed. Returns each child's exit status, in order, when it could be read.
///
/// The clean stop is SIGTERM on Unix, sent with `kill(2)`. On Windows it is
/// Ctrl+Break to the child's own process group, where the app's console is shared;
/// with no shared console the child is ended with `TerminateProcess` at once.
pub(crate) fn stop_children(children: &mut [Child], grace: Duration) -> Vec<Option<ExitStatus>> {
    let mut statuses: Vec<Option<ExitStatus>> = children
        .iter_mut()
        .map(|child| child.try_wait().ok().flatten())
        .collect();

    if !grace.is_zero() {
        let mut asked = false;
        for (child, status) in children.iter().zip(&statuses) {
            if status.is_none() {
                asked |= guard::request_stop(child);
            }
        }
        if asked {
            let deadline = Instant::now() + grace;
            loop {
                for (child, status) in children.iter_mut().zip(statuses.iter_mut()) {
                    if status.is_none() {
                        *status = child.try_wait().ok().flatten();
                    }
                }
                if statuses.iter().all(Option::is_some) || Instant::now() >= deadline {
                    break;
                }
                thread::sleep(POLL);
            }
        }
    }

    for (child, status) in children.iter_mut().zip(statuses.iter_mut()) {
        if status.is_none() {
            let _ = child.kill();
            *status = child.wait().ok();
        }
    }
    statuses
}
