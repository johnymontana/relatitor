//! The Serve panel (issue #332): serve the database showing to other tools
//! over Bolt, HTTP and MCP with `relate serve` (`docs/design/screens.md`,
//! "H. Operate"; ADR-0040, ADR-0046, ADR-0053, ADR-0054).
//!
//! The panel builds a [`ServePlan`] from its switches and port fields, checks
//! it with [`validate`], shows the exact command it runs ([`command`], with
//! the credential named, never shown) and runs it through a
//! [`ServeProcess`], the core's process supervisor. Everything binds to
//! 127.0.0.1; no other host is offered.
//!
//! - **The CLI.** `relate` is found and checked once, off the UI thread, by
//!   the [`CliCheck`] global. Missing or unreadable: Start is off and the
//!   panel says why. Another version: a warning naming both, read-only
//!   serving only (provisional).
//! - **The credential.** One for the whole app ([`SecretKey::ServeCredential`]),
//!   made on the first Start and kept by the [`AppSecrets`] global, the system
//!   keychain. It reaches the child only in `RELATE_AUTH` (ADR-0053). The
//!   panel shows it masked, with Show and Copy, and New credential replaces it.
//!   With no secret store, as in tests, nothing starts.
//! - **Running.** While a child runs, a timer every [`TICK`] takes its output
//!   (redacted by the supervisor) into the log, the last [`KEPT_LOG`] lines,
//!   and checks it still runs. Readiness is a TCP connect to every port, on
//!   the background executor. Past [`READY_TIMEOUT`] the panel says it is not
//!   answering yet and keeps waiting. A child that ends on its own is shown as
//!   failed, with its last lines; it is never restarted.
//! - **Read-write** (ADR-0054). Start asks for confirmation first, naming the
//!   writer lease and the switch to live. Once the server answers, the app
//!   follows the store live and the header says the database is served
//!   read-write. A `.rl` file is refused. On Stop the app keeps following
//!   live; the mode pill switches back.
//! - **Stopping.** Stop, closing the database ([`ServePanels::drop_for`]) and
//!   quitting the app ([`ServePanels::stop_all`]) all end the child.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, AppContext as _, ClipboardItem, Context, Entity, Subscription, Task, Window, div,
    prelude::*, px,
};
use relatitor_core::cli::{ChildId, CliStatus, ExitInfo, SHORT_GRACE, Supervisor};
use relatitor_core::serve::{
    CREDENTIAL_PLACEHOLDER, CliOffer, PROBE_TIMEOUT, READY_TIMEOUT, SERVE_USER, ServeAuth,
    ServeMode, ServePlan, ServeProcess, Surface, all_answer, cli_offer, cli_program, command,
    exit_words, failure_hint, generate_credential, snippets, suggested_ports, validate,
};
use relatitor_core::settings::{SecretKey, SecretValue, Secrets};
use relatitor_core::shell::{DatabaseId, DatabaseTab, OpenState};

use crate::icons::{Icon, icon};
use crate::services::{AppSecrets, CliCheck};
use crate::shell::Shell;
use crate::theme::ActiveTheme;
use crate::typography::{MONO, SMALL};
use crate::ui::button::{Button, ButtonKind};
use crate::ui::section_caption::SectionCaption;
use crate::ui::segmented::{Segment, SegmentedControl};
use crate::ui::switch::Switch;
use crate::ui::text_input::{InputEvent, TextInput};

/// How often a running child's output and state are read.
pub const TICK: Duration = Duration::from_millis(250);

/// How many log lines the panel keeps.
pub const KEPT_LOG: usize = 200;

/// How many lines the short log shows after folding CLI hints.
const SHOWN_LOG: usize = 12;

/// How many of the last lines a failure keeps.
const FAILURE_TAIL: usize = 8;

/// What the panel says when there is no secret store, as in tests.
pub const NO_SECRET_STORE: &str =
    "No secret store is available in this run, so no credential can be kept and nothing starts.";

/// What the panel says when the CLI was not looked for, as in tests.
pub const CLI_NOT_LOOKED_FOR: &str = "The relate CLI was not looked for in this run.";

/// Whether the `relate` CLI was looked for, and what was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliState {
    /// No [`CliCheck`] in this run, as in tests.
    NotLookedFor,
    Checking,
    Known(CliStatus),
}

/// What a panel's server is doing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServeStatus {
    /// Not serving; `last` is how the last child ended, when one was stopped.
    Stopped {
        last: Option<ExitInfo>,
    },
    /// Started, not yet answering on every port.
    Starting {
        since: Instant,
    },
    /// Every port answers.
    Running {
        since: Instant,
    },
    Stopping,
    /// It did not start, or it ended on its own: why, and its last lines.
    Failed {
        why: String,
        tail: Vec<String>,
    },
}

impl ServeStatus {
    /// Whether a child is, or is about to be, running.
    pub fn is_active(&self) -> bool {
        matches!(
            self,
            Self::Starting { .. } | Self::Running { .. } | Self::Stopping
        )
    }
}

/// The plan of a server that runs, and its child.
pub struct Active {
    pub plan: ServePlan,
    /// The command as shown, with the credential named, not shown.
    pub shown: String,
    pub child: Option<ChildId>,
    probing: bool,
    /// The child was seen ended; its last lines are read on the next tick.
    ended: bool,
    _tasks: Vec<Task<()>>,
}

/// One database's Serve panel.
pub struct ServePanel {
    pub database: PathBuf,
    /// The name an MCP host's config gives the server.
    pub name: String,
    pub ports: [Entity<TextInput>; 3],
    /// Which surfaces are on, in [`Surface::ALL`] order.
    pub on: [bool; 3],
    pub mode: ServeMode,
    pub status: ServeStatus,
    pub active: Option<Active>,
    /// The child's output, redacted, the last [`KEPT_LOG`] lines.
    pub log: VecDeque<String>,
    /// Show every retained line, including the CLI's hints.
    full_log: bool,
    /// Why the last Start did nothing.
    pub notice: Option<String>,
    /// Read-write Start was pressed and waits for confirmation.
    pub confirming: bool,
    /// The credential is shown in clear.
    pub reveal: bool,
    /// Which copy button was pressed last, for its Copied word.
    pub copied: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl ServePanel {
    /// The plan as the panel holds it now, or why a port field cannot be read.
    pub fn plan(&self, cx: &gpui::App) -> Result<ServePlan, String> {
        let mut plan = ServePlan::new(self.database.clone());
        plan.mode = self.mode;
        for (at, surface) in Surface::ALL.into_iter().enumerate() {
            if !self.on[at] {
                continue;
            }
            let text = self.ports[at].read(cx).text().trim().to_owned();
            let port = text.parse::<u16>().map_err(|_| {
                format!(
                    "The {} port {text:?} is not a number from 1024 to 65535.",
                    surface.label()
                )
            })?;
            plan.set_port(surface, Some(port));
        }
        Ok(plan)
    }

    /// Whether the database is served read-write now, or about to be.
    pub fn served_read_write(&self) -> bool {
        self.status.is_active()
            && self
                .active
                .as_ref()
                .is_some_and(|a| a.plan.mode == ServeMode::ReadWrite)
    }

    fn push_lines(&mut self, lines: Vec<String>) -> bool {
        let any = !lines.is_empty();
        for line in lines {
            if self.log.len() == KEPT_LOG {
                self.log.pop_front();
            }
            self.log.push_back(line);
        }
        any
    }

    fn shown_lines(&self) -> Vec<String> {
        match &self.status {
            ServeStatus::Failed { tail, .. } if self.log.is_empty() => tail.clone(),
            _ if self.full_log => self.log.iter().cloned().collect(),
            _ => log_tail(&self.log, SHOWN_LOG),
        }
    }
}

/// Skip hints and their indented continuations before taking the last lines,
/// so they cannot crowd a listening address or a failure out of either tail.
fn log_tail(log: &VecDeque<String>, limit: usize) -> Vec<String> {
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

/// The Serve panel of every open database, and what they share: the process
/// supervisor, the CLI found, and the credential once read.
pub struct ServePanels {
    process: Arc<dyn ServeProcess>,
    pub cli: CliState,
    /// The credential, once read or made in this run. Never shown unless asked.
    credential: Option<SecretValue>,
    by_database: HashMap<DatabaseId, ServePanel>,
}

impl Default for ServePanels {
    fn default() -> Self {
        Self::new()
    }
}

impl ServePanels {
    /// Panels that start children under a new [`Supervisor`].
    pub fn new() -> Self {
        Self::with_process(Arc::new(Supervisor::new()))
    }

    pub fn with_process(process: Arc<dyn ServeProcess>) -> Self {
        Self {
            process,
            cli: CliState::NotLookedFor,
            credential: None,
            by_database: HashMap::new(),
        }
    }

    pub fn get(&self, id: DatabaseId) -> Option<&ServePanel> {
        self.by_database.get(&id)
    }

    pub fn get_mut(&mut self, id: DatabaseId) -> Option<&mut ServePanel> {
        self.by_database.get_mut(&id)
    }

    /// Whether database `id` is served read-write now, for the header.
    pub fn served_read_write(&self, id: DatabaseId) -> bool {
        self.get(id).is_some_and(ServePanel::served_read_write)
    }

    /// Forgets the panel of `id` and stops its child, if one runs, on a thread
    /// of its own, so closing never waits on it. Closing a database ends its
    /// server, and with it any writer lease (ADR-0054).
    pub fn drop_for(&mut self, id: DatabaseId) {
        let Some(panel) = self.by_database.remove(&id) else {
            return;
        };
        if let Some(child) = panel.active.and_then(|active| active.child) {
            let process = Arc::clone(&self.process);
            std::thread::spawn(move || {
                process.stop(child, SHORT_GRACE);
            });
        }
    }

    /// Stops every child, waiting up to [`SHORT_GRACE`] for them to end
    /// cleanly. For the app's quit path (ADR-0040).
    pub fn stop_all(&mut self) {
        self.process.stop_all(SHORT_GRACE);
        for panel in self.by_database.values_mut() {
            if panel.active.take().is_some() {
                panel.status = ServeStatus::Stopped { last: None };
            }
        }
    }

    /// Replaces the process supervisor. Tests use a fake, so no real `relate`
    /// starts.
    #[cfg(test)]
    pub fn set_process(&mut self, process: Arc<dyn ServeProcess>) {
        self.process = process;
    }
}

/// Makes the panel of `id` if it has none, with every surface off and the
/// suggested ports, and looks for the CLI the first time.
pub(super) fn ensure(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    look_for_cli(shell, cx);
    if shell.serve.get(id).is_some() {
        return;
    }
    let Some(db) = shell.route().workspace().get(id) else {
        return;
    };
    let database = db.database().path().to_path_buf();
    let name = db.database().name.clone();
    let suggested = suggested_ports();
    let ports = suggested.map(|(_, port)| {
        let text = port.to_string();
        cx.new(|cx| TextInput::new(cx).mono(true).text_value(&text))
    });
    let subscriptions = ports
        .iter()
        .map(|input| {
            cx.subscribe(input, move |shell, _, event: &InputEvent, cx| {
                if let (InputEvent::Changed, Some(panel)) = (event, shell.serve.get_mut(id)) {
                    panel.notice = None;
                    panel.copied = None;
                    cx.notify();
                }
            })
        })
        .collect();
    shell.serve.by_database.insert(
        id,
        ServePanel {
            database,
            name,
            ports,
            on: [false; 3],
            mode: ServeMode::ReadOnly,
            status: ServeStatus::Stopped { last: None },
            active: None,
            log: VecDeque::new(),
            full_log: false,
            notice: None,
            confirming: false,
            reveal: false,
            copied: None,
            _subscriptions: subscriptions,
        },
    );
}

/// Looks for the CLI once, off the UI thread, when this run can.
fn look_for_cli(shell: &mut Shell, cx: &mut Context<Shell>) {
    if shell.serve.cli != CliState::NotLookedFor {
        return;
    }
    let Some(CliCheck(check)) = cx.try_global::<CliCheck>().cloned() else {
        return;
    };
    shell.serve.cli = CliState::Checking;
    let checking = cx.background_spawn(async move { check() });
    cx.spawn(async move |this, cx| {
        let status = checking.await;
        this.update(cx, |shell, cx| {
            shell.serve.cli = CliState::Known(status);
            cx.notify();
        })
        .ok();
    })
    .detach();
}

/// Turns `surface` of `id` on or off.
pub(super) fn set_on(
    shell: &mut Shell,
    id: DatabaseId,
    surface: Surface,
    on: bool,
    cx: &mut Context<Shell>,
) {
    if let Some(panel) = shell.serve.get_mut(id) {
        let at = surface_index(surface);
        panel.on[at] = on;
        panel.notice = None;
        panel.copied = None;
        cx.notify();
    }
}

/// Turns `surface` of `id` on with `port`.
pub(super) fn set_port(
    shell: &mut Shell,
    id: DatabaseId,
    surface: Surface,
    port: u16,
    cx: &mut Context<Shell>,
) {
    let Some(panel) = shell.serve.get(id) else {
        return;
    };
    let input = panel.ports[surface_index(surface)].clone();
    let text = port.to_string();
    input.update(cx, |input, cx| input.set_text(&text, cx));
    set_on(shell, id, surface, true, cx);
}

pub(super) fn set_mode(
    shell: &mut Shell,
    id: DatabaseId,
    mode: ServeMode,
    cx: &mut Context<Shell>,
) {
    if let Some(panel) = shell.serve.get_mut(id) {
        panel.mode = mode;
        panel.confirming = false;
        panel.notice = None;
        panel.copied = None;
        cx.notify();
    }
}

fn surface_index(surface: Surface) -> usize {
    Surface::ALL
        .iter()
        .position(|s| *s == surface)
        .expect("every surface is in ALL")
}

/// Why `id` cannot start serving now, or the CLI program to start it with.
/// Checks the plan, the CLI and the secret store, in that order.
fn ready_to_start(
    shell: &Shell,
    id: DatabaseId,
    cx: &gpui::App,
) -> Result<(ServePlan, PathBuf), String> {
    let panel = shell.serve.get(id).ok_or("The panel is not ready yet.")?;
    if panel.status.is_active() {
        return Err("It is serving already.".to_owned());
    }
    let open = shell
        .route()
        .workspace()
        .get(id)
        .is_some_and(|db| db.state() == &OpenState::Open);
    if !open {
        return Err("The database is not open.".to_owned());
    }
    let plan = panel.plan(cx)?;
    validate(&plan, plan.host.address(), &ServeAuth::Credential).map_err(|e| e.to_string())?;
    let status = match &shell.serve.cli {
        CliState::NotLookedFor => return Err(CLI_NOT_LOOKED_FOR.to_owned()),
        CliState::Checking => return Err("The relate CLI is still being checked.".to_owned()),
        CliState::Known(status) => status,
    };
    let program = match (cli_offer(status), plan.mode) {
        (CliOffer::Nothing, _) => return Err(status.message()),
        (CliOffer::ReadOnlyOnly, ServeMode::ReadWrite) => {
            return Err(format!(
                "{} Read-write serving is refused with another version, as it could \
                 write another format; read-only serving is allowed.",
                status.message()
            ));
        }
        _ => cli_program(status)
            .map(Path::to_path_buf)
            .ok_or_else(|| status.message())?,
    };
    if cx.try_global::<AppSecrets>().is_none() {
        return Err(NO_SECRET_STORE.to_owned());
    }
    Ok((plan, program))
}

/// The Start button: checks everything, asks for confirmation before
/// read-write serving unless `confirmed`, then starts the child off the UI
/// thread. Returns why nothing started, which the panel also shows.
pub(super) fn start(
    shell: &mut Shell,
    id: DatabaseId,
    confirmed: bool,
    cx: &mut Context<Shell>,
) -> Result<(), String> {
    let (plan, program) = match ready_to_start(shell, id, cx) {
        Ok(ready) => ready,
        Err(why) => {
            if let Some(panel) = shell.serve.get_mut(id) {
                panel.notice = Some(why.clone());
                panel.confirming = false;
                cx.notify();
            }
            return Err(why);
        }
    };
    let Some(panel) = shell.serve.get_mut(id) else {
        return Err("The panel is not ready yet.".to_owned());
    };
    if plan.mode == ServeMode::ReadWrite && !confirmed {
        panel.confirming = true;
        panel.notice = None;
        cx.notify();
        return Err("Read-write serving waits for confirmation.".to_owned());
    }
    let secrets = cx.global::<AppSecrets>().secrets.clone();
    let cached = shell.serve.credential.clone();
    let process = Arc::clone(&shell.serve.process);
    let work = plan.clone();
    let shown = shown_command(&plan, Some(&program));
    let starting = cx.background_spawn(async move {
        let credential = match cached {
            Some(credential) => credential,
            None => credential_from(&*secrets)?,
        };
        let child = process
            .start(&program, &command(&work, &credential))
            .map_err(|err| format!("relate serve did not start: {err}."))?;
        Ok::<_, String>((child, credential))
    });
    let task = cx.spawn(async move |this, cx| {
        let result = starting.await;
        this.update(cx, |shell, cx| started(shell, id, result, cx))
            .ok();
    });
    let Some(panel) = shell.serve.get_mut(id) else {
        return Err("The panel is not ready yet.".to_owned());
    };
    panel.confirming = false;
    panel.notice = None;
    panel.log.clear();
    panel.full_log = false;
    panel.status = ServeStatus::Starting {
        since: Instant::now(),
    };
    panel.active = Some(Active {
        shown,
        plan,
        child: None,
        probing: false,
        ended: false,
        _tasks: vec![task],
    });
    cx.notify();
    Ok(())
}

/// The kept credential, or a new one, stored before it is used.
fn credential_from(secrets: &dyn Secrets) -> Result<SecretValue, String> {
    let unusable = |err: relatitor_core::settings::SecretsError| {
        format!("The credential could not be kept: {err}. Nothing was started.")
    };
    if let Some(credential) = secrets.get(SecretKey::ServeCredential).map_err(unusable)? {
        return Ok(credential);
    }
    let credential = generate_credential();
    secrets
        .set(SecretKey::ServeCredential, &credential)
        .map_err(unusable)?;
    Ok(credential)
}

/// The command as the panel shows it for `plan`: the credential's variable is
/// named, its value never appears. With `program`, the CLI found, its full
/// path is shown in place of the word `relate` (#460).
pub fn shown_command(plan: &ServePlan, program: Option<&Path>) -> String {
    let cmd = command(plan, &SecretValue::new(CREDENTIAL_PLACEHOLDER));
    match program {
        Some(program) => cmd.shown_as(program),
        None => cmd.shown(),
    }
}

/// The child of `id` started, or did not.
fn started(
    shell: &mut Shell,
    id: DatabaseId,
    result: Result<(ChildId, SecretValue), String>,
    cx: &mut Context<Shell>,
) {
    let process = Arc::clone(&shell.serve.process);
    let waiting = shell
        .serve
        .get(id)
        .is_some_and(|p| matches!(p.status, ServeStatus::Starting { .. }) && p.active.is_some());
    match result {
        Ok((child, credential)) => {
            shell.serve.credential = Some(credential);
            if !waiting {
                // Closed or stopped meanwhile: nobody wants it.
                std::thread::spawn(move || {
                    process.stop(child, SHORT_GRACE);
                });
                return;
            }
            let ticker = cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(TICK).await;
                    let more = this
                        .update(cx, |shell, cx| tick(shell, id, cx))
                        .unwrap_or(false);
                    if !more {
                        break;
                    }
                }
            });
            if let Some(active) = shell.serve.get_mut(id).and_then(|p| p.active.as_mut()) {
                active.child = Some(child);
                active._tasks.push(ticker);
            }
        }
        Err(why) => {
            if let Some(panel) = shell.serve.get_mut(id) {
                panel.active = None;
                panel.status = ServeStatus::Failed {
                    why,
                    tail: Vec::new(),
                };
            }
        }
    }
    cx.notify();
}

/// One look at the child of `id`: its output, whether it still runs, and
/// whether it answers yet. Returns whether to look again.
fn tick(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) -> bool {
    let process = Arc::clone(&shell.serve.process);
    let Some(panel) = shell.serve.get_mut(id) else {
        return false;
    };
    let Some(active) = panel.active.as_mut() else {
        return false;
    };
    let Some(child) = active.child else {
        return false;
    };
    let lines = process.take_output_lines(child);
    let running = process.is_running(child);
    let ended_before = active.ended;
    if !running && !ended_before {
        // Read its last lines on the next tick, then reap it.
        active.ended = true;
    }
    let probe = running && matches!(panel.status, ServeStatus::Starting { .. }) && !active.probing;
    let plan = active.plan.clone();
    if probe {
        active.probing = true;
    }
    let mut changed = panel.push_lines(lines);
    if !running && ended_before {
        let exit = process.stop(child, Duration::ZERO);
        let tail = log_tail(&panel.log, FAILURE_TAIL);
        let mut why = format!(
            "relate serve ended on its own: it {}.",
            exit_words(exit.as_ref())
        );
        if let Some(hint) = failure_hint(&tail) {
            why.push(' ');
            why.push_str(hint);
        }
        panel.status = ServeStatus::Failed { why, tail };
        panel.active = None;
        cx.notify();
        return false;
    }
    if probe {
        let probing = cx.background_spawn(async move { all_answer(&plan, PROBE_TIMEOUT) });
        let task = cx.spawn(async move |this, cx| {
            let answering = probing.await;
            this.update(cx, |shell, cx| answered(shell, id, child, answering, cx))
                .ok();
        });
        if let Some(active) = shell.serve.get_mut(id).and_then(|p| p.active.as_mut()) {
            active._tasks.push(task);
        }
    }
    // While it starts, the words change when it has waited too long.
    if let Some(panel) = shell.serve.get(id)
        && matches!(panel.status, ServeStatus::Starting { .. })
    {
        changed = true;
    }
    if changed {
        cx.notify();
    }
    true
}

/// A readiness probe of child `child` of `id` came back.
fn answered(
    shell: &mut Shell,
    id: DatabaseId,
    child: ChildId,
    answering: bool,
    cx: &mut Context<Shell>,
) {
    let Some(panel) = shell.serve.get_mut(id) else {
        return;
    };
    let Some(active) = panel.active.as_mut().filter(|a| a.child == Some(child)) else {
        return;
    };
    active.probing = false;
    if !answering || !matches!(panel.status, ServeStatus::Starting { .. }) {
        return;
    }
    let read_write = active.plan.mode == ServeMode::ReadWrite;
    panel.status = ServeStatus::Running {
        since: Instant::now(),
    };
    // ADR-0054: the child holds the lease; the app follows its writer live.
    if read_write {
        shell.follow_live(id, cx);
    }
    cx.notify();
}

/// The Stop button: ends the child of `id`, off the UI thread. Returns
/// whether a stop began.
pub(super) fn stop(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) -> bool {
    let process = Arc::clone(&shell.serve.process);
    let Some(panel) = shell.serve.get_mut(id) else {
        return false;
    };
    let Some(child) = panel.active.as_mut().and_then(|a| a.child.take()) else {
        return false;
    };
    panel.status = ServeStatus::Stopping;
    let stopping = cx.background_spawn(async move {
        let lines = process.take_output_lines(child);
        let exit = process.stop(child, SHORT_GRACE);
        (lines, exit)
    });
    cx.spawn(async move |this, cx| {
        let (lines, exit) = stopping.await;
        this.update(cx, |shell, cx| {
            if let Some(panel) = shell.serve.get_mut(id) {
                panel.push_lines(lines);
                panel.active = None;
                panel.status = ServeStatus::Stopped { last: exit };
                cx.notify();
            }
        })
        .ok();
    })
    .detach();
    cx.notify();
    true
}

/// Runs `then` with the credential, reading it from the secret store first,
/// off the UI thread, if this run has not read it yet. Says so on the panel
/// when there is none yet or no store.
fn with_credential(
    shell: &mut Shell,
    id: DatabaseId,
    cx: &mut Context<Shell>,
    then: impl FnOnce(&mut Shell, SecretValue, &mut Context<Shell>) + 'static,
) {
    if let Some(credential) = shell.serve.credential.clone() {
        then(shell, credential, cx);
        return;
    }
    let Some(secrets) = cx.try_global::<AppSecrets>().map(|s| s.secrets.clone()) else {
        if let Some(panel) = shell.serve.get_mut(id) {
            panel.notice = Some(NO_SECRET_STORE.to_owned());
            cx.notify();
        }
        return;
    };
    let reading = cx.background_spawn(async move { secrets.get(SecretKey::ServeCredential) });
    cx.spawn(async move |this, cx| {
        let read = reading.await;
        this.update(cx, |shell, cx| match read {
            Ok(Some(credential)) => {
                shell.serve.credential = Some(credential.clone());
                then(shell, credential, cx);
            }
            Ok(None) => {
                if let Some(panel) = shell.serve.get_mut(id) {
                    panel.notice = Some(
                        "No credential yet: one is made when serving first starts.".to_owned(),
                    );
                    cx.notify();
                }
            }
            Err(err) => {
                if let Some(panel) = shell.serve.get_mut(id) {
                    panel.notice = Some(format!("The credential could not be read: {err}."));
                    cx.notify();
                }
            }
        })
        .ok();
    })
    .detach();
}

/// Makes a new credential and keeps it, replacing the old one, off the UI
/// thread. A server that runs keeps the old one until it is started again.
fn new_credential(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(secrets) = cx.try_global::<AppSecrets>().map(|s| s.secrets.clone()) else {
        if let Some(panel) = shell.serve.get_mut(id) {
            panel.notice = Some(NO_SECRET_STORE.to_owned());
            cx.notify();
        }
        return;
    };
    let making = cx.background_spawn(async move {
        let credential = generate_credential();
        secrets
            .set(SecretKey::ServeCredential, &credential)
            .map(|()| credential)
    });
    cx.spawn(async move |this, cx| {
        let made = making.await;
        this.update(cx, |shell, cx| {
            let serving = shell.serve.get(id).is_some_and(|p| p.status.is_active());
            let words = match made {
                Ok(credential) => {
                    shell.serve.credential = Some(credential);
                    serving.then(|| {
                        "A new credential is kept. The server running still takes the old one \
                         until it is started again."
                            .to_owned()
                    })
                }
                Err(err) => Some(format!("No new credential was kept: {err}.")),
            };
            if let Some(panel) = shell.serve.get_mut(id) {
                panel.notice = words;
                panel.copied = None;
            }
            cx.notify();
        })
        .ok();
    })
    .detach();
}

/// The status line's icon, colour role name and words, for `status` and the
/// plan that runs. `now` is when it is drawn.
pub fn status_words(
    status: &ServeStatus,
    plan: Option<&ServePlan>,
    now: Instant,
) -> (Icon, StatusTone, String) {
    let ports = plan.map(ServePlan::ports_words).unwrap_or_default();
    match status {
        ServeStatus::Stopped { last: None } => {
            (Icon::Server, StatusTone::Muted, "Not serving.".to_owned())
        }
        ServeStatus::Stopped { last: Some(exit) } => (
            Icon::Server,
            StatusTone::Muted,
            format!("Stopped: relate serve {}.", exit_words(Some(exit))),
        ),
        ServeStatus::Starting { since }
            if now.saturating_duration_since(*since) >= READY_TIMEOUT =>
        {
            (
                Icon::Warning,
                StatusTone::Warn,
                format!(
                    "Started, but not answering yet on 127.0.0.1 ({ports}) after {} s. Still waiting.",
                    READY_TIMEOUT.as_secs()
                ),
            )
        }
        ServeStatus::Starting { .. } => (
            Icon::Clock,
            StatusTone::Muted,
            format!("Starting on 127.0.0.1 ({ports})…"),
        ),
        ServeStatus::Running { .. } => (
            Icon::Check,
            StatusTone::Ok,
            format!("Serving on 127.0.0.1 ({ports})."),
        ),
        ServeStatus::Stopping => (Icon::Clock, StatusTone::Muted, "Stopping…".to_owned()),
        ServeStatus::Failed { why, .. } => (Icon::Error, StatusTone::Danger, why.clone()),
    }
}

/// The colour role of a status line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusTone {
    Muted,
    Ok,
    Warn,
    Danger,
}

impl Shell {
    /// Shows the Operate tab of the database showing, with its Serve panel.
    /// The action `operate.serve` runs it; nothing starts.
    pub(crate) fn show_serve(&mut self, _window: &mut Window, cx: &mut Context<Shell>) {
        let Some(id) = self.route().workspace().active_id() else {
            return;
        };
        self.select_tab(DatabaseTab::Operate, cx);
        if self
            .route()
            .workspace()
            .get(id)
            .is_some_and(|db| db.state() == &OpenState::Open)
        {
            ensure(self, id, cx);
        }
    }

    /// Debug aid for the start word `serve:` and the tests: turns `surface` of
    /// database `id`'s panel on with `port`.
    pub(crate) fn set_serve_port(
        &mut self,
        id: DatabaseId,
        surface: Surface,
        port: u16,
        cx: &mut Context<Shell>,
    ) {
        ensure(self, id, cx);
        set_port(self, id, surface, port, cx);
    }

    /// Debug aid for the start word `serve-start` and the tests: starts
    /// serving database `id` in `mode`, the word standing in for the
    /// read-write confirmation. Returns why it did not start.
    pub(crate) fn start_serving(
        &mut self,
        id: DatabaseId,
        mode: ServeMode,
        cx: &mut Context<Shell>,
    ) -> Result<(), String> {
        ensure(self, id, cx);
        set_mode(self, id, mode, cx);
        start(self, id, true, cx)
    }

    /// Whether the server of `id` answers, has failed or is not running: what
    /// the start word waits for.
    pub(crate) fn serve_settled(&self, id: DatabaseId) -> bool {
        self.serve.get(id).is_none_or(|p| {
            !matches!(
                p.status,
                ServeStatus::Starting { .. } | ServeStatus::Stopping
            )
        })
    }

    /// The status of `id` in words, for the start word to print.
    pub(crate) fn serve_status_words(&self, id: DatabaseId) -> Option<String> {
        let panel = self.serve.get(id)?;
        let plan = panel.active.as_ref().map(|a| &a.plan);
        Some(status_words(&panel.status, plan, Instant::now()).2)
    }

    /// The ports of the server of `id` while it answers, as `7474, 7687`.
    pub(crate) fn serve_running_ports(&self, id: DatabaseId) -> Option<String> {
        let panel = self.serve.get(id)?;
        if !matches!(panel.status, ServeStatus::Running { .. }) {
            return None;
        }
        let plan = &panel.active.as_ref()?.plan;
        Some(
            plan.enabled()
                .iter()
                .map(|(_, port)| port.to_string())
                .collect::<Vec<_>>()
                .join(", "),
        )
    }

    /// Makes the panel of `id` and looks for the CLI, if not done yet; then
    /// whether the CLI check is over (or will never run). The start word
    /// `serve-start` waits for it.
    pub(crate) fn serve_cli_settled(&mut self, id: DatabaseId, cx: &mut Context<Shell>) -> bool {
        ensure(self, id, cx);
        self.serve.cli != CliState::Checking
    }

    /// Debug aid for the start word `serve-stop` and the tests.
    pub(crate) fn stop_serving(&mut self, id: DatabaseId, cx: &mut Context<Shell>) -> bool {
        stop(self, id, cx)
    }
}

/// The Serve panel of database `id`.
pub fn panel(shell: &Shell, id: DatabaseId, cx: &mut Context<Shell>) -> AnyElement {
    let theme = cx.theme().clone();
    let card = || {
        div()
            .debug_selector(|| "serve-panel".into())
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(16.))
            .rounded(px(6.))
            .border_1()
            .border_color(theme.line)
            .bg(theme.raised)
            .child(SectionCaption::new("Serve"))
    };
    let Some(panel) = shell.serve.get(id) else {
        return card().into_any_element();
    };
    let busy = panel.status.is_active();
    let plan = panel.plan(cx);
    let now = Instant::now();

    let intro = SMALL.apply(div()).text_color(theme.muted).child(format!(
        "Serves {} to other tools with relate serve, on 127.0.0.1 only, with a credential \
         the app makes and keeps in the system keychain. Read-only by default, so the \
         app's own sessions keep working. Nothing restarts on failure or at login.",
        panel.database.display()
    ));

    // The CLI, from the runner's check.
    let cli_line = {
        let (mark, colour, words) = match &shell.serve.cli {
            CliState::NotLookedFor => (Icon::Info, theme.muted, CLI_NOT_LOOKED_FOR.to_owned()),
            CliState::Checking => (
                Icon::Clock,
                theme.muted,
                "Looking for the relate CLI…".to_owned(),
            ),
            CliState::Known(status) => match cli_offer(status) {
                CliOffer::Both => (Icon::Check, theme.ok, status.message()),
                CliOffer::ReadOnlyOnly => (
                    Icon::Warning,
                    theme.warn,
                    format!("{} Only read-only serving is offered.", status.message()),
                ),
                CliOffer::Nothing => (Icon::Error, theme.danger, status.message()),
            },
        };
        SMALL
            .apply(div())
            .debug_selector(|| "serve-cli".into())
            .flex()
            .items_start()
            .gap(px(8.))
            .child(div().text_color(colour).child(icon(mark).size(px(14.))))
            .child(div().flex_1().child(words))
    };

    // A row per surface: its switch and its port.
    let entity = cx.entity();
    let surfaces = Surface::ALL.into_iter().enumerate().fold(
        div().flex().flex_wrap().gap(px(16.)),
        |row, (at, surface)| {
            let shell_entity = entity.clone();
            row.child(
                div()
                    .debug_selector(move || format!("serve-surface-{}", surface.word()))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        Switch::new(format!("serve-on-{}", surface.word()), panel.on[at])
                            .label(surface.label())
                            .disabled(busy)
                            .on_change(move |on: &bool, _, cx| {
                                let on = *on;
                                shell_entity
                                    .update(cx, |shell, cx| set_on(shell, id, surface, on, cx));
                            }),
                    )
                    .child(
                        div()
                            .flex_none()
                            .min_w(px(96.))
                            .child(panel.ports[at].clone()),
                    ),
            )
        },
    );

    let modes = SegmentedControl::new("serve-mode")
        .option(Segment::new(ServeMode::ReadOnly.label()).icon(Icon::Lock))
        .option(Segment::new(ServeMode::ReadWrite.label()).icon(Icon::Edit))
        .selected(match panel.mode {
            ServeMode::ReadOnly => 0,
            ServeMode::ReadWrite => 1,
        })
        .on_select(cx.listener(move |shell, at: &usize, _, cx| {
            if !shell.serve.get(id).is_some_and(|p| p.status.is_active()) {
                let mode = if *at == 1 {
                    ServeMode::ReadWrite
                } else {
                    ServeMode::ReadOnly
                };
                set_mode(shell, id, mode, cx);
            }
        }));

    // The command it runs, or runs now, with the CLI found (#460).
    let found = match &shell.serve.cli {
        CliState::Known(status) => cli_program(status),
        CliState::NotLookedFor | CliState::Checking => None,
    };
    let shown = match (&panel.active, &plan) {
        (Some(active), _) => active.shown.clone(),
        (None, Ok(plan)) => shown_command(plan, found),
        (None, Err(_)) => "relate serve …".to_owned(),
    };
    let command_row = copy_row(
        "serve-command".to_owned(),
        div().child(shown.clone()).into_any_element(),
        shown,
        panel.copied.as_deref() == Some("serve-command"),
        id,
        cx,
    );

    let credential_row = credential_row(shell, id, cx);

    let notice = panel.notice.clone().map(|words| {
        SMALL
            .apply(div())
            .debug_selector(|| "serve-notice".into())
            .flex()
            .items_start()
            .gap(px(8.))
            .child(
                div()
                    .text_color(theme.warn)
                    .child(icon(Icon::Warning).size(px(14.))),
            )
            .child(div().flex_1().child(words))
    });

    let confirm = panel.confirming.then(|| {
        div()
            .debug_selector(|| "serve-confirm".into())
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(12.))
            .rounded(px(4.))
            .border_1()
            .border_color(theme.warn)
            .child(
                SMALL
                    .apply(div())
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_color(theme.warn)
                            .child(icon(Icon::Warning).size(px(14.))),
                    )
                    .child(div().flex_1().child(
                        "Serve read-write? relate serve takes this store's writer lease: \
                         tools connected to it can change the data, and no other process \
                         can write until it stops. The app stays read-only and switches to \
                         following the writer live. Stopping serve, closing the database or \
                         quitting the app ends the lease.",
                    )),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(
                        div().debug_selector(|| "serve-confirm-start".into()).child(
                            Button::new("serve-confirm-start", "Start read-write")
                                .kind(ButtonKind::Primary)
                                .icon(Icon::Play)
                                .on_click(cx.listener(move |shell, _, _, cx| {
                                    let _ = start(shell, id, true, cx);
                                })),
                        ),
                    )
                    .child(
                        div()
                            .debug_selector(|| "serve-confirm-cancel".into())
                            .child(Button::new("serve-confirm-cancel", "Cancel").on_click(
                                cx.listener(move |shell, _, _, cx| {
                                    if let Some(panel) = shell.serve.get_mut(id) {
                                        panel.confirming = false;
                                        cx.notify();
                                    }
                                }),
                            )),
                    ),
            )
    });

    let can_stop = panel.active.as_ref().is_some_and(|a| a.child.is_some())
        && !matches!(panel.status, ServeStatus::Stopping);
    let shown_lines = panel.shown_lines();
    let log_toggle = (panel.full_log || shown_lines.len() < panel.log.len()).then(|| {
        let label = if panel.full_log {
            "Show log tail"
        } else {
            "Show full log"
        };
        div().debug_selector(|| "serve-log-toggle".into()).child(
            Button::new("serve-log-toggle", label).on_click(cx.listener(move |shell, _, _, cx| {
                if let Some(panel) = shell.serve.get_mut(id) {
                    panel.full_log = !panel.full_log;
                    cx.notify();
                }
            })),
        )
    });
    let buttons = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(12.))
        .child(
            div().debug_selector(|| "serve-start".into()).child(
                Button::new("serve-start", "Start")
                    .kind(ButtonKind::Primary)
                    .icon(Icon::Play)
                    .disabled(busy || panel.confirming || !cli_allows_start(&shell.serve.cli))
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        let _ = start(shell, id, false, cx);
                    })),
            ),
        )
        .child(
            div().debug_selector(|| "serve-stop".into()).child(
                Button::new("serve-stop", "Stop")
                    .icon(Icon::Stop)
                    .disabled(!can_stop)
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        stop(shell, id, cx);
                    })),
            ),
        )
        .children(log_toggle);

    let (mark, tone, words) =
        status_words(&panel.status, panel.active.as_ref().map(|a| &a.plan), now);
    let colour = match tone {
        StatusTone::Muted => theme.muted,
        StatusTone::Ok => theme.ok,
        StatusTone::Warn => theme.warn,
        StatusTone::Danger => theme.danger,
    };
    let status = SMALL
        .apply(div())
        .debug_selector(move || {
            match tone {
                StatusTone::Ok => "serve-running",
                StatusTone::Danger => "serve-failed",
                _ => "serve-status",
            }
            .into()
        })
        .flex()
        .items_start()
        .gap(px(8.))
        .child(div().text_color(colour).child(icon(mark).size(px(14.))))
        .child(div().flex_1().child(words));

    let log = (!shown_lines.is_empty()).then(|| {
        MONO.apply(div())
            .debug_selector(|| "serve-log".into())
            .flex()
            .flex_col()
            .px(px(8.))
            .py(px(6.))
            .rounded(px(4.))
            .bg(theme.deep)
            .border_1()
            .border_color(theme.line)
            .text_color(theme.muted)
            .children(shown_lines.into_iter().map(|line| div().child(line)))
    });

    // The snippets show while it serves, for the plan that runs.
    let snippet_rows = panel.active.as_ref().map(|active| {
        let all = snippets(&active.plan, &panel.name);
        let rows: Vec<AnyElement> = all
            .entries()
            .into_iter()
            .map(|(title, value)| {
                let key = format!("serve-snippet-{title}");
                let copied = panel.copied.as_deref() == Some(key.as_str());
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(SMALL.apply(div()).text_color(theme.muted).child(title))
                    .child(copy_row(
                        key,
                        div()
                            .children(value.lines().map(|l| div().child(l.to_owned())))
                            .into_any_element(),
                        value.to_owned(),
                        copied,
                        id,
                        cx,
                    ))
                    .into_any_element()
            })
            .collect();
        div()
            .debug_selector(|| "serve-snippets".into())
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(SMALL.apply(div()).text_color(theme.muted).child(format!(
                "To connect. Each carries {CREDENTIAL_PLACEHOLDER} where the credential \
                 goes: copy it from above. The database is served as neo4j."
            )))
            .children(rows)
    });

    card()
        .child(intro)
        .child(cli_line)
        .child(surfaces)
        .child(modes)
        .child(command_row)
        .child(credential_row)
        .children(notice)
        .children(confirm)
        .child(buttons)
        .child(status)
        .children(log)
        .children(snippet_rows)
        .into_any_element()
}

/// Whether the CLI found lets Start be pressed at all.
fn cli_allows_start(cli: &CliState) -> bool {
    matches!(cli, CliState::Known(status) if cli_offer(status) != CliOffer::Nothing)
}

/// A mono box with `shown` in it and a Copy button that copies `text`.
fn copy_row(
    key: String,
    shown: AnyElement,
    text: String,
    copied: bool,
    id: DatabaseId,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let theme = cx.theme().clone();
    let selector = key.clone();
    let copy_selector = format!("{key}-copy");
    div()
        .flex()
        .items_start()
        .gap(px(8.))
        .child(
            MONO.apply(div())
                .debug_selector(move || selector.clone())
                .flex_1()
                .min_w_0()
                .px(px(8.))
                .py(px(6.))
                .rounded(px(4.))
                .bg(theme.deep)
                .border_1()
                .border_color(theme.line)
                .child(shown),
        )
        .child(
            div().debug_selector(move || copy_selector.clone()).child(
                Button::new(
                    gpui::SharedString::from(format!("{key}-copy")),
                    if copied { "Copied" } else { "Copy" },
                )
                .icon(if copied { Icon::Check } else { Icon::Copy })
                .on_click(cx.listener(move |shell, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                    if let Some(panel) = shell.serve.get_mut(id) {
                        panel.copied = Some(key.clone());
                    }
                    cx.notify();
                })),
            ),
        )
}

/// The credential: the user name, the password masked unless shown, and Show,
/// Copy and New credential. The password is read from the secret store only
/// when Show or Copy needs it and this run has not read it yet.
fn credential_row(
    shell: &Shell,
    id: DatabaseId,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let theme = cx.theme().clone();
    let panel = shell.serve.get(id);
    let reveal = panel.is_some_and(|p| p.reveal);
    let copied = panel.and_then(|p| p.copied.as_deref()) == Some("serve-credential");
    let password = match (&shell.serve.credential, reveal) {
        (Some(credential), true) => credential.expose().to_owned(),
        (Some(_), false) => "•".repeat(16),
        (None, _) => "made on the first Start, kept in the system keychain".to_owned(),
    };
    div()
        .debug_selector(|| "serve-credential".into())
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(8.))
        .child(
            SMALL
                .apply(div())
                .text_color(theme.muted)
                .child("Credential"),
        )
        .child(
            MONO.apply(div())
                .debug_selector(|| "serve-credential-value".into())
                .px(px(8.))
                .py(px(4.))
                .rounded(px(4.))
                .bg(theme.deep)
                .border_1()
                .border_color(theme.line)
                .child(format!("{SERVE_USER} : {password}")),
        )
        .child(
            div()
                .debug_selector(|| "serve-credential-show".into())
                .child(
                    Button::new(
                        "serve-credential-show",
                        if reveal { "Hide" } else { "Show" },
                    )
                    .icon(Icon::Eye)
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        let shown = shell.serve.get(id).is_some_and(|p| p.reveal);
                        if shown {
                            if let Some(panel) = shell.serve.get_mut(id) {
                                panel.reveal = false;
                            }
                            cx.notify();
                            return;
                        }
                        with_credential(shell, id, cx, move |shell, _, cx| {
                            if let Some(panel) = shell.serve.get_mut(id) {
                                panel.reveal = true;
                            }
                            cx.notify();
                        });
                    })),
                ),
        )
        .child(
            div()
                .debug_selector(|| "serve-credential-copy".into())
                .child(
                    Button::new(
                        "serve-credential-copy",
                        if copied { "Copied" } else { "Copy" },
                    )
                    .icon(if copied { Icon::Check } else { Icon::Copy })
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        with_credential(shell, id, cx, move |shell, credential, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(
                                credential.expose().to_owned(),
                            ));
                            if let Some(panel) = shell.serve.get_mut(id) {
                                panel.copied = Some("serve-credential".to_owned());
                            }
                            cx.notify();
                        });
                    })),
                ),
        )
        .child(
            div()
                .debug_selector(|| "serve-credential-new".into())
                .child(
                    Button::new("serve-credential-new", "New credential").on_click(
                        cx.listener(move |shell, _, _, cx| new_credential(shell, id, cx)),
                    ),
                ),
        )
}

#[cfg(test)]
mod tests;
