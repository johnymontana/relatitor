//! What one database's Query tab keeps: its editor, its runners, its
//! guardrails, its Params rows and what it last said.

use std::time::SystemTime;

use gpui::{AppContext as _, Context, Entity, Subscription};
use relatitor_core::query::{QueryGuardrails, QueryOutput, ResultSummary, RunKind};
use relatitor_core::shell::OpenDatabase;

use super::messages::QueryNotice;
use super::params::ParamsPanel;
use super::views::{ResultView, ResultViews};
use crate::query_runner::{QueryRunner, RunEvent};
use crate::shell::Shell;
use crate::ui::code_editor::{CodeEditor, DiagnosticPresentation, EditorEvent};
use crate::ui::text_input::{InputEvent, TextInput};

/// The statement a new Query tab starts with.
pub const DEFAULT_STATEMENT: &str = "MATCH (n) RETURN n LIMIT 25";

/// How many lines the editor shows before it scrolls.
pub const EDITOR_LINES: usize = 4;

/// Which toolbar pill has its popover open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolbarPopover {
    Timeout,
    SafeMode,
    RowLimit,
    Namespace,
}

/// One database's Query tab. Made the first time the tab shows for an open
/// database, dropped when the database closes.
pub struct QueryTab {
    pub editor: Entity<CodeEditor>,
    pub(super) editor_expanded: bool,
    pub completion: super::editor::Completion,
    /// Runs the statements: Run, Explain and Profile.
    pub runner: Entity<QueryRunner<QueryOutput>>,
    /// Opens the store again for a change of safe mode.
    pub reopen: Entity<QueryRunner<SystemTime>>,
    pub params: ParamsPanel,
    pub guardrails: QueryGuardrails,
    pub namespaces: super::namespace::NamespaceState,
    pub popover: Option<ToolbarPopover>,
    pub notice: Option<QueryNotice>,
    pub view: ResultView,
    #[allow(dead_code)] // Read by the views #24, #25, #27 and #28 build.
    pub views: ResultViews,
    /// Last inputs applied to the Query graph and table chips.
    pub(in crate::shell) applied_style: Option<crate::shell::style::AppliedStyle>,
    pub(super) pending: Option<super::completion::PendingRun>,
    /// Original time and row count, independent of later history or Clear.
    pub(super) result_stamp: String,
    pub(super) show_result_statement: bool,
    pub(super) empty: super::status_line::EmptyReason,
    /// The last result's counts, worked out once when it arrived.
    pub summary: Option<ResultSummary>,
    pub history: super::history::HistoryState,
    /// The sidebar's labels, types and saved statements (issue #34).
    pub sidebar: super::sidebar::SidebarState,
    /// The timeout popover's field for a length not in the presets.
    pub timeout_input: Entity<TextInput>,
    /// The row limit popover's field for a number not in the presets.
    pub row_limit_input: Entity<TextInput>,
    /// Why the value typed in the open popover was refused; the old value
    /// stays.
    pub guardrail_error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl QueryTab {
    /// Keep the draft and historical pins while retiring all active result state.
    pub(super) fn after_commit(&mut self, cx: &mut Context<Shell>) {
        for pin in &mut self.history.pins {
            pin.before_commit = true;
        }
        self.empty = super::status_line::EmptyReason::Committed;
        self.pending = None;
        self.result_stamp.clear();
        self.show_result_statement = false;
        self.summary = None;
        self.notice = None;
        self.editor.update(cx, |editor, cx| {
            editor.set_syntax_error(None, DiagnosticPresentation::InlineSummary, cx)
        });
        self.views = Default::default();
    }

    /// A Query tab for `db`, starting with `guardrails`: the defaults, with
    /// the pills changed for the database in their place (issues #276, #321).
    pub fn new(db: &OpenDatabase, guardrails: QueryGuardrails, cx: &mut Context<Shell>) -> Self {
        let id = db.id();
        let editor = cx.new(|cx| {
            CodeEditor::new(cx)
                .with_text(DEFAULT_STATEMENT)
                .max_lines(EDITOR_LINES)
                .soft_wrap()
        });
        let runner = cx.new(|_| QueryRunner::new());
        let reopen = cx.new(|_| QueryRunner::new());
        let timeout_input = cx.new(|cx| {
            TextInput::new(cx)
                .placeholder("Other: 45 s, 2 min")
                .mono(true)
        });
        let row_limit_input =
            cx.new(|cx| TextInput::new(cx).placeholder("Other: 5,000").mono(true));
        let subscriptions = vec![
            cx.subscribe(
                &editor,
                move |shell, _, event: &EditorEvent, cx| match event {
                    EditorEvent::Run => shell.run_query(id, RunKind::Run, cx),
                    EditorEvent::Changed => shell.refresh_query_params(id, cx),
                },
            ),
            cx.subscribe(&runner, move |shell, _, event: &RunEvent, cx| {
                if *event == RunEvent::Done {
                    shell.on_query_done(id, cx);
                }
                cx.notify();
            }),
            // The elapsed time moves while a statement runs.
            cx.observe(&runner, |_, _, cx| cx.notify()),
            cx.subscribe(&reopen, move |shell, _, event: &RunEvent, cx| {
                if *event == RunEvent::Done {
                    shell.on_reopen_done(id, cx);
                }
                cx.notify();
            }),
            cx.observe(&reopen, |_, _, cx| cx.notify()),
            cx.subscribe(
                &timeout_input,
                move |shell, input, event: &InputEvent, cx| {
                    if *event == InputEvent::Submitted {
                        let text = input.read(cx).text().to_owned();
                        shell.apply_query_timeout_text(id, &text, cx);
                    }
                },
            ),
            cx.subscribe(
                &row_limit_input,
                move |shell, input, event: &InputEvent, cx| {
                    if *event == InputEvent::Submitted {
                        let text = input.read(cx).text().to_owned();
                        shell.apply_query_row_limit_text(id, &text, cx);
                    }
                },
            ),
        ];
        let mut params = ParamsPanel::new();
        let names = relatitor_core::query::parameter_names(DEFAULT_STATEMENT);
        params.sync_names(&names, cx);
        Self {
            editor,
            editor_expanded: false,
            completion: super::editor::Completion::new(db, cx),
            runner,
            reopen,
            params,
            guardrails,
            namespaces: super::namespace::NamespaceState::new(db, cx),
            popover: None,
            notice: None,
            view: ResultView::default(),
            views: ResultViews::default(),
            applied_style: None,
            pending: None,
            result_stamp: String::new(),
            show_result_statement: false,
            empty: super::status_line::EmptyReason::Initial,
            summary: None,
            history: super::history::HistoryState::new(db, cx),
            sidebar: super::sidebar::SidebarState::new(db, cx),
            timeout_input,
            row_limit_input,
            guardrail_error: None,
            _subscriptions: subscriptions,
        }
    }

    /// Whether a statement is running or stopping, or the store is being
    /// opened again.
    pub fn is_busy(&self, cx: &gpui::App) -> bool {
        self.runner.read(cx).is_busy() || self.reopen.read(cx).is_busy()
    }
}
