//! The search field: a text input with a search icon, a shortcut hint while it is
//! empty, and a clear button while it is not. Escape empties it; Enter submits.
//!
//! ```ignore
//! let search = SearchField::build("Search this database", Some("⌘K"), cx);
//! cx.subscribe(&search, |this, field, event: &InputEvent, cx| {
//!     if *event == InputEvent::Changed {
//!         this.filter(field.read(cx).text(), cx);
//!     }
//! })
//! .detach();
//! // In render:
//! div().w(px(380.)).child(search.clone())
//! ```
//!
//! It is a [`TextInput`] configured for searching, so it has the input's states,
//! keys and events.

use gpui::{App, AppContext as _, Entity, SharedString};

use crate::icons::Icon;

use super::text_input::TextInput;

/// Builds search fields.
pub struct SearchField;

impl SearchField {
    /// A search field that shows `placeholder` while empty, and `shortcut` (the
    /// keys that focus it, such as `⌘K`) at its end while empty and not focused.
    pub fn build(
        placeholder: impl Into<SharedString>,
        shortcut: Option<&'static str>,
        cx: &mut App,
    ) -> Entity<TextInput> {
        let placeholder = placeholder.into();
        cx.new(|cx| Self::configure(TextInput::new(cx), placeholder, shortcut))
    }

    /// Makes `input` a search field. Use this to build one inside another
    /// entity's `cx.new`, such as a disabled or previewed field.
    pub fn configure(
        input: TextInput,
        placeholder: impl Into<SharedString>,
        shortcut: Option<&'static str>,
    ) -> TextInput {
        let input = input
            .placeholder(placeholder)
            .leading_icon(Icon::Search)
            .clearable(true);
        match shortcut {
            Some(keys) => input.hint(keys),
            None => input,
        }
    }
}
