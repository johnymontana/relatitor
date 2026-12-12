//! The Schema tab: property profiles for every label and relationship type. M1
//! builds it; until then it is an empty state.

use gpui::{AnyElement, Context, Window};
use relatitor_core::shell::DatabaseTab;

use crate::shell::Shell;

pub fn render(_shell: &Shell, _window: &mut Window, _cx: &mut Context<Shell>) -> AnyElement {
    super::not_built(DatabaseTab::Schema)
}
