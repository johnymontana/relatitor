//! The Ask tab: a question in words, answered as Cypher to check and run. M3
//! builds it; until then it is an empty state.

use gpui::{AnyElement, Context, Window};
use relatitor_core::shell::DatabaseTab;

use crate::shell::Shell;

pub fn render(_shell: &Shell, _window: &mut Window, cx: &mut Context<Shell>) -> AnyElement {
    let tab = DatabaseTab::Ask;
    super::placeholder(
        crate::ui::empty_state::EmptyState::new(
            super::tab_icon(tab),
            super::arrives(tab.title(), tab.milestone()),
        )
        .message("Manage the model, API key and data sharing in Settings.")
        .action(crate::shell::provider_settings::setup_button(cx)),
    )
}
