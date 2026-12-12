//! The Query tab: Cypher in, the result out as a graph, a table, a plan or raw
//! JSON. The query workspace is issue #131. Until it lands, the tab shows the
//! database's graph surface when the Query model has nodes (the debug start word
//! `sample` puts the sample graph there), and otherwise an empty state.

use gpui::{AnyElement, Context, Window};
use relatitor_core::shell::DatabaseTab;

use crate::shell::Shell;

pub fn render(shell: &Shell, _window: &mut Window, _cx: &mut Context<Shell>) -> AnyElement {
    super::graph_or(shell, DatabaseTab::Query, || {
        super::not_built(DatabaseTab::Query)
    })
}
