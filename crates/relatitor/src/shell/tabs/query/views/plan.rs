//! The Plan view of a result: the operator tree, with each notification and
//! its remedy (issue #27 builds it).

use gpui::{AnyElement, Context, Window};
use relatitor_core::query::QueryResult;
use relatitor_core::shell::DatabaseId;

use crate::icons::Icon;
use crate::shell::Shell;

/// What the Plan view keeps between frames.
#[derive(Default)]
pub struct PlanView {}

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
    let line = if result.output.plan().is_some() {
        super::result_line(result)
    } else {
        "Explain or Profile the statement to see its plan.".to_owned()
    };
    super::not_built("Plan", Icon::Plan, line)
}
