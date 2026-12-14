//! A parent for the stub CLI, for tests/cli_orphans.rs (issue #358).
//!
//! `relatitor-supervisor-helper <stub program>` starts the stub with `serve`
//! through [`Supervisor::start`], as the app would start `relate serve`, prints
//! `started` and waits. The test either kills this process as a crash would,
//! or writes `stop` to its stdin and expects a clean exit (#376).
//! The stub reads its mode from the `stub.json` beside it and writes its process
//! id to `pid` there.
//!
//! It passes no secret in an argument and opens no socket.

use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;

use relatitor_core::cli::{CliCommand, Supervisor, SystemCli};

#[cfg(windows)]
fn assert_detached() {
    use windows::Win32::System::Console::GetConsoleProcessList;
    // SAFETY: the call writes at most one process id into the buffer.
    assert_eq!(
        unsafe { GetConsoleProcessList(&mut [0]) },
        0,
        "helper has a console"
    );
}

fn main() {
    #[cfg(windows)]
    assert_detached();
    let Some(program) = std::env::args_os().nth(1).map(PathBuf::from) else {
        eprintln!("usage: relatitor-supervisor-helper <stub program>");
        std::process::exit(2);
    };
    let supervisor = Supervisor::new();
    let id = SystemCli::at(program)
        .start(&supervisor, &CliCommand::new().arg("serve"))
        .unwrap_or_else(|err| {
            eprintln!("helper: the stub did not start: {err}");
            std::process::exit(1);
        });
    let mut stdout = std::io::stdout();
    let _ = writeln!(stdout, "started");
    let _ = stdout.flush();
    let mut request = String::new();
    std::io::stdin().read_line(&mut request).unwrap();
    assert_eq!(request.trim(), "stop");
    let exit = supervisor.stop(id, Duration::from_secs(10)).unwrap();
    assert_eq!(exit.code, Some(0), "{exit:?}");
    #[cfg(windows)]
    assert_detached();
}
