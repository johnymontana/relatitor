//! Windows: one Job Object for every child, and Ctrl+Break for a clean stop.

use std::ffi::c_void;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command};
use std::sync::OnceLock;

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_TIMEOUT};
use windows::Win32::System::Console::{
    CTRL_BREAK_EVENT, GenerateConsoleCtrlEvent, GetConsoleProcessList,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};
use windows::Win32::System::Threading::{
    CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, WaitForSingleObject,
};
use windows::core::PCWSTR;

/// Whether this process has a console its children can share. Read once.
///
/// The app is a console program today (it sets no `windows_subsystem`), so it has
/// one unless it was started detached. A process with no console gives its children
/// a hidden console of their own, which a Ctrl+Break from here cannot reach.
pub(super) fn shares_console() -> bool {
    static SHARES: OnceLock<bool> = OnceLock::new();
    *SHARES.get_or_init(|| {
        let mut list = [0u32; 1];
        // SAFETY: the call writes at most `list.len()` process ids into `list`. It
        // returns 0 when this process has no console.
        unsafe { GetConsoleProcessList(&mut list) != 0 }
    })
}

/// Starts the child in its own console process group, so a Ctrl+Break can be sent
/// to it alone. With no console to share, it gets a hidden one (CREATE_NO_WINDOW)
/// rather than a window of its own.
pub(super) fn prepare(command: &mut Command) {
    let mut flags = CREATE_NEW_PROCESS_GROUP;
    if !shares_console() {
        flags |= CREATE_NO_WINDOW;
    }
    command.creation_flags(flags.0);
}

/// The process-wide Job Object, made on first use. Its one handle is never closed
/// and is not inheritable, so it closes only when this process ends, for any
/// reason, and the system then ends every process in the job.
fn job() -> Option<HANDLE> {
    // The handle's value: a `HANDLE` is a pointer, which a static cannot share.
    static JOB: OnceLock<Option<usize>> = OnceLock::new();
    let value = *JOB.get_or_init(|| {
        // SAFETY: `CreateJobObjectW` with no attributes and no name returns a new,
        // non-inheritable handle. `SetInformationJobObject` reads `info`, which
        // lives on this stack and is of the size given.
        unsafe {
            let job = match CreateJobObjectW(None, PCWSTR::null()) {
                Ok(job) => job,
                Err(err) => {
                    log::warn!("relate CLI: no Job Object for children: {err}");
                    return None;
                }
            };
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if let Err(err) = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&info).cast::<c_void>(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            ) {
                log::warn!("relate CLI: the Job Object could not be set up: {err}");
                let _ = CloseHandle(job);
                return None;
            }
            Some(job.0 as usize)
        }
    });
    value.map(|value| HANDLE(value as *mut c_void))
}

/// Puts `child` in the job, so it ends when the app's process ends.
///
/// The child has already started: a process it starts before this call would not
/// join the job. `relate` starts none, and std gives no way to start the child
/// suspended and resume it after.
pub(super) fn join_job(child: &Child) {
    let Some(job) = job() else {
        return;
    };
    // SAFETY: both handles are valid: the job's for the life of the process, the
    // child's while `child` is borrowed.
    let joined = unsafe { AssignProcessToJobObject(job, HANDLE(child.as_raw_handle())) };
    if let Err(err) = joined {
        log::warn!(
            "relate CLI: child {} is not in the Job Object and may outlive the app: {err}",
            child.id()
        );
    }
}

/// Sends Ctrl+Break to the child's process group when the console is shared.
/// Returns whether it was sent.
///
/// The child is checked to be still running just before: a group id with no
/// process left in it can make the console send the event to every process on it,
/// the app included. A child that ends in the instant between the check and the
/// send is the one case left.
pub(super) fn request_stop(child: &Child) -> bool {
    if !shares_console() {
        log::debug!(
            "relate CLI: no shared console, child {} is stopped by force",
            child.id()
        );
        return false;
    }
    // SAFETY: the child's handle is valid while `child` is borrowed; a zero wait
    // only reads its state.
    let running = unsafe { WaitForSingleObject(HANDLE(child.as_raw_handle()), 0) } == WAIT_TIMEOUT;
    if !running {
        return false;
    }
    // SAFETY: plain integers. The child was started with CREATE_NEW_PROCESS_GROUP,
    // so its pid is its process group's id.
    let sent = unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, child.id()) };
    match sent {
        Ok(()) => {
            log::debug!("relate CLI: sent Ctrl+Break to child {}", child.id());
            true
        }
        Err(err) => {
            log::debug!(
                "relate CLI: Ctrl+Break to child {} failed, it is stopped by force: {err}",
                child.id()
            );
            false
        }
    }
}
