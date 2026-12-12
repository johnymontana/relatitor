//! The Graph view of a result (issue #24 builds it). It draws the database's
//! one graph surface (ADR-0047) when the Query graph has nodes; until #24 turns
//! a result into that graph, only the debug start word `sample` puts one there.

use gpui::{AnyElement, Context, Window};
use relatitor_core::query::QueryResult;
use relatitor_core::shell::{DatabaseId, DatabaseTab};

use crate::icons::Icon;
use crate::shell::Shell;

/// What the Graph view keeps between frames.
#[derive(Default)]
pub struct GraphView {}

/// Database `id` has a new result in `db.result()`. Issue #24 builds the
/// graph model here and calls `shell.set_graph(id, DatabaseTab::Query, ...)`.
pub fn on_result(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let _ = (shell, id, cx);
}

pub fn render(
    shell: &Shell,
    _id: DatabaseId,
    result: &QueryResult,
    _window: &mut Window,
    _cx: &mut Context<Shell>,
) -> AnyElement {
    crate::shell::tabs::graph_or(shell, DatabaseTab::Query, || {
        super::not_built("Graph", Icon::Graph, super::result_line(result))
    })
}
