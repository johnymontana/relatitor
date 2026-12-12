//! The result views: Graph, Table, Plan and Raw (ADR-0031). This file is the
//! dispatch, fixed by issue #23: each view lives in its own file, built by its
//! own issue (#24 graph, #25 table, #27 plan, #28 raw), and nobody edits this
//! one to add a view's content.
//!
//! When a statement ends, [`on_result`] calls each view's `on_result`, in the
//! order Graph, Table, Plan, Raw. A view reads the result from the core
//! workspace (`db.result()`), keeps what it needs in its own field of
//! [`ResultViews`], and makes its entities there, not while drawing. Then
//! [`render`] draws the view that is selected.

pub(in crate::shell) mod graph;
mod plan;
mod raw;
pub(in crate::shell) mod table;

use gpui::{AnyElement, Context, Window};
use relatitor_core::query::{QueryOutput, QueryResult, ResultSummary, RunKind};
use relatitor_core::shell::DatabaseId;

use crate::icons::Icon;
use crate::shell::Shell;

/// One way to read a result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ResultView {
    #[default]
    Graph,
    Table,
    Plan,
    Raw,
}

impl ResultView {
    /// Every view, in the order the result tab bar shows them.
    pub const ALL: [ResultView; 4] = [
        ResultView::Graph,
        ResultView::Table,
        ResultView::Plan,
        ResultView::Raw,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Graph => "Graph",
            Self::Table => "Table",
            Self::Plan => "Plan",
            Self::Raw => "Raw",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Self::Graph => Icon::Graph,
            Self::Table => Icon::Table,
            Self::Plan => Icon::Plan,
            Self::Raw => Icon::Code,
        }
    }
}

/// The view a new result opens on: the plan for an Explain, the graph when
/// the rows hold nodes, and otherwise the table.
pub fn default_view(result: &QueryResult) -> ResultView {
    match &result.output {
        _ if result.request.kind == RunKind::Explain => ResultView::Plan,
        QueryOutput::Plan(_) => ResultView::Plan,
        QueryOutput::Rows(rows) if ResultSummary::of(rows).nodes > 0 => ResultView::Graph,
        QueryOutput::Rows(_) => ResultView::Table,
    }
}

/// What each view keeps between frames. Each view's issue fills its field.
#[derive(Default)]
#[allow(dead_code)] // Read by the views #24, #25, #27 and #28 build.
pub struct ResultViews {
    pub graph: graph::GraphView,
    pub table: table::TableView,
    pub plan: plan::PlanView,
    pub raw: raw::RawView,
}

/// Tells every view that database `id` has a new result (or failure) in
/// `db.result()`.
pub fn on_result(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    graph::on_result(shell, id, cx);
    table::on_result(shell, id, cx);
    plan::on_result(shell, id, cx);
    raw::on_result(shell, id, cx);
}

/// Draws `view` of `result`.
pub fn render(
    view: ResultView,
    shell: &Shell,
    id: DatabaseId,
    result: &QueryResult,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    match view {
        ResultView::Graph => graph::render(shell, id, result, window, cx),
        ResultView::Table => table::render(shell, id, result, window, cx),
        ResultView::Plan => plan::render(shell, id, result, window, cx),
        ResultView::Raw => raw::render(shell, id, result, window, cx),
    }
}

/// The empty state a view not built yet shows: when it arrives, and one line
/// about the result.
fn not_built(title: &str, icon: Icon, line: String) -> AnyElement {
    crate::shell::pages::placeholder(
        crate::ui::empty_state::EmptyState::new(icon, format!("The {title} view arrives in M1"))
            .message(line),
    )
}

/// One line about a result's rows, or its plan: `52 rows`, `plan with 7
/// operators`.
fn result_line(result: &QueryResult) -> String {
    let rows = result.output.rows().map(|rows| {
        let n = rows.rows.len();
        format!(
            "{} {}",
            relatitor_core::result::group_thousands(n),
            if n == 1 { "row" } else { "rows" }
        )
    });
    let plan = result.output.plan().map(|plan| {
        let n = plan.operators().count();
        format!(
            "plan with {} {}",
            n,
            if n == 1 { "operator" } else { "operators" }
        )
    });
    match (rows, plan) {
        (Some(rows), Some(plan)) => format!("{rows} and a {plan}"),
        (Some(rows), None) => rows,
        (None, Some(plan)) => plan,
        (None, None) => String::new(),
    }
}
