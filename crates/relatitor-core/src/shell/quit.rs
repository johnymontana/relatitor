//! Decide whether the whole workspace can quit, independent of the visible scope.

use super::DatabaseId;
use crate::edit::Stage;

#[derive(Debug, PartialEq, Eq)]
pub enum QuitCheck {
    Ready,
    Waiting,
    /// Database and number of staged statements, in workspace order.
    Staged(Vec<(DatabaseId, usize)>),
}

/// An in-flight edit can either clear a stage or leave it intact. Recheck
/// after it finishes before asking the user what to discard.
pub fn check_quit<'a>(
    editors: impl IntoIterator<Item = (DatabaseId, &'a Stage, bool)>,
) -> QuitCheck {
    let mut dirty = Vec::new();
    for (id, stage, busy) in editors {
        if busy {
            return QuitCheck::Waiting;
        }
        if !stage.is_empty() {
            dirty.push((id, stage.len()));
        }
    }
    if dirty.is_empty() {
        QuitCheck::Ready
    } else {
        QuitCheck::Staged(dirty)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::{DatabaseRef, Workspace};

    #[test]
    fn guard_quit_rechecks_all_editors_once_the_last_job_finishes() {
        let mut workspace = Workspace::new();
        let a = workspace.begin_open(DatabaseRef::from_path("first.rl"));
        let b = workspace.begin_open(DatabaseRef::from_path("second.rl"));
        let mut first = Stage::new();
        let mut second = Stage::new();
        first.create_node(vec!["Person".into()], Default::default());
        first.create_node(vec!["Person".into()], Default::default());
        second.create_node(vec!["Person".into()], Default::default());
        assert_eq!(
            check_quit([(a, &first, false), (b, &second, true)]),
            QuitCheck::Waiting
        );
        assert_eq!(
            check_quit([(a, &first, false), (b, &second, false)]),
            QuitCheck::Staged(vec![(a, 2), (b, 1)])
        );
        second.clear();
        assert_eq!(
            check_quit([(a, &first, false), (b, &second, false)]),
            QuitCheck::Staged(vec![(a, 2)])
        );
        first.clear();
        assert_eq!(
            check_quit([(a, &first, false), (b, &second, false)]),
            QuitCheck::Ready
        );
    }
}
