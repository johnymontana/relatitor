//! The owner of long-running `relate` children, such as `relate serve`.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Child, ExitStatus};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use super::command::{CliCommand, Redactor};
use super::process::{spawn, stop_children};
use super::runner::CliError;

/// How long children get to end cleanly (SIGTERM on Unix, Ctrl+Break on Windows
/// where the console is shared) when the supervisor is dropped.
pub const SHORT_GRACE: Duration = Duration::from_secs(2);

/// How many output lines are kept per child; older lines are dropped.
const KEPT_LINES: usize = 1000;

/// A child the supervisor started.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChildId(u64);

impl ChildId {
    /// An id made by hand, for a stand-in that is not a supervisor, such as a
    /// test's fake [`ServeProcess`](crate::serve::ServeProcess).
    pub fn from_raw(raw: u64) -> Self {
        Self(raw)
    }
}

/// How a stopped child ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExitInfo {
    /// The exit code, or `None` when it ended on a signal or could not be read.
    pub code: Option<i32>,
    /// On Unix, the signal that ended it, such as 15 for SIGTERM.
    pub signal: Option<i32>,
}

impl ExitInfo {
    fn from_status(status: Option<ExitStatus>) -> Self {
        Self {
            code: status.and_then(|s| s.code()),
            signal: status.and_then(signal_of),
        }
    }
}

#[cfg(unix)]
fn signal_of(status: ExitStatus) -> Option<i32> {
    use std::os::unix::process::ExitStatusExt;
    status.signal()
}

#[cfg(not(unix))]
fn signal_of(_status: ExitStatus) -> Option<i32> {
    None
}

struct Supervised {
    id: ChildId,
    child: Child,
    lines: Arc<Mutex<VecDeque<String>>>,
}

/// Owns every child it started. It stops them when asked, at quit with
/// [`Supervisor::stop_all`], and when it is dropped, so a child never outlives
/// it while the app runs. A stop is graceful where the platform allows, then a
/// kill after the grace period: SIGTERM on Unix; Ctrl+Break on Windows when the
/// app's console is shared, otherwise a kill at once.
///
/// An app that crashes or is killed does not drop its supervisor. Its children
/// still end with it (issue #358): on Linux by the parent-death signal (SIGTERM),
/// on macOS by a watchdog process (SIGTERM, then SIGKILL after two seconds), on
/// Windows by the Job Object every child is put in (`TerminateProcess`).
#[derive(Default)]
pub struct Supervisor {
    children: Mutex<Vec<Supervised>>,
    next_id: AtomicU64,
}

impl Supervisor {
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts `command` with `program` and keeps the child. Its standard output
    /// and error are read line by line, redacted, and kept for
    /// [`Supervisor::take_output_lines`].
    pub fn start(&self, program: &Path, command: &CliCommand) -> Result<ChildId, CliError> {
        let redactor = command.redactor();
        let mut child = spawn(command.to_std(program))
            .map_err(|err| CliError::Spawn(redactor.redact(&err.to_string())))?;
        let id = ChildId(self.next_id.fetch_add(1, Ordering::Relaxed));
        log::debug!(
            "relate CLI: started child {} with pid {}: {}",
            id.0,
            child.id(),
            command.shown()
        );
        let lines = Arc::new(Mutex::new(VecDeque::new()));
        if let Some(stdout) = child.stdout.take() {
            read_lines(stdout, redactor.clone(), Arc::clone(&lines));
        }
        if let Some(stderr) = child.stderr.take() {
            read_lines(stderr, redactor, Arc::clone(&lines));
        }
        self.lock().push(Supervised { id, child, lines });
        Ok(id)
    }

    /// Whether the child `id` is still running. A child that ended on its own is
    /// kept until it is stopped, so its exit can still be read.
    pub fn is_running(&self, id: ChildId) -> bool {
        self.lock()
            .iter_mut()
            .find(|s| s.id == id)
            .is_some_and(|s| matches!(s.child.try_wait(), Ok(None)))
    }

    /// The output lines of child `id` read since the last call, standard output
    /// and error interleaved as they arrived, every secret redacted.
    pub fn take_output_lines(&self, id: ChildId) -> Vec<String> {
        let children = self.lock();
        let Some(supervised) = children.iter().find(|s| s.id == id) else {
            return Vec::new();
        };
        let mut lines = supervised
            .lines
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        lines.drain(..).collect()
    }

    /// Stops child `id`, giving it up to `grace` to end cleanly, and reaps it.
    /// `None` when the supervisor holds no such child.
    pub fn stop(&self, id: ChildId, grace: Duration) -> Option<ExitInfo> {
        let supervised = {
            let mut children = self.lock();
            let index = children.iter().position(|s| s.id == id)?;
            children.remove(index)
        };
        let mut child = [supervised.child];
        let status = stop_children(&mut child, grace).pop().flatten();
        log::debug!("relate CLI: stopped child {}", id.0);
        Some(ExitInfo::from_status(status))
    }

    /// Stops every child, all at once, giving them up to `grace` in all to end
    /// cleanly, and reaps them. For the app's quit path.
    pub fn stop_all(&self, grace: Duration) {
        let supervised: Vec<Supervised> = self.lock().drain(..).collect();
        if supervised.is_empty() {
            return;
        }
        let mut children: Vec<Child> = supervised.into_iter().map(|s| s.child).collect();
        stop_children(&mut children, grace);
        log::debug!("relate CLI: stopped {} children", children.len());
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Supervised>> {
        self.children.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for Supervisor {
    fn drop(&mut self) {
        self.stop_all(SHORT_GRACE);
    }
}

fn read_lines(
    pipe: impl Read + Send + 'static,
    redactor: Redactor,
    lines: Arc<Mutex<VecDeque<String>>>,
) {
    thread::spawn(move || {
        let mut reader = BufReader::new(pipe);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match reader.read_until(b'\n', &mut buf) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let text = String::from_utf8_lossy(&buf);
                    let line = redactor.redact(text.trim_end_matches(['\r', '\n']));
                    let mut lines = lines.lock().unwrap_or_else(PoisonError::into_inner);
                    if lines.len() == KEPT_LINES {
                        lines.pop_front();
                    }
                    lines.push_back(line);
                }
            }
        }
    });
}
