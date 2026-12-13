//! Linux: the parent-death signal.

use std::io;
use std::os::unix::process::CommandExt;
use std::process::Command;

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
