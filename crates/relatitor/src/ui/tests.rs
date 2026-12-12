//! Tests for the components as a set: key scoping (ADR-0010), and the keyboard
//! behaviour the issue asks for, driven through GPUI's headless test platform.

use super::*;
use gpui::Action;

/// A plain key is one pressed without Cmd, Ctrl, Alt or the function key. Shift
/// alone does not make a key a command shortcut.
fn is_plain(binding: &KeyBinding) -> bool {
    binding.keystrokes().iter().any(|keystroke| {
        let modifiers = keystroke.modifiers();
        !(modifiers.control || modifiers.alt || modifiers.platform || modifiers.function)
    })
}

#[test]
fn every_plain_key_is_bound_in_a_component_context() {
    let bindings = key_bindings();
    assert!(bindings.iter().any(is_plain));
    for binding in &bindings {
        if is_plain(binding) {
            assert!(
                binding.predicate().is_some(),
                "{:?} is bound globally; plain keys must be scoped (ADR-0010)",
                binding.action().name()
            );
        }
    }
}

#[test]
fn tab_moves_focus_only_inside_a_focus_scope() {
    let tab = key_bindings()
        .into_iter()
        .find(|binding| binding.action().name() == FocusNext.name())
        .expect("tab is bound");
    assert_eq!(
        tab.predicate().map(|p| p.to_string()).as_deref(),
        Some(FOCUS_SCOPE_CONTEXT)
    );
}
