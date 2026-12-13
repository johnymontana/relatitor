//! Spawning and stopping `relate` child processes, shared by the runner and the
//! supervisor.

use std::io;
use std::process::{Child, Command, ExitStatus};
use std::thread;
use std::time::{Duration, Instant};

/// Spawns `command`. A program that is still open for writing elsewhere (Linux:
/// `ETXTBSY`, as while a `relate` upgrade writes it, or a copy another thread's
/// fork briefly holds) is tried again a few times before the error is returned.
pub(crate) fn spawn(command: &mut Command) -> io::Result<Child> {
    let mut tries = 0;
    loop {
        match command.spawn() {
            Err(err) if err.kind() == io::ErrorKind::ExecutableFileBusy && tries < 20 => {
                tries += 1;
                thread::sleep(Duration::from_millis(50));
            }
            result => return result,
        }
    }
}

/// How often a waiting loop looks at its children.
pub(crate) const POLL: Duration = Duration::from_millis(20);

/// Stops every child in `children` and reaps it. Each that is still running is
/// asked to end (SIGTERM on Unix) and given up to `grace` in all; any still running
/// then is killed. Returns each child's exit status, in order, when it could be read.
///
/// On Windows there is no graceful stop: `Child::kill` is `TerminateProcess`, and
/// it is used at once. A clean stop there would need the child in its own console
/// process group (to send it Ctrl+Break) or a Job Object, which the core cannot
/// reach without a new dependency.
pub(crate) fn stop_children(children: &mut [Child], grace: Duration) -> Vec<Option<ExitStatus>> {
    let mut statuses: Vec<Option<ExitStatus>> = children
        .iter_mut()
        .map(|child| child.try_wait().ok().flatten())
        .collect();

    if cfg!(unix) && !grace.is_zero() {
        let mut asked = false;
        for (child, status) in children.iter().zip(&statuses) {
            if status.is_none() {
                asked |= terminate(child);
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

/// Sends SIGTERM to `child` with the system `kill` command, the pid its own
/// argument. The child is not reaped yet, so its pid cannot belong to another
/// process. Returns whether the signal was sent.
#[cfg(unix)]
fn terminate(child: &Child) -> bool {
    use std::process::Stdio;
    Command::new("kill")
        .arg("-TERM")
        .arg(child.id().to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn terminate(_child: &Child) -> bool {
    false
}
