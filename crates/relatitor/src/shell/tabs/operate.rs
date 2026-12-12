//! The Operate tab: serve, back up and convert the database. M2 builds it;
//! until then it is an empty state.

use gpui::{AnyElement, Context, Window};
use relatitor_core::shell::DatabaseTab;

use crate::shell::Shell;
use crate::shell::registry::{ActionRegistry, RegistryError};

pub fn render(_shell: &Shell, _window: &mut Window, _cx: &mut Context<Shell>) -> AnyElement {
    super::not_built(DatabaseTab::Operate)
}

/// Registers the Operate tab's actions. Listed in `shell::registry::PROVIDERS`.
/// None yet: the Operate issues fill it (#332 Serve, #56 Back up and convert).
pub fn register_actions(_registry: &mut ActionRegistry) -> Result<(), RegistryError> {
    Ok(())
}
