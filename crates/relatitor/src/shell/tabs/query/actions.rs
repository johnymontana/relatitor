//! The Query tab's entries in the action registry.
//! Run (`query.run`) is the editor's ([`crate::ui::code_editor`]). None has a
//! shortcut yet; the shortcut map is issue #36. Each is handled on the Query
//! tab's root element, so it acts on the Query tab showing.

use gpui::actions;

use crate::shell::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError};

actions!(
    query,
    [
        /// Plan the statement without running it: `EXPLAIN`.
        ExplainStatement,
        /// Run the statement and show its plan with what each operator did:
        /// `PROFILE`.
        ProfileStatement,
        /// Stop the running statement through the engine's cancel token.
        StopStatement,
        /// Show or hide the statement that produced the retained result.
        ToggleResultStatement,
    ]
);

/// Registers the Query tab's actions. Listed in `shell::registry::PROVIDERS`.
pub fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    r.register(ActionEntry::new::<ExplainStatement>(
        "query.explain",
        "Explain the statement",
        ActionScope::Database,
        MapsTo::Relate("EXPLAIN"),
    ))?;
    r.register(ActionEntry::new::<ProfileStatement>(
        "query.profile",
        "Profile the statement",
        ActionScope::Database,
        MapsTo::Relate("PROFILE"),
    ))?;
    r.register(ActionEntry::new::<StopStatement>(
        "query.stop",
        "Stop the running statement",
        ActionScope::Database,
        MapsTo::Relate("relate query"),
    ))?;
    r.register(ActionEntry::new::<ToggleResultStatement>(
        "query.toggle_result_statement",
        "Show or hide the last successful statement",
        ActionScope::Database,
        MapsTo::AppOnly,
    ))
}
