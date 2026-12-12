//! The Overview tab: headline counts, the schema graph, the catalog and
//! findings. The catalog is issue #133. The tab shows the database's graph
//! surface when the Overview model (the schema graph) has nodes, and otherwise an
//! empty state.

use gpui::{AnyElement, Context, Window};
use relatitor_core::shell::DatabaseTab;

use crate::shell::Shell;

pub fn render(shell: &Shell, _window: &mut Window, _cx: &mut Context<Shell>) -> AnyElement {
    super::graph_or(shell, DatabaseTab::Overview, || {
        super::not_built(DatabaseTab::Overview)
    })
}
