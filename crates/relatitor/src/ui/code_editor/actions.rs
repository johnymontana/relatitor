//! The editor's entries in the action registry (#127): Run, the one editor
//! action that maps to Relate. Its shortcut is a command shortcut, so it is
//! global (ADR-0010). Only the editor handles the action, so it does something
//! only while an editor has the focus; elsewhere it reaches no handler.

use gpui::KeyBinding;

use crate::shell::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError, keys};

use super::RunStatement;

/// Registers the editor's actions. Listed in `shell::registry::PROVIDERS`.
pub fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    r.register(
        ActionEntry::new::<RunStatement>(
            "query.run",
            "Run the statement",
            ActionScope::Database,
            MapsTo::Relate("relate query"),
        )
        .shortcut(
            if cfg!(target_os = "macos") {
                "cmd-enter"
            } else {
                "ctrl-enter"
            },
            None,
            keys("⌘↵", "Ctrl+Enter"),
        ),
    )
}

/// The key bindings of the editor's registered actions alone, for a window
/// that shows an editor without the shell's bindings (the gallery, tests).
pub fn registered_key_bindings() -> Vec<KeyBinding> {
    let mut registry = ActionRegistry::new();
    register_actions(&mut registry).unwrap_or_else(|err| panic!("{err}"));
    registry.key_bindings()
}
