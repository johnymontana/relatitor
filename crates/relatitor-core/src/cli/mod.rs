//! The installed `relate` CLI, run as a subprocess (ADR-0046).
//!
//! Relate 1.6.0 publishes no crate for serve, import, Neo4j pull and push,
//! extensions, or the upgrade and skill checks, so the app runs the installed
//! `relate` CLI for them. This module is the one place that does:
//!
//! - [`find_relate`] looks for the CLI on `PATH`, and [`check`] compares its
//!   `relate --version --json` with [`ENGINE_VERSION`](crate::engine::ENGINE_VERSION).
//!   The result is a [`CliStatus`] the interface shows; a missing CLI or another
//!   version is reported, never refused here.
//! - [`CliCommand`] holds the arguments, each value its own argument, and the
//!   child's environment. Every command removes the `NEO4J_*` variables unless a
//!   [`Neo4jCredential`] sets them, so nothing reaches the child by inheritance
//!   (ADR-0053). [`CliCommand::shown`] is the equivalent command for screens
//!   (ADR-0007): it names a secret's variable, never its value.
//! - [`CliRunner`] is the small trait screens use, so a published crate can
//!   replace the subprocess later. [`SystemCli`] runs the installed CLI with a
//!   timeout and reads only machine output (`--json`, `--mode envelope`).
//! - [`Supervisor`] owns long-running children such as `relate serve`. It stops
//!   them when asked and when it is dropped: gracefully with SIGTERM where the
//!   platform allows, then by force.
//!
//! Output the CLI writes is passed on only after every secret of the command is
//! replaced with `<redacted>`. The runner logs the shown command, never the
//! child's environment.

mod command;
mod locate;
mod process;
mod runner;
mod supervisor;
mod version;

pub use command::{ChildEnv, CliCommand, NEO4J_VARIABLES, Neo4jCredential, REDACTED, neo4j_env};
pub use locate::{executable_name, find_relate, find_relate_in};
pub use runner::{CliError, CliOutput, CliRunner, SystemCli};
pub use supervisor::{ChildId, ExitInfo, SHORT_GRACE, Supervisor};
pub use version::{CliStatus, VERSION_TIMEOUT, check, parse_version};
