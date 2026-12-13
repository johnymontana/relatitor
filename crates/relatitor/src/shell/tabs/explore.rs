//! The Explore tab: lenses over the data. M2 builds it; until then it is an
//! empty state.

use gpui::{AnyElement, Context, Window};
use relatitor_core::shell::DatabaseTab;

use crate::shell::Shell;
use crate::shell::registry::{ActionRegistry, RegistryError};

pub fn render(_shell: &Shell, _window: &mut Window, _cx: &mut Context<Shell>) -> AnyElement {
    super::not_built(DatabaseTab::Explore)
}

/// Registers the Explore tab's actions. Listed in `shell::registry::PROVIDERS`.
/// None yet: issue #42, which builds the tab, fills it.
pub fn register_actions(_registry: &mut ActionRegistry) -> Result<(), RegistryError> {
    Ok(())
}
