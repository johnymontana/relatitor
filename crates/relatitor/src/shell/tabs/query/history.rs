//! The seam for the query history and pins (issue #29): called once for each
//! statement that ends, with how it ended. Empty until then. A history entry
//! loads back into the Query tab through `Shell::open_in_query`.

use gpui::Context;
use relatitor_core::query::{QueryFailure, QueryResult};
use relatitor_core::shell::DatabaseId;

use crate::shell::Shell;

pub fn record(
    shell: &mut Shell,
    id: DatabaseId,
    outcome: Result<&QueryResult, &QueryFailure>,
    cx: &mut Context<Shell>,
) {
    let _ = (shell, id, outcome, cx);
}
