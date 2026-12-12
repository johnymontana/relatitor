//! The editor's entries in the action registry (#127): Run, the one editor
//! action that maps to Relate. Its shortcut is a command shortcut, so it is
//! global (ADR-0010). The editor handles the action while it has the focus; the
//! shell's root also handles it, running the Query tab's statement when the Query
//! tab shows, so that Run works from the command palette wherever the focus was
//! (`shell/palette`). Elsewhere, as in the gallery, it reaches no handler.
//!
//! Show completions (#275) opens the completion list at the cursor. Its keys
//! need the editor's key context (ADR-0010): Ctrl-Space everywhere and, on
//! macOS, where Ctrl-Space often switches input sources, Option-Escape too.
//! Registering them here lists both in the shortcut map.

use gpui::KeyBinding;

use crate::shell::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError, keys};

use super::{CONTEXT, RunStatement, ShowCompletions};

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
    )?;
    // Ctrl-Space first, so it stays the shortcut the palette shows.
    let show_completions = ActionEntry::new::<ShowCompletions>(
        "editor.show_completions",
        "Show completions",
        ActionScope::Database,
        MapsTo::AppOnly,
    )
    .shortcut("ctrl-space", Some(CONTEXT), keys("⌃Space", "Ctrl+Space"));
    r.register(if cfg!(target_os = "macos") {
        show_completions.shortcut("alt-escape", Some(CONTEXT), "⌥⎋")
    } else {
        show_completions
    })
}

/// The key bindings of the editor's registered actions alone, for a window
/// that shows an editor without the shell's bindings (the gallery, tests).
pub fn registered_key_bindings() -> Vec<KeyBinding> {
    let mut registry = ActionRegistry::new();
    register_actions(&mut registry).unwrap_or_else(|err| panic!("{err}"));
    registry.key_bindings()
}
