//! The trait screens use to run the `relate` CLI, and its subprocess implementation.

use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;

use super::command::CliCommand;
use super::locate::find_relate;
use super::process::{POLL, spawn, stop_children};
use super::supervisor::{ChildId, Supervisor};
use super::version::{CliStatus, check};

/// How long a run that overran its timeout is given to end cleanly before it
/// is killed.
const TIMEOUT_GRACE: Duration = Duration::from_secs(1);

/// The `relate` CLI, behind a trait so a published crate can replace the
/// subprocess later without changing the screens that use it (ADR-0046).
pub trait CliRunner: Send + Sync {
    /// Whether the CLI is installed and of the engine's version. Reported, never
    /// enforced: the interface decides what to do with another version.
    fn status(&self) -> CliStatus;

    /// Runs `command` to its end, or stops it after `timeout`. A non-zero exit is
    /// not an error here, since `--mode envelope` reports failures as machine
    /// output: see [`CliOutput::require_success`].
    fn run(&self, command: &CliCommand, timeout: Duration) -> Result<CliOutput, CliError>;

    /// Stream JSON object events when available. None is a progress tick
    /// independent of the program's output format. Never interpret prose.
    fn run_events(
        &self,
        command: &CliCommand,
        timeout: Duration,
        notify: &mut dyn FnMut(Option<serde_json::Value>),
    ) -> Result<Option<i32>, CliError> {
        let output = self.run(command, timeout)?;
        notify(output.json().ok().filter(serde_json::Value::is_object));
        Ok(output.code)
    }
}

/// What a finished run wrote. Both texts have every secret of the command
/// replaced with `<redacted>` (ADR-0053).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliOutput {
    /// The exit code, or `None` when the process ended on a signal.
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl CliOutput {
    /// Whether the process exited with code 0.
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }

    /// This output when the process exited with code 0, otherwise
    /// [`CliError::Failed`] with its standard error.
    pub fn require_success(self) -> Result<Self, CliError> {
        if self.success() {
            Ok(self)
        } else {
            Err(CliError::Failed {
                code: self.code,
                stderr: self.stderr,
            })
        }
    }

    /// Standard output read as JSON. Only machine output is read: the caller asks
    /// for it with `--json` or `--mode envelope` (ADR-0046).
    pub fn json<T: DeserializeOwned>(&self) -> Result<T, CliError> {
        serde_json::from_str(self.stdout.trim()).map_err(|err| {
            CliError::BadOutput(format!("standard output is not the JSON expected: {err}"))
        })
    }
}

/// Why a run gave no output. No variant carries a secret: every text in one is
/// built from redacted output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliError {
    /// No `relate` CLI was found.
    Missing,
    /// The process could not be started or waited for.
    Spawn(String),
    /// The run did not end within its timeout and was stopped.
    TimedOut(Duration),
    /// The process exited with a code other than 0.
    Failed { code: Option<i32>, stderr: String },
    /// The output was not the machine output expected.
    BadOutput(String),
}

impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing => {
                f.write_str("the relate CLI was not found on PATH or in the usual install folders")
            }
            Self::Spawn(reason) => write!(f, "the relate CLI could not be run: {reason}"),
            Self::TimedOut(timeout) => write!(
                f,
                "the relate CLI did not finish within {:.1} s and was stopped",
                timeout.as_secs_f64()
            ),
            Self::Failed { code, stderr } => {
                match code {
                    Some(code) => write!(f, "the relate CLI exited with code {code}")?,
                    None => f.write_str("the relate CLI was ended by a signal")?,
                }
                let stderr = stderr.trim();
                if stderr.is_empty() {
                    Ok(())
                } else {
                    write!(f, ": {stderr}")
                }
            }
            Self::BadOutput(reason) => {
                write!(f, "the relate CLI's output could not be read: {reason}")
            }
        }
    }
}

impl std::error::Error for CliError {}

/// The installed `relate` CLI, run as a subprocess.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemCli {
    program: Option<PathBuf>,
}

impl SystemCli {
    /// The first `relate` on `PATH`, then in the usual install folders
    /// ([`find_relate`]), or a runner that reports it missing.
    pub fn find() -> Self {
        Self::with_program(find_relate())
    }

    /// The CLI at `program`, or a runner that reports it missing when `None`.
    pub fn with_program(program: Option<PathBuf>) -> Self {
        Self { program }
    }

    /// The CLI at `program`.
    pub fn at(program: impl Into<PathBuf>) -> Self {
        Self {
            program: Some(program.into()),
        }
    }

    /// The CLI's path, when one was found.
    pub fn program(&self) -> Option<&Path> {
        self.program.as_deref()
    }

    /// Starts `command` under `supervisor`, which owns the child from then on: for
    /// a long-running command such as `relate serve`.
    pub fn start(
        &self,
        supervisor: &Supervisor,
        command: &CliCommand,
    ) -> Result<ChildId, CliError> {
        let program = self.program.as_deref().ok_or(CliError::Missing)?;
        supervisor.start(program, command)
    }
}

impl CliRunner for SystemCli {
    fn status(&self) -> CliStatus {
        match &self.program {
            Some(program) => check(program),
            None => CliStatus::Missing,
        }
    }

    fn run(&self, command: &CliCommand, timeout: Duration) -> Result<CliOutput, CliError> {
        let program = self.program.as_deref().ok_or(CliError::Missing)?;
        run_command(program, command, timeout)
    }

    fn run_events(
        &self,
        command: &CliCommand,
        timeout: Duration,
        notify: &mut dyn FnMut(Option<serde_json::Value>),
    ) -> Result<Option<i32>, CliError> {
        let supervisor = Supervisor::new();
        let id = self.start(&supervisor, command)?;
        let deadline = Instant::now() + timeout;
        loop {
            let running = supervisor.is_running(id);
            notify(None);
            for line in supervisor.take_output_lines(id) {
                if let Ok(value @ serde_json::Value::Object(_)) = serde_json::from_str(&line) {
                    notify(Some(value))
                }
            }
            if !running {
                return Ok(supervisor
                    .stop(id, TIMEOUT_GRACE)
                    .and_then(|exit| exit.code));
            }
            if Instant::now() >= deadline {
                supervisor.stop(id, TIMEOUT_GRACE);
                return Err(CliError::TimedOut(timeout));
            }
            thread::sleep(Duration::from_millis(200));
        }
    }
}

/// Runs `command` with `program` to its end, or stops it after `timeout`.
pub(crate) fn run_command(
    program: &Path,
    command: &CliCommand,
    timeout: Duration,
) -> Result<CliOutput, CliError> {
    let redactor = command.redactor();
    log::debug!("relate CLI: running {}", command.shown());
    let mut child = spawn(command.to_std(program))
        .map_err(|err| CliError::Spawn(redactor.redact(&err.to_string())))?;
    // Read both pipes on their own threads, so a child that fills one while the
    // other is waited on cannot stall.
    let stdout = child.stdout.take().map(read_all);
    let stderr = child.stderr.take().map(read_all);

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() >= deadline => {
                stop_children(std::slice::from_mut(&mut child), TIMEOUT_GRACE);
                log::debug!(
                    "relate CLI: stopped after {:.1} s: {}",
                    timeout.as_secs_f64(),
                    command.shown()
                );
                // The reader threads end when the pipes close; they are not waited
                // for, in case something the child started still holds them.
                return Err(CliError::TimedOut(timeout));
            }
            Ok(None) => thread::sleep(POLL),
            Err(err) => {
                stop_children(std::slice::from_mut(&mut child), Duration::ZERO);
                return Err(CliError::Spawn(redactor.redact(&err.to_string())));
            }
        }
    };
    let collect = |reader: Option<thread::JoinHandle<Vec<u8>>>| {
        let bytes = reader.and_then(|r| r.join().ok()).unwrap_or_default();
        redactor.redact(&String::from_utf8_lossy(&bytes))
    };
    let output = CliOutput {
        code: status.code(),
        stdout: collect(stdout),
        stderr: collect(stderr),
    };
    log::debug!(
        "relate CLI: exited with {:?}: {}",
        output.code,
        command.shown()
    );
    Ok(output)
}

fn read_all(mut pipe: impl Read + Send + 'static) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = pipe.read_to_end(&mut bytes);
        bytes
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_is_read_from_trimmed_standard_output() {
        let output = CliOutput {
            code: Some(0),
            stdout: "{\"ok\": true}\r\n".to_owned(),
            stderr: String::new(),
        };
        let value: serde_json::Value = output.json().unwrap();
        assert_eq!(value["ok"], true);
        assert!(matches!(output.json::<u32>(), Err(CliError::BadOutput(_))));
    }

    #[test]
    fn a_failed_exit_carries_its_standard_error() {
        let output = CliOutput {
            code: Some(3),
            stdout: String::new(),
            stderr: "no such store\n".to_owned(),
        };
        let err = output.require_success().unwrap_err();
        assert_eq!(
            err.to_string(),
            "the relate CLI exited with code 3: no such store"
        );
    }

    #[test]
    fn a_missing_program_is_an_error_not_a_panic() {
        let cli = SystemCli { program: None };
        assert_eq!(cli.status(), CliStatus::Missing);
        assert_eq!(
            cli.run(&CliCommand::new(), Duration::from_secs(1)),
            Err(CliError::Missing)
        );
        assert_eq!(
            cli.start(&Supervisor::new(), &CliCommand::new()),
            Err(CliError::Missing)
        );
    }
}
