//! The Query tab's entries in the action registry.
//! The shell handles Run and editor view changes from anywhere in Query.
//! The other actions are handled inside the tab.

use gpui::actions;

use crate::shell::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError, keys};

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
        ToggleEditorWrap,
        ToggleEditorSize,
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
    r.register(
        ActionEntry::new::<ToggleEditorWrap>(
            "query.toggle_wrap",
            "Toggle soft wrap in the Cypher editor",
            ActionScope::Sidebar,
            MapsTo::AppOnly,
        )
        .shortcut(
            keys("cmd-shift-l", "ctrl-shift-l"),
            None,
            keys("⇧⌘L", "Ctrl+Shift+L"),
        ),
    )?;
    r.register(
        ActionEntry::new::<ToggleEditorSize>(
            "query.toggle_editor",
            "Expand or collapse the Cypher editor",
            ActionScope::Sidebar,
            MapsTo::AppOnly,
        )
        .shortcut(
            keys("cmd-shift-e", "ctrl-shift-e"),
            None,
            keys("⇧⌘E", "Ctrl+Shift+E"),
        ),
    )?;
    r.register(ActionEntry::new::<ToggleResultStatement>(
        "query.toggle_result_statement",
        "Show or hide the last successful statement",
        ActionScope::Database,
        MapsTo::AppOnly,
    ))
}
