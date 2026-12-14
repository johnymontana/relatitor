//! The guard that ends a `relate` child when the app dies, and the platform's
//! clean stop (issue #358, ADR-0046, ADR-0054).
//!
//! The supervisor stops its children when it is dropped and when the app quits.
//! An app that crashes, or is killed, does neither, so each platform also ties the
//! child's life to the app's:
//!
//! - **Linux**: the child is started with the parent-death signal set to SIGTERM
//!   (`prctl(PR_SET_PDEATHSIG)`). The kernel sends it when the thread that started
//!   the child ends, so every child is started on one process-wide thread that
//!   lives as long as the app (see `process::spawn`). If the app has already gone
//!   when the child starts, the child exits before it runs `relate`. A small
//!   watchdog process, forked from the app, holds pidfds on the app and the child
//!   and waits on them with `poll`. When the app ends first it sends the child
//!   SIGTERM, waits [`WATCHDOG_GRACE`], then sends SIGKILL, so a child that ignores
//!   SIGTERM still ends. When the child ends first it exits. On a kernel without
//!   `pidfd_open` (before 5.3) there is no watchdog, and only the signal is left.
//! - **macOS**, which has no parent-death signal: a small watchdog process, forked
//!   from the app, waits on kqueue for the app or the child to end. When the app
//!   ends first it sends the child SIGTERM, waits [`WATCHDOG_GRACE`], then sends
//!   SIGKILL. When the child ends first it exits.
//! - **Windows**: every child is put in one Job Object that the app holds open and
//!   that ends its processes when its last handle closes, which happens however
//!   the app's process ends. There is a short window between the child starting and
//!   it joining the job, in which a process the child starts would not join.
//!
//! A clean stop sends SIGTERM with `kill(2)` on Unix. On Windows the child is
//! started in its own process group and sent Ctrl+Break. A detached app joins
//! the child's hidden console just long enough to send the event (#376).

use std::process::{Child, Command};
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::time::Duration;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod win;

/// How long the watchdog (macOS and Linux) gives a child to end on SIGTERM after
/// the app died, before it sends SIGKILL.
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(crate) const WATCHDOG_GRACE: Duration = Duration::from_secs(2);

/// Sets what the guard needs on `command` before it is spawned.
pub(crate) fn prepare(command: &mut Command) {
    #[cfg(target_os = "linux")]
    linux::prepare(command);
    #[cfg(windows)]
    win::prepare(command);
    #[cfg(not(any(target_os = "linux", windows)))]
    let _ = command;
}

/// Ties a child that has just been spawned to the app's life.
pub(crate) fn after_spawn(child: &Child) {
    #[cfg(target_os = "macos")]
    macos::watch(child.id(), WATCHDOG_GRACE);
    #[cfg(target_os = "linux")]
    linux::watch(child.id(), WATCHDOG_GRACE);
    #[cfg(windows)]
    win::join_job(child);
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    let _ = child;
}

/// Asks `child`, which is not reaped yet, to end cleanly: SIGTERM on Unix,
/// Ctrl+Break on Windows. Returns `false` if only a forced stop is left.
pub(crate) fn request_stop(child: &Child) -> bool {
    #[cfg(unix)]
    {
        let Ok(pid) = libc::pid_t::try_from(child.id()) else {
            return false;
        };
        // SAFETY: `kill` takes plain integers and touches no memory of ours. The
        // child is not reaped yet (the caller holds it and saw it running), so its
        // pid cannot have been given to another process.
        unsafe { libc::kill(pid, libc::SIGTERM) == 0 }
    }
    #[cfg(windows)]
    {
        win::request_stop(child)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = child;
        false
    }
}

/// Whether this platform supports asking a child to stop cleanly.
pub fn clean_stop_available() -> bool {
    cfg!(any(unix, windows))
}
