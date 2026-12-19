//! Opening a store and following its writer.

use super::{NO_DATABASE, Outcome, Shell, until, update};
use gpui::{AppContext as _, AsyncWindowContext, WeakEntity};
use relatitor_core::fleet::compose::{self, Example};
use relatitor_core::session::CancelToken;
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

/// Composes the worked example's three temporary stores, opens the result
/// and prints one line naming the stores and the mode pill.
pub(super) async fn compose_demo(this: &WeakEntity<Shell>, cx: &mut AsyncWindowContext) -> Outcome {
    let built = cx
        .background_spawn(async {
            let example = Example::create()?;
            let composed = compose::compose(&example.plan, None, &CancelToken::new())
                .map_err(|e| e.to_string())?;
            Ok::<_, String>((example, composed))
        })
        .await;
    let (example, composed) = match built {
        Ok(built) => built,
        Err(e) => return Outcome::SkippedBecause(e),
    };
    let stores: Vec<String> = composed
        .stores
        .iter()
        .map(|s| format!("{} {}", s.store().letter, s.store().name))
        .collect();
    let Ok(id) = this.update(cx, |shell, cx| shell.open_example(example, composed, cx)) else {
        return Outcome::Skipped("the window is gone");
    };
    let opened = until(this, cx, |shell, _, _| {
        shell
            .route
            .workspace()
            .get(id)
            .is_none_or(|db| db.state() != &OpenState::Opening)
    })
    .await;
    let pill = this
        .read_with(cx, |shell, _| {
            crate::shell::home::compose::mode_label(shell)
        })
        .ok()
        .flatten()
        .unwrap_or_default();
    eprintln!(
        "relatitor: compose-demo: {} · opened as {pill}",
        stores.join(" · ")
    );
    opened.into()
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
