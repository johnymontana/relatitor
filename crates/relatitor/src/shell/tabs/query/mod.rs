//! The Query tab (issue #23): Cypher in, run under visible guardrails, the
//! result out as a graph, a table, a plan or raw JSON (ADR-0031, ADR-0048).
//!
//! ```text
//! ┌ toolbar: Run · Explain · Profile · Params   Timeout · Safe mode · Rows · ns ┐
//! │ editor (grows to four rows or expands on request)                           │
//! │ params panel, when open                                                    │
//! │ notice line, when there is something to say                                │
//! │ Graph  Table  Plan  Raw                                                    │
//! │ the selected result view                                                   │
//! └ status line: rows · nodes · relationships · time, and the truncation note ─┘
//! ```
//!
//! Each open database has its own [`QueryTab`], made the first time its Query
//! tab shows ([`prepare`]) and dropped when it closes. A statement runs through
//! the tab's query runner, off the UI thread; Run becomes Stop while it runs,
//! and a second statement is refused, not queued (#156). Everything the
//! statement needs is built in the core: the parameters from the Params rows,
//! the guardrails, the PROFILE keyword (`relatitor_core::query`). The app never
//! builds Cypher, and reads errors by their type, never their text.
//!
//! Safe mode belongs to the session, since changing it opens the store again
//! ([`Shell::set_query_safe_mode`]); every statement runs with the session's
//! current setting, so nothing else reopens it.
//!
//! The history and the pinned results are in [`history`] (#29). The seams for
//! the next issues: the result views in [`views`] (#24, #25, #27, #28),
//! `editor.rs` (completion, #22), `namespace.rs` (#35), and
//! [`Shell::open_in_query`], which loads a statement without running it (the
//! history, the Overview findings).

mod actions;
mod editor;
pub(in crate::shell) mod history;
mod messages;
pub(in crate::shell) mod namespace;
mod params;
mod remembered;
pub(in crate::shell) mod sidebar;
mod state;
mod status_line;
mod toolbar;
pub(in crate::shell) mod views;

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui::{AnyElement, Context, Window, div, prelude::*, px};
use relatitor_core::cypher;
use relatitor_core::explore::scatter;
use relatitor_core::query::{
    self, GuardrailPill, QueryFailure, QueryRequest, QueryResult, ResultSummary, RowLimit, RunKind,
    param_row, parameter_names, params_from_rows, parse_row_limit, parse_timeout,
};
use relatitor_core::result::table::RankedTable;
use relatitor_core::session::{Namespace, Params, Rejection, SessionError};
use relatitor_core::shell::{DatabaseId, DatabaseTab, OpenState, ResultSlot, Scope};

pub use actions::register_actions;
use actions::{ExplainStatement, ProfileStatement, StopStatement, ToggleResultStatement};
pub(in crate::shell) use actions::{ToggleEditorSize, ToggleEditorWrap};
#[allow(unused_imports)] // The next wave's views and tests name these.
pub use messages::QueryNotice;
pub use state::{QueryTab, ToolbarPopover};
#[allow(unused_imports)]
pub use views::ResultView;

use crate::icons::Icon;
use crate::query_runner::{RunState, run_query};
use crate::shell::Shell;
use crate::theme::ActiveTheme;
use crate::ui::code_editor::{EditorHeight, SyntaxError, height_for_lines};
use crate::ui::empty_state::EmptyState;
use crate::ui::tab_bar::{Tab, TabBar, TabBarKind};

/// Resolve the view and column roles from the request that produced these
/// rows. Subsequent editor changes and failed attempts keep this presentation.
struct Presentation {
    view: ResultView,
    summary: Option<ResultSummary>,
    ranked: Option<RankedTable>,
}

impl Presentation {
    fn of(result: &QueryResult) -> Self {
        let rows = result.output.rows();
        let summary = rows.map(ResultSummary::of);
        let ranked = rows.and_then(|rows| scatter::ranked_table(&result.request, rows));
        let view = match (result.request.kind, summary) {
            (RunKind::Explain, _) | (_, None) => ResultView::Plan,
            (_, Some(counts)) if ranked.is_none() && counts.nodes > 0 => ResultView::Graph,
            _ => ResultView::Table,
        };
        Self {
            view,
            summary,
            ranked,
        }
    }
}

/// The Query tab of every open database that has shown it.
#[derive(Default)]
pub struct QueryTabs {
    by_database: HashMap<DatabaseId, QueryTab>,
    /// The guardrail pills saved for each open database, read when it opened
    /// (issue #276): its Query tab starts from them.
    remembered: HashMap<DatabaseId, relatitor_core::settings::DatabaseGuardrails>,
}

impl QueryTabs {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, id: DatabaseId) -> Option<&QueryTab> {
        self.by_database.get(&id)
    }

    pub fn get_mut(&mut self, id: DatabaseId) -> Option<&mut QueryTab> {
        self.by_database.get_mut(&id)
    }

    /// Drops database `id`'s Query tab. Dropping its runner cancels a
    /// statement still running.
    pub fn drop_for(&mut self, id: DatabaseId) {
        self.by_database.remove(&id);
        self.remembered.remove(&id);
    }
}

/// Keep the active database's pending graph edits current even when
/// another tab shows. Only build the editor and sidebar for Query.
pub fn prepare(shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
    if shell.route.scope() != Scope::Database {
        return;
    }
    let Some(db) = shell.route.workspace().active() else {
        return;
    };
    if db.state() != &OpenState::Open {
        return;
    }
    let id = db.id();
    let showing = db.tab() == DatabaseTab::Query;
    if showing {
        editor::sync(shell, id, cx);
        shell.ensure_query_tab(id, cx);
        if let Some(tab) = shell.query.get(id) {
            // Reserve room below the editor for Params and the result.
            let height = if tab.editor_expanded {
                EditorHeight::Fixed(
                    (window.viewport_size().height * 0.21)
                        .max(height_for_lines(state::EDITOR_LINES)),
                )
            } else {
                EditorHeight::MaxLines(state::EDITOR_LINES)
            };
            tab.editor
                .update(cx, |editor, cx| editor.set_height(height, cx));
        }
    }
    views::graph::sync_preview(shell, id, cx);
    if showing {
        views::graph::prepare(shell, id, cx);
        sidebar::prepare(shell, id, cx);
    }
}

/// The Query tab of the database showing. Before its [`QueryTab`] exists it
/// draws the graph surface when the Query graph has nodes, as the debug start
/// word `sample` makes it, and otherwise the empty state.
pub fn render(shell: &Shell, window: &mut Window, cx: &mut Context<Shell>) -> AnyElement {
    let Some((db, tab)) = shell
        .route()
        .workspace()
        .active()
        .and_then(|db| Some((db, shell.query.get(db.id())?)))
    else {
        return super::graph_or(shell, DatabaseTab::Query, || {
            super::not_built(DatabaseTab::Query)
        });
    };
    let id = db.id();
    let theme = cx.theme().clone();
    let shell_entity = cx.entity().downgrade();
    // A pinned result showing takes the main view; no result tab is selected.
    let pinned = tab.history.shown();
    let selected = match pinned {
        Some(_) => usize::MAX,
        None => ResultView::ALL
            .iter()
            .position(|view| *view == tab.view)
            .unwrap_or(0),
    };
    let tab_bar = ResultView::ALL
        .iter()
        .fold(
            TabBar::new("result-tabs", TabBarKind::Secondary),
            |bar, view| bar.tab(Tab::new(view.title()).icon(view.icon())),
        )
        .selected(selected)
        .on_select(move |index, _, cx| {
            if let Some(view) = ResultView::ALL.get(*index).copied() {
                shell_entity
                    .update(cx, |shell, cx| shell.show_result_view(id, view, cx))
                    .ok();
            }
        });
    // Pin sits at the right of the result tabs; the pinned tabs have a row of
    // their own under them, so their times stay readable (issue #310).
    let result_tabs = div()
        .debug_selector(|| "query-result-row".into())
        .flex()
        .items_center()
        .gap(px(8.))
        .child(tab_bar)
        .child(div().flex_1())
        .child(history::pin_button(db, tab, cx));
    let pin_row = history::pin_row(tab, id, cx);
    let strip = status_line::last_result(db, tab, cx);
    let result = match (pinned, db.result(), db.query_failure()) {
        (Some(pin), _, _) => history::pin_view(shell, id, pin, cx),
        (None, ResultSlot::Ready(result), _) => {
            views::render(tab.view, shell, id, result, window, cx)
        }
        (None, ResultSlot::Empty, Some(failure)) => {
            super::graph_or(shell, DatabaseTab::Query, || {
                crate::shell::pages::placeholder(
                    EmptyState::new(
                        Icon::Warning,
                        format!("{} did not complete", failure.request.kind.title()),
                    )
                    .message(if tab.notice.is_some() {
                        "The notice above the result says why."
                    } else {
                        "Check the statement in the editor and run it again."
                    }),
                )
            })
        }
        (None, ResultSlot::Empty, None) if tab.runner.read(cx).is_busy() => {
            super::graph_or(shell, DatabaseTab::Query, || {
                crate::shell::pages::placeholder(
                    EmptyState::new(Icon::Clock, RUNNING_TITLE).message(running_hint()),
                )
            })
        }
        (None, ResultSlot::Empty, None) if shell.edits.stage(id).is_some() => {
            views::graph::render(shell, id, window, cx)
        }
        (None, ResultSlot::Empty, None) => super::graph_or(shell, DatabaseTab::Query, || {
            crate::shell::pages::placeholder(
                EmptyState::new(Icon::Code, "Run a statement to see its result")
                    .message(run_hint()),
            )
        }),
    };
    div()
        .id("query-tab")
        .debug_selector(|| "query-tab".into())
        .size_full()
        .flex()
        .flex_col()
        .min_h_0()
        .map(|this| history::on_actions(this, id, cx))
        .map(|this| sidebar::on_actions(this, id, cx))
        .on_action(cx.listener(move |shell, _: &ExplainStatement, _, cx| {
            shell.run_query(id, RunKind::Explain, cx)
        }))
        .on_action(cx.listener(move |shell, _: &ProfileStatement, _, cx| {
            shell.run_query(id, RunKind::Profile, cx)
        }))
        .on_action(cx.listener(move |shell, _: &StopStatement, _, cx| shell.stop_query(id, cx)))
        .map(|this| namespace::on_actions(this, id, cx))
        .child(toolbar::toolbar(shell, id, tab, cx))
        .child(
            div()
                .debug_selector(|| "query-editor".into())
                .flex_none()
                .bg(theme.raised)
                .border_b_1()
                .border_color(theme.line)
                .child(tab.editor.clone()),
        )
        .when(tab.params.is_open(), |this| {
            this.child(params::panel(id, &tab.params, cx))
        })
        .when_some(tab.notice.as_ref(), |this, notice| {
            this.child(messages::notice_line(notice, &theme))
        })
        .child(
            div()
                .flex_none()
                .px(px(12.))
                .pt(px(6.))
                .bg(theme.ground)
                .child(result_tabs)
                .when_some(pin_row, |this, row| this.child(div().pt(px(4.)).child(row))),
        )
        .when_some(strip, |this, strip| {
            this.on_action(cx.listener(move |shell, _: &ToggleResultStatement, _, cx| {
                shell.toggle_result_statement(id, cx)
            }))
            .child(strip)
        })
        .child(div().flex_1().min_h_0().child(result))
        .child(status_line::render(db, tab, cx))
        .into_any_element()
}

/// The words under the empty result, with Run's keys from the action registry.
fn run_hint() -> String {
    let keys = crate::shell::registry()
        .shortcut_label("query.run")
        .map(|keys| format!(" with {keys}"))
        .unwrap_or_default();
    format!("Run{keys} in the editor, or the Run button. Explain plans it without running it.")
}

/// What the result area says while the first statement runs, in place of
/// the hint to run one (issue #39).
const RUNNING_TITLE: &str = "Running the statement";

/// The words under [`RUNNING_TITLE`], with Stop's keys from the action
/// registry when it has some.
fn running_hint() -> String {
    let keys = crate::shell::registry()
        .shortcut_label("query.stop")
        .map(|keys| format!(" ({keys})"))
        .unwrap_or_default();
    format!("Its result shows here when it ends. Stop{keys} ends it.")
}

/// The parameter rows for `params`, in name order.
fn rows_for(params: &Params) -> Vec<query::ParamRow> {
    params
        .iter()
        .map(|(name, value)| param_row(name, value))
        .collect()
}

impl Shell {
    /// Makes database `id`'s Query tab if it has none, when it is open.
    pub(in crate::shell) fn ensure_query_tab(
        &mut self,
        id: DatabaseId,
        cx: &mut Context<Shell>,
    ) -> bool {
        if self.query.get(id).is_some() {
            return true;
        }
        let guardrails = remembered::initial(self, id, &self.default_guardrails());
        let Some(db) = self
            .route
            .workspace()
            .get(id)
            .filter(|db| db.state() == &OpenState::Open)
        else {
            return false;
        };
        let tab = QueryTab::new(db, guardrails, cx);
        self.query.by_database.insert(id, tab);
        history::load(self, id, cx);
        true
    }

    /// Loads `statement` and `params` into database `id`'s Query tab and shows
    /// it, without running anything. For the history (#29) and the Overview
    /// findings (#18).
    pub fn open_in_query(
        &mut self,
        id: DatabaseId,
        statement: String,
        params: Params,
        cx: &mut Context<Shell>,
    ) {
        self.open_in_query_rows(id, statement, rows_for(&params), cx);
    }

    /// Loads `statement` into database `id`'s Query tab with the Params
    /// panel's `rows` as given, and shows it, without running anything. For
    /// a saved statement kept without its values (#273), whose rows are its
    /// names with no value.
    pub(in crate::shell) fn open_in_query_rows(
        &mut self,
        id: DatabaseId,
        statement: String,
        rows: Vec<query::ParamRow>,
        cx: &mut Context<Shell>,
    ) {
        if !self.ensure_query_tab(id, cx) {
            return;
        }
        if let Some(tab) = self.query.get_mut(id) {
            tab.editor
                .update(cx, |editor, cx| editor.set_text_at_start(&statement, cx));
            tab.params.set_rows(&rows, cx);
            let names = parameter_names(&statement);
            tab.params.sync_names(&names, cx);
            tab.params.set_open(!rows.is_empty() || !names.is_empty());
            tab.notice = None;
            // Retire the discarded statement's diagnostic, keeping any
            // displayed rows and their original request.
            // A running request still needs its inputs in on_query_done.
            if !tab.runner.read(cx).is_busy()
                && let Some(db) = self.route.workspace_mut().get_mut(id)
                && db.query_failure().is_some()
            {
                db.clear_query_failure();
                tab.last_request = match db.result() {
                    ResultSlot::Ready(result) => Some(result.request.clone()),
                    _ => None,
                };
            }
        }
        if self.route.workspace_mut().activate(id) {
            self.route.show_database();
        }
        self.select_tab(DatabaseTab::Query, cx);
    }

    /// Runs, explains or profiles the statement in database `id`'s editor. A
    /// second statement while one runs, or while the store reopens, is refused
    /// with a notice. A parameter with no value is reported and nothing is
    /// sent.
    pub(crate) fn run_query(&mut self, id: DatabaseId, kind: RunKind, cx: &mut Context<Shell>) {
        self.run_query_with_origin(id, kind, None, cx);
    }

    pub(in crate::shell) fn run_ranked_query(
        &mut self,
        id: DatabaseId,
        selection: scatter::RankedSelection,
        cx: &mut Context<Shell>,
    ) {
        self.open_in_query(id, scatter::SHOW_RANKED.into(), selection.params, cx);
        self.run_query_with_origin(id, RunKind::Run, Some(selection.origin), cx);
    }

    fn run_query_with_origin(
        &mut self,
        id: DatabaseId,
        kind: RunKind,
        ranked_origin: Option<scatter::RankedOrigin>,
        cx: &mut Context<Shell>,
    ) {
        let Some(tab) = self.query.get(id) else {
            return;
        };
        let Some(session) = self.route.workspace().get(id).and_then(|db| db.session()) else {
            return;
        };
        if tab.is_busy(cx) {
            self.set_query_notice(id, Some(messages::busy_notice()), cx);
            return;
        }
        let statement = tab.editor.read(cx).text().to_owned();
        if statement.trim().is_empty() {
            self.set_query_notice(id, Some(messages::empty_statement_notice()), cx);
            return;
        }
        let rows = tab.params.to_rows(cx);
        let params = match params_from_rows(&rows) {
            Ok(params) => params,
            Err((at, err)) => {
                let name = rows
                    .get(at)
                    .map(|row| row.clean_name().to_owned())
                    .unwrap_or_default();
                self.set_query_notice(id, Some(messages::bad_param_notice(at, &name, &err)), cx);
                return;
            }
        };
        let request = QueryRequest {
            statement,
            params,
            kind,
            ranked_origin,
            options: tab.guardrails.run_options(),
        };
        if let Err(missing) = query::check(&request) {
            let names = parameter_names(&request.statement);
            if let Some(tab) = self.query.get_mut(id) {
                tab.params.sync_names(&names, cx);
                tab.params.set_open(true);
            }
            self.set_query_notice(id, Some(messages::missing_params_notice(&missing)), cx);
            return;
        }
        let runner = tab.runner.clone();
        let editor = tab.editor.clone();
        let sent = request.clone();
        let started = runner.update(cx, |r, cx| run_query(r, session, sent, cx));
        if started.is_err() {
            self.set_query_notice(id, Some(messages::busy_notice()), cx);
            return;
        }
        self.ask.end_correction(id);
        editor.update(cx, |editor, cx| editor.set_syntax_error(None, cx));
        if let Some(tab) = self.query.get_mut(id) {
            tab.last_request = Some(request);
            tab.cleared_by_commit = false;
            tab.started = Some(Instant::now());
            tab.notice = None;
            tab.popover = None;
        }
        cx.notify();
    }

    /// Asks database `id`'s running statement to stop. The toolbar shows
    /// Stopping until the engine returns.
    pub(crate) fn stop_query(&mut self, id: DatabaseId, cx: &mut Context<Shell>) {
        if let Some(tab) = self.query.get(id) {
            tab.runner.update(cx, |r, cx| r.stop(cx));
        }
    }

    /// Turns safe mode on or off for database `id` by opening its store again,
    /// which refreshes the snapshot (ADR-0048). Refused while a statement
    /// runs.
    pub(crate) fn set_query_safe_mode(
        &mut self,
        id: DatabaseId,
        on: bool,
        cx: &mut Context<Shell>,
    ) {
        let Some(tab) = self.query.get(id) else {
            return;
        };
        let Some(session) = self.route.workspace().get(id).and_then(|db| db.session()) else {
            return;
        };
        if tab.is_busy(cx) {
            self.set_query_notice(id, Some(messages::safe_mode_busy_notice()), cx);
            return;
        }
        if session.safe_mode() == on {
            return;
        }
        let reopen = tab.reopen.clone();
        let started = reopen.update(cx, |r, cx| r.start(cx, || session.set_safe_mode(on)));
        let notice = match started {
            Ok(()) => messages::reopening_notice(on),
            Err(_) => messages::safe_mode_busy_notice(),
        };
        self.set_query_notice(id, Some(notice), cx);
    }

    /// The store of database `id` was opened again, or could not be.
    fn on_reopen_done(&mut self, id: DatabaseId, cx: &mut Context<Shell>) {
        let Some(tab) = self.query.get(id) else {
            return;
        };
        let state = tab.reopen.read(cx).state().clone();
        tab.reopen.update(cx, |r, _| r.take_result());
        let on = self
            .route
            .workspace()
            .get(id)
            .and_then(|db| db.session())
            .is_some_and(|s| s.safe_mode());
        let notice = match state {
            RunState::Finished { .. } => {
                // Safe mode changed: remembered for this database (issues
                // #276, #321).
                remembered::save(self, id, GuardrailPill::SafeMode);
                messages::refreshed_notice(on)
            }
            RunState::Failed(err) => messages::safe_mode_failed_notice(&err),
            RunState::TimedOut { limit } => {
                messages::safe_mode_failed_notice(&SessionError::TimedOut { limit })
            }
            RunState::Cancelled => messages::safe_mode_failed_notice(&SessionError::Cancelled),
            RunState::Idle | RunState::Running { .. } | RunState::Stopping { .. } => return,
        };
        self.set_query_notice(id, Some(notice), cx);
    }

    /// Database `id`'s statement ended: keeps the result or the failure in the
    /// workspace, picks the view, says what went wrong, and tells the views and
    /// the history.
    fn on_query_done(&mut self, id: DatabaseId, cx: &mut Context<Shell>) {
        let Some(tab) = self.query.get_mut(id) else {
            return;
        };
        let (Some(request), Some(started)) = (tab.last_request.clone(), tab.started.take()) else {
            return;
        };
        let state = tab.runner.read(cx).state().clone();
        let output = tab.runner.update(cx, |r, _| r.take_result());
        let snapshot_at = self
            .route
            .workspace()
            .get(id)
            .and_then(|db| db.session())
            .map(|s| s.snapshot_time());

        let outcome: Result<QueryResult, QueryFailure> = match (state, output) {
            (RunState::Finished { took }, Some(output)) => Ok(QueryResult {
                request,
                output,
                took,
                snapshot_at: snapshot_at.unwrap_or_else(std::time::SystemTime::now),
            }),
            (state, _) => Err(QueryFailure {
                request,
                error: match state {
                    RunState::Failed(err) => err,
                    RunState::TimedOut { limit } => SessionError::TimedOut { limit },
                    RunState::Cancelled => SessionError::Cancelled,
                    _ => SessionError::Closed,
                },
                took: started.elapsed(),
            }),
        };

        history::record(self, id, outcome.as_ref(), cx);
        let (Some(db), Some(tab)) = (
            self.route.workspace_mut().get_mut(id),
            self.query.get_mut(id),
        ) else {
            return;
        };
        match outcome {
            Ok(result) => {
                let presentation = Presentation::of(&result);
                tab.view = presentation.view;
                tab.summary = presentation.summary;
                tab.show_result_statement = false;
                tab.notice = None;
                tab.editor
                    .update(cx, |editor, cx| editor.set_syntax_error(None, cx));
                db.set_result(ResultSlot::Ready(Box::new(result)));
                views::on_result(self, id, presentation.ranked, cx);
            }
            Err(failure) => {
                let syntax = match &failure.error {
                    err @ SessionError::Rejected {
                        reason: Rejection::Invalid,
                        message,
                        ..
                    } if tab.editor.read(cx).text() == failure.request.statement => {
                        cypher::error_position(&failure.request.statement, err).map(|position| {
                            SyntaxError {
                                position,
                                message: message.clone(),
                            }
                        })
                    }
                    _ => None,
                };
                // The editor already marks the token and gives the line,
                // column and message. Repeating the caret in proportional
                // text below it would point to a different character (#557).
                tab.notice = syntax
                    .is_none()
                    .then(|| messages::notice_for_failure(&failure.error, failure.request.kind));
                tab.editor
                    .update(cx, |editor, cx| editor.set_syntax_error(syntax, cx));
                db.set_query_failure(failure);
            }
        }
        cx.notify();
    }

    fn set_query_notice(
        &mut self,
        id: DatabaseId,
        notice: Option<QueryNotice>,
        cx: &mut Context<Shell>,
    ) {
        if let Some(tab) = self.query.get_mut(id) {
            tab.notice = notice;
            cx.notify();
        }
    }

    fn update_query_tab(
        &mut self,
        id: DatabaseId,
        cx: &mut Context<Shell>,
        change: impl FnOnce(&mut QueryTab, &mut Context<Shell>),
    ) {
        if let Some(tab) = self.query.get_mut(id) {
            change(tab, cx);
            cx.notify();
        }
    }

    /// The editor of database `id` changed: the Params rows follow its
    /// `$names`.
    fn refresh_query_params(&mut self, id: DatabaseId, cx: &mut Context<Shell>) {
        self.update_query_tab(id, cx, |tab, cx| {
            let names = parameter_names(tab.editor.read(cx).text());
            tab.params.sync_names(&names, cx);
        });
    }

    pub(in crate::shell) fn toggle_query_wrap(&mut self, id: DatabaseId, cx: &mut Context<Shell>) {
        self.update_query_tab(id, cx, |tab, cx| {
            tab.editor.update(cx, |editor, cx| editor.toggle_wrap(cx));
        });
    }

    pub(in crate::shell) fn toggle_editor_size(&mut self, id: DatabaseId, cx: &mut Context<Shell>) {
        self.update_query_tab(id, cx, |tab, _| {
            tab.editor_expanded = !tab.editor_expanded;
        });
    }

    fn toggle_result_statement(&mut self, id: DatabaseId, cx: &mut Context<Shell>) {
        self.update_query_tab(id, cx, |tab, _| {
            tab.show_result_statement = !tab.show_result_statement;
        });
    }

    fn toggle_query_params(&mut self, id: DatabaseId, cx: &mut Context<Shell>) {
        self.update_query_tab(id, cx, |tab, _| {
            let open = !tab.params.is_open();
            tab.params.set_open(open);
        });
    }

    fn add_query_param(&mut self, id: DatabaseId, cx: &mut Context<Shell>) {
        self.update_query_tab(id, cx, |tab, cx| tab.params.add_row(cx));
    }

    fn remove_query_param(&mut self, id: DatabaseId, at: usize, cx: &mut Context<Shell>) {
        self.update_query_tab(id, cx, |tab, _| tab.params.remove_row(at));
    }

    fn set_query_param_kind(
        &mut self,
        id: DatabaseId,
        at: usize,
        kind: query::ParamKind,
        cx: &mut Context<Shell>,
    ) {
        self.update_query_tab(id, cx, |tab, cx| tab.params.set_kind(at, kind, cx));
    }

    pub(in crate::shell) fn query_shows_canvas(&self, id: DatabaseId) -> bool {
        self.query.get(id).is_some_and(|tab| {
            tab.history.shown_pin.is_none()
                && (tab.view == ResultView::Graph
                    || self
                        .route
                        .workspace()
                        .get(id)
                        .is_some_and(|db| matches!(db.result(), ResultSlot::Empty)))
        })
    }

    pub(in crate::shell) fn show_result_view(
        &mut self,
        id: DatabaseId,
        view: ResultView,
        cx: &mut Context<Shell>,
    ) {
        self.update_query_tab(id, cx, |tab, _| {
            tab.view = view;
            tab.history.shown_pin = None;
        });
    }

    pub(in crate::shell) fn toggle_query_popover(
        &mut self,
        id: DatabaseId,
        which: ToolbarPopover,
        cx: &mut Context<Shell>,
    ) {
        self.update_query_tab(id, cx, |tab, _| {
            tab.popover = (tab.popover != Some(which)).then_some(which);
            tab.guardrail_error = None;
        });
    }

    fn close_query_popover(&mut self, id: DatabaseId, cx: &mut Context<Shell>) {
        self.update_query_tab(id, cx, |tab, _| {
            tab.popover = None;
            tab.guardrail_error = None;
        });
    }

    /// Sets database `id`'s statement timeout. The core refuses zero and too
    /// long; the timeout cannot be removed (ADR-0048).
    pub(in crate::shell) fn set_query_timeout(
        &mut self,
        id: DatabaseId,
        timeout: Duration,
        cx: &mut Context<Shell>,
    ) {
        let mut changed = false;
        self.update_query_tab(id, cx, |tab, _| {
            match tab.guardrails.with_timeout(timeout) {
                Ok(guardrails) => {
                    // Picking the timeout already showing records nothing
                    // (issue #321).
                    changed = guardrails.timeout != tab.guardrails.timeout;
                    tab.guardrails = guardrails;
                    tab.guardrail_error = None;
                    tab.popover = None;
                }
                Err(err) => tab.guardrail_error = Some(err.to_string()),
            }
        });
        if changed {
            remembered::save(self, id, GuardrailPill::Timeout);
        }
    }

    /// Reads a timeout typed into the timeout popover. One the core refuses,
    /// such as an empty field, shows why, and the old timeout stays.
    fn apply_query_timeout_text(&mut self, id: DatabaseId, text: &str, cx: &mut Context<Shell>) {
        match parse_timeout(text) {
            Ok(timeout) => self.set_query_timeout(id, timeout, cx),
            Err(err) => self.update_query_tab(id, cx, |tab, _| {
                tab.guardrail_error = Some(err.to_string());
            }),
        }
    }

    /// Sets database `id`'s row limit: the first N rows or all of them. A
    /// display limit only (ADR-0048); the timeout is untouched.
    pub(in crate::shell) fn set_query_row_limit(
        &mut self,
        id: DatabaseId,
        limit: RowLimit,
        cx: &mut Context<Shell>,
    ) {
        let mut changed = false;
        self.update_query_tab(id, cx, |tab, _| {
            match tab.guardrails.with_row_limit(limit) {
                Ok(guardrails) => {
                    // Picking the limit already showing records nothing
                    // (issue #321).
                    changed = guardrails.row_limit != tab.guardrails.row_limit;
                    tab.guardrails = guardrails;
                    tab.guardrail_error = None;
                    tab.popover = None;
                }
                Err(err) => tab.guardrail_error = Some(err.to_string()),
            }
        });
        if changed {
            remembered::save(self, id, GuardrailPill::RowLimit);
        }
    }

    fn apply_query_row_limit_text(&mut self, id: DatabaseId, text: &str, cx: &mut Context<Shell>) {
        match parse_row_limit(text) {
            Ok(n) => self.set_query_row_limit(id, RowLimit::First(n), cx),
            Err(err) => self.update_query_tab(id, cx, |tab, _| {
                tab.guardrail_error = Some(err.to_string());
            }),
        }
    }

    pub(in crate::shell) fn set_query_namespace(
        &mut self,
        id: DatabaseId,
        namespace: Namespace,
        cx: &mut Context<Shell>,
    ) {
        self.update_query_tab(id, cx, |tab, _| {
            tab.guardrails = tab.guardrails.with_namespace(namespace);
            tab.popover = None;
        });
    }

    /// Ask shares the database's current timeout and display limit, including
    /// the remembered choices before Query has been opened.
    pub(in crate::shell) fn ask_guardrails(&self, id: DatabaseId) -> query::QueryGuardrails {
        self.query
            .get(id)
            .map(|tab| tab.guardrails)
            .unwrap_or_else(|| remembered::initial(self, id, &self.default_guardrails()))
    }

    /// Database `id`'s Query tab guardrails, for the tests.
    #[cfg(test)]
    fn query_guardrails(&self, id: DatabaseId) -> Option<query::QueryGuardrails> {
        self.query.get(id).map(|tab| tab.guardrails)
    }
}

#[cfg(test)]
pub(super) mod tests;
