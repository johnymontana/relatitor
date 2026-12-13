//! macOS: a watchdog process that ends the child when the app ends.
//!
//! macOS has no parent-death signal, and a thread of the app dies with the app, so
//! the watch is kept by a process of its own. It is made by a double fork: the app
//! forks an intermediate process that forks the watchdog and exits at once, and the
//! app reaps the intermediate. The watchdog, reparented to launchd, needs no reaping
//! and outlives the app.
//!
//! Why the fork is safe in a multithreaded app: after `fork` only the calling
//! thread exists in the new process, and any lock another thread held stays locked
//! for ever, so the new process may make only async-signal-safe calls. Everything
//! the watchdog needs (pids, kevent structures, the time-out, the descriptor limit)
//! is prepared before the fork. After it, the intermediate calls `fork` and `_exit`,
//! and the watchdog calls only system calls: `kqueue`, `kevent`, `write`, `close`,
//! `kill` and `_exit`. Neither allocates, takes a lock, or runs Rust std code.
//!
//! The app waits until the watchdog has registered its watch on the child before it
//! returns the child, so the child's pid cannot be reaped and reused in between.
//! The watchdog then closes every descriptor it inherited, so it holds no pipe, file
//! or lock of the app's after that.

use std::ptr;
use std::time::Duration;

/// The most descriptors the watchdog closes; a higher one stays open in it.
const MAX_CLOSED_FDS: libc::c_int = 1 << 16;

/// How long the app waits for the watchdog to say it is watching.
const READY_TIMEOUT_MS: libc::c_int = 2000;

/// Starts a watchdog that sends `child` SIGTERM when the app ends, and SIGKILL
/// `grace` later if it is still running. It exits when the child ends. The child
/// must not be reaped yet. A failure is logged and leaves the child unwatched.
pub(super) fn watch(child: u32, grace: Duration) {
    let Ok(child) = libc::pid_t::try_from(child) else {
        return;
    };
    // SAFETY: `getpid` and `getrlimit` are plain system calls; `getrlimit` writes
    // only into `limit`, which lives on this stack.
    let (app, fd_limit) = unsafe {
        let mut limit: libc::rlimit = std::mem::zeroed();
        let fd_limit = if libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) == 0 {
            libc::c_int::try_from(limit.rlim_cur.min(MAX_CLOSED_FDS as libc::rlim_t))
                .unwrap_or(MAX_CLOSED_FDS)
        } else {
            MAX_CLOSED_FDS
        };
        (libc::getpid(), fd_limit)
    };
    let plan = Plan {
        app_exit: proc_exit(app),
        child_exit: proc_exit(child),
        child,
        grace: libc::timespec {
            tv_sec: libc::time_t::try_from(grace.as_secs()).unwrap_or(libc::time_t::MAX),
            tv_nsec: libc::c_long::from(grace.subsec_nanos()),
        },
        no_wait: libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        },
        fd_limit,
    };

    let mut fds = [0 as libc::c_int; 2];
    // SAFETY: `pipe` writes two descriptors into `fds`; `fcntl` and `close` take
    // plain integers.
    unsafe {
        if libc::pipe(fds.as_mut_ptr()) != 0 {
            log::warn!(
                "relate CLI: no watchdog for child {child}: {}",
                std::io::Error::last_os_error()
            );
            return;
        }
        for fd in fds {
            libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
        }
    }
    let [read_end, write_end] = fds;

    // SAFETY: see the module documentation. In the new processes only `fork`,
    // `_exit` and the system calls of `run_watchdog` are made.
    let intermediate = unsafe { libc::fork() };
    match intermediate {
        0 => {
            // The intermediate process.
            // SAFETY: as above; neither branch returns.
            unsafe {
                if libc::fork() == 0 {
                    run_watchdog(&plan, write_end);
                }
                libc::_exit(0);
            }
        }
        -1 => {
            log::warn!(
                "relate CLI: no watchdog for child {child}: {}",
                std::io::Error::last_os_error()
            );
            // SAFETY: closes the two descriptors made above.
            unsafe {
                libc::close(read_end);
                libc::close(write_end);
            }
        }
        intermediate => {
            // SAFETY: plain system calls on our own descriptors and child process;
            // `status` and `byte` live on this stack.
            unsafe {
                libc::close(write_end);
                let mut status = 0;
                while libc::waitpid(intermediate, &mut status, 0) == -1
                    && *libc::__error() == libc::EINTR
                {}
                let mut poll = libc::pollfd {
                    fd: read_end,
                    events: libc::POLLIN,
                    revents: 0,
                };
                let mut byte = 0u8;
                let ready = libc::poll(&mut poll, 1, READY_TIMEOUT_MS) == 1
                    && libc::read(read_end, ptr::from_mut(&mut byte).cast(), 1) == 1;
                libc::close(read_end);
                if !ready {
                    log::warn!("relate CLI: the watchdog for child {child} did not start");
                }
            }
        }
    }
}

/// What the watchdog needs, all of it prepared before the fork.
struct Plan {
    app_exit: libc::kevent,
    child_exit: libc::kevent,
    child: libc::pid_t,
    grace: libc::timespec,
    no_wait: libc::timespec,
    fd_limit: libc::c_int,
}

/// A kevent change that reports when process `pid` exits.
fn proc_exit(pid: libc::pid_t) -> libc::kevent {
    libc::kevent {
        ident: pid as libc::uintptr_t,
        filter: libc::EVFILT_PROC,
        flags: libc::EV_ADD,
        fflags: libc::NOTE_EXIT,
        data: 0,
        udata: ptr::null_mut(),
    }
}

/// The watchdog: runs in the forked process and never returns.
///
/// # Safety
///
/// Called only in the watchdog process right after `fork`. It makes only system
/// calls, which are async-signal-safe, and reads only `plan`, which is a copy in
/// its own memory.
unsafe fn run_watchdog(plan: &Plan, ready: libc::c_int) -> ! {
    // SAFETY: system calls only; every pointer is to `plan` or this stack.
    unsafe {
        let kq = libc::kqueue();
        if kq < 0 {
            libc::_exit(1);
        }
        // Watch the child first. If it has already ended there is nothing to guard.
        if libc::kevent(kq, &plan.child_exit, 1, ptr::null_mut(), 0, ptr::null()) != 0 {
            libc::write(ready, b"r".as_ptr().cast(), 1);
            libc::_exit(0);
        }
        // ESRCH: the app has already ended.
        let app_gone = if libc::kevent(kq, &plan.app_exit, 1, ptr::null_mut(), 0, ptr::null()) != 0
        {
            if *libc::__error() != libc::ESRCH {
                libc::_exit(1);
            }
            true
        } else {
            false
        };
        libc::write(ready, b"r".as_ptr().cast(), 1);
        for fd in 0..plan.fd_limit {
            if fd != kq {
                libc::close(fd);
            }
        }

        let mut event: libc::kevent = std::mem::zeroed();
        if !app_gone {
            loop {
                let n = libc::kevent(kq, ptr::null(), 0, &mut event, 1, ptr::null());
                if n < 0 && *libc::__error() != libc::EINTR {
                    libc::_exit(1);
                }
                if n == 1 {
                    if event.ident == plan.child as libc::uintptr_t {
                        // The child ended on its own, or the app stopped it.
                        libc::_exit(0);
                    }
                    break;
                }
            }
            // Both may have ended together: the child needs nothing then.
            if libc::kevent(kq, ptr::null(), 0, &mut event, 1, &plan.no_wait) == 1
                && event.ident == plan.child as libc::uintptr_t
            {
                libc::_exit(0);
            }
        }

        // The app has ended and the child has not: ask it to end, then force it.
        libc::kill(plan.child, libc::SIGTERM);
        loop {
            let n = libc::kevent(kq, ptr::null(), 0, &mut event, 1, &plan.grace);
            if n == 1 && event.ident == plan.child as libc::uintptr_t {
                libc::_exit(0);
            }
            if n == 0 || (n < 0 && *libc::__error() != libc::EINTR) {
                break;
            }
        }
        libc::kill(plan.child, libc::SIGKILL);
        libc::_exit(0)
    }
}
