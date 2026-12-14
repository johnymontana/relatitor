//! Serving a database to other tools with `relate serve` (issue #332, ADR-0040,
//! ADR-0053, ADR-0054), with no UI.
//!
//! Relate 1.6.0 publishes no crate for serve, so the app runs the installed CLI
//! as a child process (ADR-0046) through [`crate::cli`]. This module holds what
//! the Serve panel needs and can be tested without a window:
//!
//! - [`ServePlan`]: the database, the surfaces (Bolt, HTTP, MCP) with a port
//!   each, the host and the mode. [`validate`] refuses what must never run:
//!   no surface, a port below 1024 or used twice, unauthenticated serving
//!   beyond loopback (ADR-0040), any host but loopback (this app offers no
//!   other), and read-write serving of a `.rl` file (see [`ServeError`]).
//! - [`command`]: the `relate serve` command, each value its own argument,
//!   always with `--host 127.0.0.1`. The credential goes to the child only in
//!   its environment, as `RELATE_AUTH=relatitor:<secret>` (ADR-0053), never as
//!   `--auth`. With `RELATE_AUTH` set, serve writes no `<dir>.auth-token` file
//!   beside the store (checked by hand with Relate 1.6.0, see ADR-0054).
//! - [`generate_credential`]: 32 random bytes from the operating system, as
//!   base64url with no padding.
//! - [`port_is_free`], [`suggested_ports`] and [`probe`]: ports and readiness.
//!   `relate serve` prints no machine-readable ready line, so the server counts
//!   as up when every enabled port accepts a TCP connection on loopback
//!   (provisional).
//! - [`ServeProcess`]: the small trait over the process supervisor that the
//!   panel uses, so app tests use a fake and never start a real `relate`.
//! - [`snippets`]: connection strings and ready-made snippets to copy. They
//!   carry the placeholder [`CREDENTIAL_PLACEHOLDER`], never the secret.

mod random;
mod snippets;

use std::collections::VecDeque;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::cli::{ChildEnv, ChildId, CliCommand, CliError, CliStatus, ExitInfo, Supervisor};
use crate::settings::SecretValue;

pub use random::{base64url, generate_credential};
pub use snippets::{Snippets, snippets};

/// The user name of the credential the app generates. Every served surface
/// shares one Basic-auth credential (`relate serve --help`).
pub const SERVE_USER: &str = "relatitor";

/// The variable `relate serve` reads its credential from, as `USER:PASSWORD`,
/// when `--auth` is not given (`relate serve --help`; ADR-0053).
pub const AUTH_VARIABLE: &str = "RELATE_AUTH";

/// The loopback address every surface binds to (ADR-0040).
pub const LOOPBACK: Ipv4Addr = Ipv4Addr::LOCALHOST;

/// What snippets and the shown command carry in place of the credential.
pub const CREDENTIAL_PLACEHOLDER: &str = "<credential>";

/// How long the panel waits for every port to answer before it says the
/// server is not answering yet. It keeps waiting after that (provisional).
pub const READY_TIMEOUT: Duration = Duration::from_secs(15);

/// How long one readiness probe may take to connect.
pub const PROBE_TIMEOUT: Duration = Duration::from_millis(250);

/// The lowest port the panel accepts: below it a port needs privileges.
pub const MIN_PORT: u16 = 1024;

/// The database name the served HTTP and Bolt surfaces answer to. Relate 1.6.0
/// serves the store as `neo4j`, whatever its path (checked by hand: `GET /`
/// names `/db/{databaseName}/query/v2`, and only `neo4j` is found).
pub const SERVED_DATABASE: &str = "neo4j";

/// A surface `relate serve` can host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Surface {
    Bolt,
    Http,
    Mcp,
}

impl Surface {
    /// Every surface, in the order the panel shows them.
    pub const ALL: [Surface; 3] = [Surface::Bolt, Surface::Http, Surface::Mcp];

    /// Its name on screen.
    pub fn label(self) -> &'static str {
        match self {
            Self::Bolt => "Bolt",
            Self::Http => "HTTP",
            Self::Mcp => "MCP",
        }
    }

    /// Its `relate serve` flag.
    pub fn flag(self) -> &'static str {
        match self {
            Self::Bolt => "--bolt",
            Self::Http => "--http",
            Self::Mcp => "--mcp",
        }
    }

    /// The port suggested first, before it is moved to a free one
    /// (provisional): Neo4j's Bolt and HTTP ports, and the next for MCP.
    pub fn default_port(self) -> u16 {
        match self {
            Self::Bolt => 7687,
            Self::Http => 7474,
            Self::Mcp => 7475,
        }
    }

    /// Its start-word name: `bolt`, `http` or `mcp`.
    pub fn word(self) -> &'static str {
        match self {
            Self::Bolt => "bolt",
            Self::Http => "http",
            Self::Mcp => "mcp",
        }
    }

    /// The surface a start word names, in any case.
    pub fn from_word(word: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|s| s.word().eq_ignore_ascii_case(word.trim()))
    }
}

/// Where the surfaces bind. Only loopback is offered (ADR-0040; another host
/// is out of scope for issue #332).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ServeHost {
    #[default]
    Loopback,
}

impl ServeHost {
    /// The value of `--host`.
    pub fn address(self) -> &'static str {
        match self {
            Self::Loopback => "127.0.0.1",
        }
    }
}

/// Whether the served store can be written through the surfaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ServeMode {
    /// `--read-only`: no writer lease, every write fails, and the app's own
    /// sessions keep working (ADR-0040).
    #[default]
    ReadOnly,
    /// No `--read-only`: the child holds the writer lease (ADR-0054).
    ReadWrite,
}

impl ServeMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::ReadOnly => "Read-only",
            Self::ReadWrite => "Read-write",
        }
    }
}

/// How the surfaces authenticate. The panel always uses a credential; `None`
/// is modelled only so [`validate`] can refuse it beyond loopback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServeAuth {
    /// The app's generated credential, given in `RELATE_AUTH`.
    Credential,
    /// `--auth none`. Never offered by the panel.
    None,
}

/// What `relate serve` is to be started with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServePlan {
    pub database: PathBuf,
    pub host: ServeHost,
    pub bolt: Option<u16>,
    pub http: Option<u16>,
    pub mcp: Option<u16>,
    pub mode: ServeMode,
}

impl ServePlan {
    /// A read-only plan for `database` with no surface on.
    pub fn new(database: impl Into<PathBuf>) -> Self {
        Self {
            database: database.into(),
            host: ServeHost::Loopback,
            bolt: None,
            http: None,
            mcp: None,
            mode: ServeMode::ReadOnly,
        }
    }

    /// The port of `surface`, when it is on.
    pub fn port(&self, surface: Surface) -> Option<u16> {
        match surface {
            Surface::Bolt => self.bolt,
            Surface::Http => self.http,
            Surface::Mcp => self.mcp,
        }
    }

    /// Turns `surface` on with `port`, or off with `None`.
    pub fn set_port(&mut self, surface: Surface, port: Option<u16>) {
        match surface {
            Surface::Bolt => self.bolt = port,
            Surface::Http => self.http = port,
            Surface::Mcp => self.mcp = port,
        }
    }

    /// The surfaces that are on, with their ports, in panel order.
    pub fn enabled(&self) -> Vec<(Surface, u16)> {
        Surface::ALL
            .into_iter()
            .filter_map(|s| self.port(s).map(|p| (s, p)))
            .collect()
    }

    /// The loopback addresses that must accept a connection before the server
    /// counts as up.
    pub fn probe_addresses(&self) -> Vec<SocketAddr> {
        self.enabled()
            .into_iter()
            .map(|(_, port)| SocketAddr::new(IpAddr::V4(LOOPBACK), port))
            .collect()
    }

    /// The ports that are on, as `7474, 7687`, in panel order.
    pub fn ports_words(&self) -> String {
        self.enabled()
            .iter()
            .map(|(s, p)| format!("{} {p}", s.label()))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// Why a plan cannot be started. Each says what to change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServeError {
    /// No surface is on.
    NoSurface,
    /// A port is below [`MIN_PORT`] (0 included).
    PortOutOfRange { surface: Surface, port: u16 },
    /// Two surfaces have the same port.
    PortsClash {
        first: Surface,
        second: Surface,
        port: u16,
    },
    /// Unauthenticated serving to a host that is not loopback (ADR-0040).
    UnauthenticatedBeyondLoopback { host: String },
    /// A host that is not loopback. This app binds loopback only (provisional;
    /// another host is out of scope for issue #332).
    NotLoopback { host: String },
    /// The host is not an address or `localhost`.
    BadHost { host: String },
    /// Read-write serving of a `.rl` file: the app cannot follow a `.rl`
    /// while its writer has it open (ADR-0006, ADR-0054; provisional).
    ReadWriteNeedsDirectory,
}

impl fmt::Display for ServeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSurface => f.write_str("Turn on at least one of Bolt, HTTP and MCP."),
            Self::PortOutOfRange { surface, port } => write!(
                f,
                "The {} port {port} is not between {MIN_PORT} and 65535.",
                surface.label()
            ),
            Self::PortsClash {
                first,
                second,
                port,
            } => write!(
                f,
                "{} and {} both use port {port}; give each its own.",
                first.label(),
                second.label()
            ),
            Self::UnauthenticatedBeyondLoopback { host } => write!(
                f,
                "Serving without authentication on {host} is refused: unauthenticated \
                 serving never leaves loopback (127.0.0.1). Nothing was started."
            ),
            Self::NotLoopback { host } => write!(
                f,
                "Serving on {host} is not offered: this app binds 127.0.0.1 only."
            ),
            Self::BadHost { host } => write!(f, "{host:?} is not a host address."),
            Self::ReadWriteNeedsDirectory => f.write_str(
                "Read-write serving needs a directory store. While serve holds a .rl \
                 file for writing, the app cannot read or follow it, so a .rl file is \
                 served read-only.",
            ),
        }
    }
}

impl std::error::Error for ServeError {}

/// Whether `host` names the loopback interface: `localhost`, or an IPv4 or
/// IPv6 loopback address. Anything else, `0.0.0.0` included, is not.
pub fn is_loopback(host: &str) -> Result<bool, ServeError> {
    let host = host.trim();
    if host.eq_ignore_ascii_case("localhost") {
        return Ok(true);
    }
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    bare.parse::<IpAddr>()
        .map(|ip| ip.is_loopback())
        .map_err(|_| ServeError::BadHost {
            host: host.to_owned(),
        })
}

/// Checks `plan` before anything is bound, with the host as it would be given
/// (`host_text`) and how it would authenticate (`auth`). The panel passes the
/// plan's own host and [`ServeAuth::Credential`]; the other values exist so
/// the refusals are tested (ADR-0040).
pub fn validate(plan: &ServePlan, host_text: &str, auth: &ServeAuth) -> Result<(), ServeError> {
    let loopback = is_loopback(host_text)?;
    if !loopback {
        let host = host_text.trim().to_owned();
        return Err(match auth {
            ServeAuth::None => ServeError::UnauthenticatedBeyondLoopback { host },
            ServeAuth::Credential => ServeError::NotLoopback { host },
        });
    }
    let enabled = plan.enabled();
    if enabled.is_empty() {
        return Err(ServeError::NoSurface);
    }
    for (surface, port) in &enabled {
        if *port < MIN_PORT {
            return Err(ServeError::PortOutOfRange {
                surface: *surface,
                port: *port,
            });
        }
    }
    for (at, (first, port)) in enabled.iter().enumerate() {
        if let Some((second, _)) = enabled[at + 1..].iter().find(|(_, p)| p == port) {
            return Err(ServeError::PortsClash {
                first: *first,
                second: *second,
                port: *port,
            });
        }
    }
    if plan.mode == ServeMode::ReadWrite && is_single_file(&plan.database) {
        return Err(ServeError::ReadWriteNeedsDirectory);
    }
    Ok(())
}

/// Whether `path` names a single-file store, as the engine infers it: a `.rl`
/// suffix (or the legacy `.cl`).
fn is_single_file(path: &Path) -> bool {
    crate::operate::clone::TargetForm::of(path) == crate::operate::clone::TargetForm::Bundle
}

/// The `relate serve` command for `plan`:
/// `serve --database <path> --host 127.0.0.1 [--bolt P] [--http P] [--mcp P]
/// [--read-only]`, each value its own argument, with `RELATE_AUTH` set to
/// `relatitor:<credential>` in the child's environment only (ADR-0053). Its
/// [`CliCommand::shown`] names `RELATE_AUTH=<secret>`, never the value.
pub fn command(plan: &ServePlan, credential: &SecretValue) -> CliCommand {
    let mut command = CliCommand::new()
        .arg("serve")
        .arg("--database")
        .arg(plan.database.as_os_str())
        .arg("--host")
        .arg(plan.host.address());
    for (surface, port) in plan.enabled() {
        command = command.arg(surface.flag()).arg(port.to_string());
    }
    if plan.mode == ServeMode::ReadOnly {
        command = command.arg("--read-only");
    }
    let mut env = ChildEnv::new();
    env.set_secret(
        AUTH_VARIABLE,
        SecretValue::new(format!("{SERVE_USER}:{}", credential.expose())),
    );
    // The child could print the password alone, without the user name.
    env.redact_also(credential.clone());
    command.env(&env)
}

/// Whether `port` can be bound on loopback now. It binds 127.0.0.1:`port` and
/// lets it go at once.
pub fn port_is_free(port: u16) -> bool {
    port != 0 && TcpListener::bind((LOOPBACK, port)).is_ok()
}

/// `start`, or the next port after it that is free on loopback and not in
/// `taken`; `start` itself when none is found in the next 100.
pub fn next_free_port(start: u16, taken: &[u16]) -> u16 {
    (0..100u16)
        .filter_map(|step| start.checked_add(step))
        .find(|port| !taken.contains(port) && port_is_free(*port))
        .unwrap_or(start)
}

/// The suggested port of every surface: its default, moved to the next free
/// one, each different (provisional).
pub fn suggested_ports() -> [(Surface, u16); 3] {
    let mut taken = Vec::new();
    Surface::ALL.map(|surface| {
        let port = next_free_port(surface.default_port(), &taken);
        taken.push(port);
        (surface, port)
    })
}

/// Whether something accepts a TCP connection at `addr` within `timeout`.
/// Blocking: never call it on the UI thread.
pub fn probe(addr: SocketAddr, timeout: Duration) -> bool {
    TcpStream::connect_timeout(&addr, timeout).is_ok()
}

/// Whether every address of `plan` accepts a connection.
pub fn all_answer(plan: &ServePlan, timeout: Duration) -> bool {
    plan.probe_addresses()
        .into_iter()
        .all(|addr| probe(addr, timeout))
}

/// What the panel offers with the CLI as it is (provisional, issue #324):
/// nothing without a CLI of a readable version; read-only serving only when
/// its version is not the engine's, since another version could write
/// another format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliOffer {
    /// Read-only and read-write serving.
    Both,
    /// Read-only serving only.
    ReadOnlyOnly,
    /// No serving.
    Nothing,
}

/// What the panel offers for `status`.
pub fn cli_offer(status: &CliStatus) -> CliOffer {
    match status {
        CliStatus::Ready { .. } => CliOffer::Both,
        CliStatus::Mismatch { .. } => CliOffer::ReadOnlyOnly,
        CliStatus::Missing | CliStatus::Unreadable { .. } => CliOffer::Nothing,
    }
}

/// The program of `status`, when the CLI was found and answered.
pub fn cli_program(status: &CliStatus) -> Option<&Path> {
    match status {
        CliStatus::Ready { program, .. } | CliStatus::Mismatch { program, .. } => Some(program),
        CliStatus::Missing | CliStatus::Unreadable { .. } => None,
    }
}

/// The CLI on `PATH` or in the usual install folders
/// ([`find_relate`](crate::cli::find_relate)), checked against the engine's version. Runs
/// `relate --version --json`, so call it off the UI thread.
pub fn find_and_check() -> CliStatus {
    match crate::cli::find_relate() {
        Some(program) => crate::cli::check(&program),
        None => CliStatus::Missing,
    }
}

/// The long-running children the Serve panel starts, behind a trait so app
/// tests use a fake and never start a real `relate` (ADR-0046). The
/// implementation is [`Supervisor`].
pub trait ServeProcess: Send + Sync {
    /// Starts `cmd` with `program` and keeps the child.
    fn start(&self, program: &Path, cmd: &CliCommand) -> Result<ChildId, CliError>;
    /// Whether child `id` is still running.
    fn is_running(&self, id: ChildId) -> bool;
    /// The child's output lines read since the last call, every secret redacted.
    fn take_output_lines(&self, id: ChildId) -> Vec<String>;
    /// Stops child `id`, giving it `grace` to end cleanly, and reaps it.
    fn stop(&self, id: ChildId, grace: Duration) -> Option<ExitInfo>;
    /// Stops every child. For the app's quit path.
    fn stop_all(&self, grace: Duration);
}

impl ServeProcess for Supervisor {
    fn start(&self, program: &Path, cmd: &CliCommand) -> Result<ChildId, CliError> {
        Supervisor::start(self, program, cmd)
    }

    fn is_running(&self, id: ChildId) -> bool {
        Supervisor::is_running(self, id)
    }

    fn take_output_lines(&self, id: ChildId) -> Vec<String> {
        Supervisor::take_output_lines(self, id)
    }

    fn stop(&self, id: ChildId, grace: Duration) -> Option<ExitInfo> {
        Supervisor::stop(self, id, grace)
    }

    fn stop_all(&self, grace: Duration) {
        Supervisor::stop_all(self, grace)
    }
}

/// How a child that ended reads on screen: `exited with code 1`, `ended by
/// signal 15`, or `ended`.
pub fn exit_words(exit: Option<&ExitInfo>) -> String {
    match exit {
        Some(ExitInfo {
            code: Some(code), ..
        }) => format!("exited with code {code}"),
        Some(ExitInfo {
            signal: Some(signal),
            ..
        }) => format!("ended by signal {signal}"),
        _ => "ended".to_owned(),
    }
}

/// Relate 1.6.0 reports no machine-readable cause for a failed serve.
/// Report the actual exit status and suggest checks without claiming a cause.
pub fn unexpected_exit(exit: Option<&ExitInfo>, mode: ServeMode) -> String {
    let mut why = format!("relate serve ended on its own. It {}.", exit_words(exit));
    if exit.and_then(|e| e.code).is_some_and(|code| code != 0) {
        why.push_str(" Check the log and whether the selected ports are free.");
        if mode == ServeMode::ReadWrite {
            why.push_str(" For read-write serving, also check whether another process holds the writer lease.");
        }
    }
    why
}

/// Skip hints and their indented continuations before taking the last lines,
/// so they cannot crowd a listening address or a failure out of the short
/// log. The original redacted log stays available for display. Never use
/// its text to diagnose why the process exited (ADR-0046).
pub fn short_log(log: &VecDeque<String>, limit: usize) -> Vec<String> {
    let mut in_hint = false;
    let mut lines = Vec::new();
    for line in log {
        let text = line.trim_start();
        in_hint = text.starts_with("hint:") || (in_hint && text != line);
        if !in_hint {
            lines.push(line);
        }
    }
    let skip = lines.len().saturating_sub(limit);
    lines.into_iter().skip(skip).cloned().collect()
}

#[cfg(test)]
mod tests;
