//! Backups and the lifetime of a local server.

use super::{NO_DATABASE, Outcome, Shell, until, update};
use gpui::{AsyncWindowContext, WeakEntity};
use relatitor_core::shell::DatabaseTab;
use std::path::Path;

pub(super) async fn backup(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    target: &Path,
) -> Outcome {
    let mut started = None;
    let outcome = update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        shell.route.select_tab(DatabaseTab::Operate);
        cx.notify();
        if !shell.start_backup(id, target, cx) {
            return Err("the copy did not start; the panel's notice says why");
        }
        started = Some(id);
        Ok(())
    });
    let Some(id) = started else {
        return outcome;
    };
    let ended = until(this, cx, |shell, _, _| shell.backup_ended(id)).await;
    if let Ok(Some(words)) = this.read_with(cx, |shell, _| shell.backup_outcome_words(id)) {
        eprintln!("relatitor: start: backup: {words}");
    }
    ended.into()
}

pub(super) async fn serve_stop(this: &WeakEntity<Shell>, cx: &mut AsyncWindowContext) -> Outcome {
    let mut stopping = None;
    let outcome = update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        if !shell.stop_serving(id, cx) {
            return Err("nothing is being served");
        }
        stopping = Some(id);
        Ok(())
    });
    let Some(id) = stopping else {
        return outcome;
    };
    let ended = until(this, cx, |shell, _, _| shell.serve_settled(id)).await;
    if let Ok(Some(words)) = this.read_with(cx, |shell, _| shell.serve_status_words(id)) {
        eprintln!("relatitor: start: serve: {words}");
    }
    ended.into()
}

/// The word `serve-start`: starts serving the database showing, then waits
/// until it answers or fails and prints which. It runs only when secrets are
/// kept in memory (`RELATITOR_SECRETS=memory`), so a start word never touches
/// the keychain. The credential is never printed.
pub(super) async fn serve_start(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    mode: relatitor_core::serve::ServeMode,
) -> Outcome {
    let mut showing = None;
    let outcome = update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        let memory = cx
            .try_global::<crate::services::AppSecrets>()
            .is_some_and(|secrets| secrets.memory);
        if !memory {
            return Err("secrets are not kept in memory: run with RELATITOR_SECRETS=memory");
        }
        shell.route.select_tab(DatabaseTab::Operate);
        showing = Some(id);
        Ok(())
    });
    let Some(id) = showing else {
        return outcome;
    };
    if !until(this, cx, |shell, _, cx| shell.serve_cli_settled(id, cx)).await {
        return Outcome::TimedOut;
    }
    let started = this.update(cx, |shell, cx| shell.start_serving(id, mode, cx));
    match started {
        Ok(Ok(())) => {}
        Ok(Err(why)) => {
            eprintln!("relatitor: start: serve: not started: {why}");
            return Outcome::Skipped("serving did not start; the panel's notice says why");
        }
        Err(_) => return Outcome::Skipped("the window is gone"),
    }
    let settled = until(this, cx, |shell, _, _| shell.serve_settled(id)).await;
    let words = this
        .read_with(cx, |shell, _| {
            shell
                .serve_running_ports(id)
                .map(|ports| format!("running on 127.0.0.1:{ports}"))
                .or_else(|| shell.serve_status_words(id))
        })
        .ok()
        .flatten();
    if let Some(words) = words {
        eprintln!("relatitor: start: serve: {words}");
    }
    settled.into()
}
