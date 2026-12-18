//! One status message per open database, plus an independent global message.
//! The latest applicable operation wins, even if its worker finishes first.

use super::{DatabaseId, OpenState, Route, Scope, Workspace};
use std::collections::HashMap;

/// Keep this handle with the work that may post or clear its message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoticeId {
    database: DatabaseId,
    order: u64,
}

/// The interface supplies the message, including its icon and tone.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionNotices<T> {
    order: u64,
    global: Option<(u64, T)>,
    sessions: HashMap<DatabaseId, (u64, Option<T>)>,
}

impl<T> Default for SessionNotices<T> {
    fn default() -> Self {
        Self {
            order: 0,
            global: None,
            sessions: HashMap::new(),
        }
    }
}

impl<T> SessionNotices<T> {
    /// Replace the previous operation for this database only. A change of
    /// lease temporarily leaves an open workspace entry in the Opening state.
    pub fn begin(&mut self, id: DatabaseId, workspace: &Workspace) -> Option<NoticeId> {
        if !matches!(
            workspace.get(id)?.state(),
            OpenState::Open | OpenState::Opening
        ) {
            return None;
        }
        self.order += 1;
        self.sessions.insert(id, (self.order, None));
        Some(NoticeId {
            database: id,
            order: self.order,
        })
    }

    /// Ignore a late reply after replacement, clearing or close.
    pub fn set(&mut self, operation: NoticeId, message: Option<T>) {
        let Some((order, current)) = self.sessions.get_mut(&operation.database) else {
            return;
        };
        if *order == operation.order {
            if message.is_some() {
                *current = message;
            } else {
                self.drop_for(operation.database);
            }
        }
    }

    pub fn drop_for(&mut self, id: DatabaseId) {
        self.sessions.remove(&id);
    }

    pub fn set_global(&mut self, message: Option<T>) {
        self.order += 1;
        self.global = message.map(|m| (self.order, m));
    }

    /// Fleet and Settings keep the active database in the workspace, but
    /// only the database scope shows its messages.
    pub fn message(&self, route: &Route) -> Option<&T> {
        if route.scope() == Scope::Database
            && let Some(db) = route.workspace().active()
            && db.state() == &OpenState::Open
            && let Some((order, Some(message))) = self.sessions.get(&db.id())
            && self
                .global
                .as_ref()
                .is_none_or(|(global, _)| global < order)
        {
            return Some(message);
        }
        self.global.as_ref().map(|(_, message)| message)
    }
}
