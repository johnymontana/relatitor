//! Linux: the parent-death signal, and a watchdog process that forces the child.
//!
//! The parent-death signal (`prepare`) asks the child to end with SIGTERM as soon
//! as the app dies. A child that ignores SIGTERM would keep running, so a watchdog
//! (`watch`), the same shape as the macOS one but built on pidfds, sends SIGKILL
//! [`super::WATCHDOG_GRACE`] later. The signal does not depend on the watchdog: on a
//! kernel without `pidfd_open` (before 5.3), or where it is refused, only the
//! signal is left.
//!
//! The watchdog is made by a double fork: the app forks an intermediate process
//! that forks the watchdog and exits at once, and the app reaps the intermediate.
//! The watchdog, reparented to init or a subreaper, needs no reaping and outlives
//! the app. It does not set a parent-death signal on itself.
//!
//! Why the fork is safe in a multithreaded app: after `fork` only the calling
//! thread exists in the new process, and any lock another thread held stays locked
//! for ever, so the new process may make only async-signal-safe calls. Everything
//! the watchdog needs (the two pidfds, the time-out, the descriptor limit) is
//! prepared before the fork. After it, the intermediate calls `fork` and `_exit`,
//! and the watchdog makes only raw system calls: `close_range` or `close`, `poll`,
//! `pidfd_send_signal` and `_exit`. Neither allocates, takes a lock, or runs Rust
//! std code.
//!
//! The app opens a pidfd on itself and one on the child before the fork, while the
//! child is not reaped yet (the caller holds it). A pidfd names that one process
//! and never a later one with the same pid, so no handshake with the watchdog is
//! needed: the child cannot be confused with another process, whenever the
//! watchdog gets to run. Both pidfds are opened close-on-exec, so no program
//! another thread starts inherits them. The watchdog closes every other descriptor
//! it inherited, so it holds no pipe, file or lock of the app's.

use std::io;
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// The most descriptors the watchdog closes one by one when `close_range` is
/// missing (before Linux 5.9); a higher one stays open in it.
const MAX_CLOSED_FDS: libc::c_int = 1 << 16;

/// Makes the child ask the kernel for SIGTERM when its parent thread ends, and exit
/// at once if the app is already gone by the time it starts.
///
/// The signal follows the thread that forked the child, not the process, so the
/// caller spawns on the long-lived spawner thread (`process::spawn`).
pub(super) fn prepare(command: &mut Command) {
    // Read before the fork: the child compares its parent with this.
    let app = std::process::id() as libc::pid_t;
    // SAFETY: the closure runs in the forked child before `exec`, where only
    // async-signal-safe calls are allowed. It calls `prctl`, `getppid` and `_exit`,
    // which are plain system calls, and builds an `io::Error` from errno, which does
    // not allocate. It touches no lock and no memory shared with other threads.
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(
                libc::PR_SET_PDEATHSIG,
                libc::SIGTERM as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
            ) == -1
            {
                return Err(io::Error::last_os_error());
            }
            // The app may have died between the fork and the `prctl`: then the
            // child has a new parent, and no signal would ever come.
            if libc::getppid() != app {
                libc::_exit(1);
            }
            Ok(())
        });
    }
}

/// Starts a watchdog that sends `child` SIGTERM when the app ends, and SIGKILL
/// `grace` later if it is still running. It exits when the child ends. The child
/// must not be reaped yet. A failure is logged and leaves the child with only the
/// parent-death signal.
pub(super) fn watch(child: u32, grace: Duration) {
    let Ok(child) = libc::pid_t::try_from(child) else {
        return;
    };
    // SAFETY: `getpid` takes nothing and cannot fail.
    let app = unsafe { libc::getpid() };
    let app_fd = match pidfd_open(app) {
        Ok(fd) => fd,
        Err(err) => {
            // A property of the kernel or the sandbox, the same for every child.
            static WARNED: AtomicBool = AtomicBool::new(false);
            if !WARNED.swap(true, Ordering::Relaxed) {
                log::warn!(
                    "relate CLI: no watchdog for children (pidfd_open: {err}); a child \
                     that ignores SIGTERM may outlive the app"
                );
            }
            return;
        }
    };
    let child_fd = match pidfd_open(child) {
        Ok(fd) => fd,
        Err(err) => {
            log::warn!("relate CLI: no watchdog for child {child}: {err}");
            close(app_fd);
            return;
        }
    };

    // SAFETY: `getrlimit` writes only into `limit`, which lives on this stack.
    let fd_limit = unsafe {
        let mut limit: libc::rlimit = std::mem::zeroed();
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) == 0 {
            libc::c_int::try_from(limit.rlim_cur.min(MAX_CLOSED_FDS as libc::rlim_t))
                .unwrap_or(MAX_CLOSED_FDS)
        } else {
            MAX_CLOSED_FDS
        }
    };
    let plan = Plan {
        app_fd,
        child_fd,
        grace_ms: libc::c_int::try_from(grace.as_millis()).unwrap_or(libc::c_int::MAX),
        fd_limit,
    };

    // SAFETY: see the module documentation. In the new processes only `fork`,
    // `_exit` and the system calls of `run_watchdog` are made.
    let intermediate = unsafe { libc::fork() };
    match intermediate {
        0 => {
            // The intermediate process.
            // SAFETY: as above; neither branch returns.
            unsafe {
                if libc::fork() == 0 {
                    run_watchdog(&plan);
                }
                libc::_exit(0);
            }
        }
        -1 => {
            log::warn!(
                "relate CLI: no watchdog for child {child}: {}",
                io::Error::last_os_error()
            );
        }
        intermediate => {
            let mut status = 0;
            // SAFETY: `waitpid` reaps our own child process and writes only into
            // `status`, which lives on this stack.
            while unsafe { libc::waitpid(intermediate, &mut status, 0) } == -1
                && io::Error::last_os_error().raw_os_error() == Some(libc::EINTR)
            {}
        }
    }
    // The watchdog has its own copies; the app needs none.
    close(app_fd);
    close(child_fd);
}

/// What the watchdog needs, all of it prepared before the fork.
struct Plan {
    app_fd: libc::c_int,
    child_fd: libc::c_int,
    grace_ms: libc::c_int,
    fd_limit: libc::c_int,
}

/// Opens a close-on-exec pidfd on process `pid`.
fn pidfd_open(pid: libc::pid_t) -> io::Result<libc::c_int> {
    // SAFETY: `pidfd_open` takes two integers and touches no memory of ours. The
    // descriptor it returns is ours to close, and is close-on-exec.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0 as libc::c_uint) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    libc::c_int::try_from(fd).map_err(|_| io::Error::from_raw_os_error(libc::EBADF))
}

fn close(fd: libc::c_int) {
    // SAFETY: closes a descriptor this module opened and nothing else holds.
    unsafe {
        libc::close(fd);
    }
}

/// The last error number of this thread, read without allocating.
///
/// # Safety
///
/// Async-signal-safe: `__errno_location` returns the thread's own errno slot.
unsafe fn errno() -> libc::c_int {
    // SAFETY: the pointer is to this thread's errno and always valid.
    unsafe { *libc::__errno_location() }
}

/// Sends `signal` to the process `fd` names. A process that has already ended is
/// not an error worth acting on.
///
/// # Safety
///
/// A raw system call: async-signal-safe.
unsafe fn pidfd_send_signal(fd: libc::c_int, signal: libc::c_int) {
    // SAFETY: integers and a null `siginfo_t`, which the kernel reads as "fill in
    // the usual values".
    unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            fd,
            signal,
            std::ptr::null::<libc::siginfo_t>(),
            0 as libc::c_uint,
        );
    }
}

/// Closes every descriptor of the watchdog but the two pidfds.
///
/// # Safety
///
/// Called only in the watchdog process. Raw system calls only.
unsafe fn close_inherited(plan: &Plan) {
    let low = libc::c_long::from(plan.app_fd.min(plan.child_fd));
    let high = libc::c_long::from(plan.app_fd.max(plan.child_fd));
    let ranges = [
        (0, low - 1),
        (low + 1, high - 1),
        (high + 1, libc::c_long::from(libc::c_uint::MAX)),
    ];
    for (first, last) in ranges {
        if first > last {
            continue;
        }
        // SAFETY: `close_range` takes integers; it only closes descriptors.
        let closed = unsafe {
            libc::syscall(
                libc::SYS_close_range,
                first as libc::c_uint,
                last as libc::c_uint,
                0 as libc::c_uint,
            )
        };
        if closed != 0 {
            // No `close_range` (before Linux 5.9): one by one, up to the limit.
            for fd in 0..plan.fd_limit {
                if fd != plan.app_fd && fd != plan.child_fd {
                    // SAFETY: a plain system call on an integer; a descriptor
                    // that is not open gives EBADF, which is fine.
                    unsafe {
                        libc::close(fd);
                    }
                }
            }
            return;
        }
    }
}

/// The watchdog: runs in the forked process and never returns.
///
/// # Safety
///
/// Called only in the watchdog process right after `fork`. It makes only system
/// calls, which are async-signal-safe, and reads only `plan`, which is a copy in
/// its own memory.
unsafe fn run_watchdog(plan: &Plan) -> ! {
    // SAFETY: system calls only; every pointer is to `plan` or this stack.
    unsafe {
        close_inherited(plan);

        // A pidfd is readable once its process has ended (a zombie counts).
        let mut watched = [
            libc::pollfd {
                fd: plan.child_fd,
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: plan.app_fd,
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        loop {
            let n = libc::poll(watched.as_mut_ptr(), 2, -1);
            if n < 0 {
                if errno() == libc::EINTR {
                    continue;
                }
                libc::_exit(1);
            }
            // Checked first: when both have ended, the child needs nothing.
            if watched[0].revents != 0 {
                // The child ended on its own, or the app stopped it.
                libc::_exit(0);
            }
            if watched[1].revents & (libc::POLLIN | libc::POLLHUP) != 0 {
                break;
            }
            if watched[1].revents != 0 {
                libc::_exit(1);
            }
        }

        // The app has ended and the child has not: the parent-death signal has
        // asked it to end, and so does this. Then wait the grace and force it.
        pidfd_send_signal(plan.child_fd, libc::SIGTERM);
        let mut child = libc::pollfd {
            fd: plan.child_fd,
            events: libc::POLLIN,
            revents: 0,
        };
        loop {
            let n = libc::poll(&mut child, 1, plan.grace_ms);
            if n == 1 {
                libc::_exit(0);
            }
            if n == 0 || errno() != libc::EINTR {
                break;
            }
        }
        pidfd_send_signal(plan.child_fd, libc::SIGKILL);
        libc::_exit(0)
    }
}
