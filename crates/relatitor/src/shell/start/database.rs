//! Opening a store and following its writer.

use super::{NO_DATABASE, Outcome, Shell, until, update};
use gpui::{AsyncWindowContext, WeakEntity};
use relatitor_core::shell::{Mode, OpenState};
use std::path::Path;

pub(super) async fn open(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    path: &Path,
) -> Outcome {
    let opened = this.update(cx, |shell, cx| {
        shell.open_database(relatitor_core::shell::DatabaseRef::from_path(path), cx)
    });
    let Ok(id) = opened else {
        return Outcome::Skipped("the window is gone");
    };
    until(this, cx, |shell, _, _| {
        shell
            .route
            .workspace()
            .get(id)
            .is_none_or(|db| db.state() != &OpenState::Opening)
    })
    .await
    .into()
}

pub(super) async fn live(this: &WeakEntity<Shell>, cx: &mut AsyncWindowContext) -> Outcome {
    let started = update(this, cx, |shell, _, cx| {
        let db = shell.route.workspace().active().ok_or(NO_DATABASE)?;
        if db.mode() == Mode::ReadOnlyLive {
            return Ok(());
        }
        if !crate::shell::open::can_follow_live(&shell.route) {
            return Err("the store showing is not an open directory store");
        }
        shell.toggle_live(cx);
        Ok(())
    });
    if !matches!(started, Outcome::Done) {
        return started;
    }
    until(this, cx, |shell, _, _| {
        shell
            .route
            .workspace()
            .active()
            .is_none_or(|db| db.mode() == Mode::ReadOnlyLive)
    })
    .await
    .into()
}
