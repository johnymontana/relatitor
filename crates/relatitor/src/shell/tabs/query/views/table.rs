//! The Table view of a result (issue #25 builds it, on a `VirtualTable` made
//! in `on_result`).

use gpui::{AnyElement, Context, Window};
use relatitor_core::query::QueryResult;
use relatitor_core::shell::DatabaseId;

use crate::icons::Icon;
use crate::shell::Shell;

/// What the Table view keeps between frames.
#[derive(Default)]
pub struct TableView {}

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
    super::not_built("Table", Icon::Table, super::result_line(result))
}
