//! The Ontology tab: the ontology as a graph and as a document. M3 builds it;
//! until then it is an empty state.

use gpui::{AnyElement, Context, Window};
use relatitor_core::shell::DatabaseTab;

use crate::shell::Shell;

pub fn render(_shell: &Shell, _window: &mut Window, _cx: &mut Context<Shell>) -> AnyElement {
    super::not_built(DatabaseTab::Ontology)
}
