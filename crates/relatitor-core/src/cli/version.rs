//! Checking the installed CLI's version against the embedded engine (ADR-0045,
//! ADR-0046).

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

use super::command::CliCommand;
use super::runner::run_command;
use crate::engine::ENGINE_VERSION;

/// How long `relate --version --json` may take.
pub const VERSION_TIMEOUT: Duration = Duration::from_secs(10);

/// What `relate --version --json` prints (1.6.0):
/// `{"name":"relate","version":"1.6.0","os":…,"arch":…,"license":…}`.
#[derive(Deserialize)]
struct VersionJson {
    name: String,
    version: String,
}

/// Whether the `relate` CLI can be used, for the interface to show. A mismatch is
/// reported, not refused: the interface decides what to offer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliStatus {
    /// The CLI is installed and its version is the engine's.
    Ready { program: PathBuf, version: String },
    /// No `relate` was found on `PATH` or in the usual install folders.
    Missing,
    /// The CLI is installed, but its version is not the engine's.
    Mismatch {
        program: PathBuf,
        found: String,
        expected: &'static str,
    },
    /// The CLI did not run, or its version could not be read.
    Unreadable { program: PathBuf, reason: String },
}

impl CliStatus {
    /// Whether the CLI is installed and of the engine's version.
    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready { .. })
    }

    /// One plain sentence for the interface.
    pub fn message(&self) -> String {
        match self {
            Self::Ready { program, version } => {
                format!("relate {version} is installed at {}.", program.display())
            }
            Self::Missing => format!(
                "The relate CLI was not found on PATH or in the usual install folders. \
                 Serve, import, pull and push \
                 need relate {ENGINE_VERSION} installed."
            ),
            Self::Mismatch {
                program,
                found,
                expected,
            } => format!(
                "relate {found} is installed at {}, but this app embeds engine {expected}. \
                 Install relate {expected} so that both read and write the same format.",
                program.display()
            ),
            Self::Unreadable { program, reason } => format!(
                "The relate CLI at {} did not report its version: {reason}.",
                program.display()
            ),
        }
    }
}

/// Runs `program --version --json` and compares the version with
/// [`ENGINE_VERSION`], exactly.
pub fn check(program: &Path) -> CliStatus {
    let command = CliCommand::new().arg("--version").arg("--json");
    let unreadable = |reason: String| CliStatus::Unreadable {
        program: program.to_path_buf(),
        reason,
    };
    let output = match run_command(program, &command, VERSION_TIMEOUT) {
        Ok(output) => output,
        Err(err) => return unreadable(err.to_string()),
    };
    if !output.success() {
        return unreadable(match output.code {
            Some(code) => format!("it exited with code {code}"),
            None => "it was ended by a signal".to_owned(),
        });
    }
    match parse_version(&output.stdout) {
        Ok(version) if version == ENGINE_VERSION => CliStatus::Ready {
            program: program.to_path_buf(),
            version,
        },
        Ok(found) => CliStatus::Mismatch {
            program: program.to_path_buf(),
            found,
            expected: ENGINE_VERSION,
        },
        Err(reason) => unreadable(reason),
    }
}

/// The version in the output of `relate --version --json`, or why it could not
/// be read.
pub fn parse_version(stdout: &str) -> Result<String, String> {
    let parsed: VersionJson = serde_json::from_str(stdout.trim())
        .map_err(|err| format!("its version output is not the JSON expected ({err})"))?;
    if parsed.name != "relate" {
        return Err(format!("it names itself {:?}, not relate", parsed.name));
    }
    let version = parsed.version.trim();
    if version.is_empty() {
        return Err("its version is empty".to_owned());
    }
    Ok(version.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_is_read_from_the_json() {
        let out = "{\"name\":\"relate\",\"version\":\"1.6.0\",\"os\":\"macos\",\
                   \"arch\":\"aarch64\",\"license\":\"Apache-2.0\"}\r\n";
        assert_eq!(parse_version(out), Ok("1.6.0".to_owned()));
    }

    #[test]
    fn other_output_is_not_a_version() {
        assert!(parse_version("relate 1.6.0").is_err());
        assert!(parse_version("").is_err());
        assert!(parse_version("{\"name\":\"other\",\"version\":\"1.6.0\"}").is_err());
        assert!(parse_version("{\"name\":\"relate\",\"version\":\" \"}").is_err());
        assert!(parse_version("{\"name\":\"relate\"}").is_err());
    }

    #[test]
    fn messages_name_both_versions_on_a_mismatch() {
        let status = CliStatus::Mismatch {
            program: PathBuf::from("relate"),
            found: "9.9.9".to_owned(),
            expected: ENGINE_VERSION,
        };
        let message = status.message();
        assert!(message.contains("9.9.9") && message.contains(ENGINE_VERSION));
        assert!(!status.is_ready());
        assert!(CliStatus::Missing.message().contains("not found"));
    }
}
