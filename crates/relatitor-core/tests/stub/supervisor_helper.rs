//! A parent for the stub CLI, for tests/cli_orphans.rs (issue #358).
//!
//! `relatitor-supervisor-helper <stub program>` starts the stub with `serve`
//! through [`Supervisor::start`], as the app would start `relate serve`, prints
//! `started` and sleeps. The test then kills this process, which drops nothing and
//! runs no exit handler, as a crash would, and checks that the stub ends with it.
//! The stub reads its mode from the `stub.json` beside it and writes its process
//! id to `pid` there.
//!
//! It passes no secret in an argument and opens no socket.

use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;

use relatitor_core::cli::{CliCommand, Supervisor, SystemCli};

fn main() {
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
    // Kept alive until this process is killed; never dropped.
    loop {
        std::thread::sleep(Duration::from_secs(1));
        let _ = supervisor.is_running(id);
    }
}
