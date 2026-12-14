//! Shared interface components, so that screens are assembled and not restyled
//! each time (issue #10).
//!
//! One file per component. Each takes its colours from the theme's role tokens
//! (ADR-0016) and its text from the named text styles. Interactive components have
//! hover, pressed, focused and disabled states ([`Interaction`]); the keyboard focus
//! ring shows on every one of them when the focus arrives by keyboard.
//!
//! Every live control is a tab stop with tab index 0, so Tab visits controls in
//! the order they are drawn. GPUI turns Enter or Space on a focused element with a
//! click handler into a click, so buttons, tabs, switches, segments and rows answer
//! the keyboard the same way they answer the pointer.
//!
//! Keys: call [`init`] once at start. Plain keys (Tab, arrows, Escape, Backspace)
//! are bound only inside a component's key context, never globally (ADR-0010), so
//! they cannot fire while another surface, such as the graph page, has the
//! keyboard. A window opts in to Tab and Shift-Tab with [`focus_scope`].
//!
//! The components, and the gallery section that shows each (`--gallery <section>`):
//!
//! | Component | File | Gallery |
//! |---|---|---|
//! | Button: default, primary, danger, icon-only | [`button`] | `buttons` |
//! | Pill: neutral, confirmed, warning, danger; icon or dot | [`pill`] | `pills` |
//! | Tab bar: primary and secondary | [`tab_bar`] | `tabs` |
//! | Text input | [`text_input`] | `inputs` |
//! | Cypher editor: highlighting, find, undo, syntax errors | [`code_editor`] | `editor` |
//! | Search field | [`search_field`] | `inputs` |
//! | Switch | [`switch`] | `toggles` |
//! | Segmented control | [`segmented`] | `toggles` |
//! | Key and value row | [`key_value`] | `rows` |
//! | Section caption | [`section_caption`] | `rows` |
//! | List row with count | [`list_row`] | `rows` |
//! | Tooltip | [`tooltip`] | `overlays` |
//! | Popover | [`popover`] | `overlays` |
//! | Context menu | [`context_menu`] | `overlays` |
//! | Split panel with a draggable divider | [`split_panel`] | `layout` |
//! | Empty state | [`empty_state`] | `layout` |
//! | Inline progress | [`progress`] | `layout` |
//! | Typed value, compact and expanded | [`value_view`] | `values` |
//! | Virtualized list: fixed or measured rows | [`virtual_list`] | `lists` |
//! | Virtualized table: sticky header, column widths | [`virtual_table`] | `lists` |
//! | Map: Web Mercator pan, zoom, fit and data overlays | [`map`] | `map` |
//! | Date picker: month grid shaded by day counts, Day, Week, Month, Range | [`date_picker`] | `date-picker` |

pub mod button;
pub mod code_editor;
pub mod context_menu;
pub mod date_picker;
pub mod empty_state;
pub mod interaction;
pub mod key_value;
pub mod list_row;
pub mod map;
pub mod pill;
pub mod popover;
pub mod progress;
pub mod search_field;
pub mod section_caption;
pub mod segmented;
pub mod split_panel;
pub mod switch;
pub mod tab_bar;
pub(crate) mod text_clipboard;
pub mod text_input;
pub mod tooltip;
pub mod value_view;
pub mod virtual_list;
pub mod virtual_table;

use gpui::{App, InteractiveElement, KeyBinding, actions};

pub use interaction::Interaction;

actions!(
    ui,
    [
        /// Move the keyboard focus to the next control.
        FocusNext,
        /// Move the keyboard focus to the previous control.
        FocusPrevious,
    ]
);

/// The key context of a window, or a part of one, in which Tab and Shift-Tab move
/// the focus between controls. See [`focus_scope`].
pub const FOCUS_SCOPE_CONTEXT: &str = "FocusScope";

/// Every key binding the components use, each scoped to a component's key context
/// (ADR-0010).
pub fn key_bindings() -> Vec<KeyBinding> {
    let mut bindings = vec![
        KeyBinding::new("tab", FocusNext, Some(FOCUS_SCOPE_CONTEXT)),
        KeyBinding::new("shift-tab", FocusPrevious, Some(FOCUS_SCOPE_CONTEXT)),
    ];
    bindings.extend(text_input::key_bindings());
    bindings.extend(code_editor::key_bindings());
    bindings.extend(context_menu::key_bindings());
    bindings.extend(popover::key_bindings());
    bindings.extend(split_panel::key_bindings());
    bindings.extend(virtual_list::key_bindings());
    bindings.extend(date_picker::key_bindings());
    bindings.extend(map::key_bindings());
    bindings
}

/// Binds the components' keys. Call once at start.
pub fn init(cx: &mut App) {
    cx.bind_keys(key_bindings());
}

/// Makes `element` a focus scope: while the focus is inside it, Tab and Shift-Tab
/// move the focus through its controls in the order they are drawn. Put it on the
/// root of a window, which must also track a focus handle so that keys reach it
/// before any control has the focus.
///
/// ```ignore
/// ui::focus_scope(div().track_focus(&self.focus_handle)).child(...)
/// ```
pub fn focus_scope<E: InteractiveElement>(element: E) -> E {
    element
        .key_context(FOCUS_SCOPE_CONTEXT)
        .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
        .on_action(|_: &FocusPrevious, window, cx| window.focus_prev(cx))
}

#[cfg(test)]
mod tests;
