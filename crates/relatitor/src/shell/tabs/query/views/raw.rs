//! The Raw view of a result: its JSON (issue #28 builds it).

use gpui::{AnyElement, Context, Window};
use relatitor_core::query::QueryResult;
use relatitor_core::shell::DatabaseId;

use crate::icons::Icon;
use crate::shell::Shell;

/// What the Raw view keeps between frames.
#[derive(Default)]
pub struct RawView {}

/// Database `id` has a new result in `db.result()`.
pub fn on_result(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let _ = (shell, id, cx);
}

pub fn render(
    _shell: &Shell,
    _id: DatabaseId,
    result: &QueryResult,
    _window: &mut Window,
    _cx: &mut Context<Shell>,
) -> AnyElement {
    super::not_built("Raw", Icon::Code, super::result_line(result))
}
