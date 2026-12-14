//! Schema profiles and the Query tab, including the Library.

use super::{NO_DATABASE, Outcome, Shell, until, update};
use crate::shell::tabs::query::sidebar::row_menu::RowMenu;
use gpui::{AsyncWindowContext, WeakEntity};
use relatitor_core::query::ParamKind;
use relatitor_core::shell::{DatabaseTab, PreferencesState};

pub(super) async fn schema_profile(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    label: &str,
    property: &str,
) -> Outcome {
    let shown = update(this, cx, |shell, _, cx| {
        shell.open_showing().ok_or(NO_DATABASE)?;
        shell.route.select_tab(DatabaseTab::Schema);
        cx.notify();
        Ok(())
    });
    if !matches!(shown, Outcome::Done) {
        return shown;
    }
    // The rows are listed once the catalog has loaded.
    let listed = until(this, cx, |shell, _, _| {
        shell
            .open_showing()
            .is_none_or(|id| shell.schema_rows_listed(id))
    })
    .await;
    if !listed {
        return Outcome::TimedOut;
    }
    let mut started = None;
    let outcome = update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        let at = shell.start_schema_profile(id, label, property, cx)?;
        started = Some((id, at));
        Ok(())
    });
    let Some((id, at)) = started else {
        return outcome;
    };
    let ended = until(this, cx, |shell, _, _| shell.schema_profile_ended(id)).await;
    // The row's words can be wider than the window: print them too.
    if let Ok(Some(words)) = this.read_with(cx, |shell, cx| shell.schema_found_words(id, at, cx)) {
        eprintln!("relatitor: start: schema profile found: {words}");
    }
    ended.into()
}

pub(super) async fn save_query(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    name: &str,
) -> Outcome {
    if !open_save_field(this, cx).await {
        return Outcome::TimedOut;
    }
    update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        let input = shell
            .query
            .get(id)
            .map(|tab| tab.sidebar.name_input.clone())
            .ok_or(NO_DATABASE)?;
        input.update(cx, |input, cx| input.set_text(name, cx));
        shell.submit_saved_name(id, cx);
        Ok(())
    })
}

pub(super) async fn save_field(this: &WeakEntity<Shell>, cx: &mut AsyncWindowContext) -> Outcome {
    if open_save_field(this, cx).await {
        Outcome::Done
    } else {
        Outcome::TimedOut
    }
}

pub(super) async fn library_copy(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    name: &str,
) -> Outcome {
    if !library_ready(this, cx).await {
        return Outcome::TimedOut;
    }
    let before = this
        .read_with(cx, |shell, _| shell.library().queries.len())
        .unwrap_or(0);
    let outcome = update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        shell.copy_saved_to_library(id, name, relatitor_core::query::library::Transfer::Copy, cx);
        Ok(())
    });
    let copied = this
        .read_with(cx, |shell, _| shell.library().queries.len() > before)
        .unwrap_or(false);
    match outcome {
        Outcome::Done if !copied => {
            Outcome::Skipped("not copied; the Library section's notice says why")
        }
        other => other,
    }
}

pub(super) async fn library_run(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    name: &str,
) -> Outcome {
    if !library_ready(this, cx).await {
        return Outcome::TimedOut;
    }
    let mut sent = None;
    let outcome = update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        shell.run_library_query(id, name, cx);
        if shell.library().check.is_none() {
            return Err("nothing was checked; the Query tab's notice says why");
        }
        sent = Some(id);
        Ok(())
    });
    let Some(id) = sent else {
        return outcome;
    };
    // The check ends; a clean one goes on to run.
    let ended = until(this, cx, |shell, _, cx| {
        let checking = shell.library().is_checking();
        let idle = shell.query.get(id).is_none_or(|tab| !tab.is_busy(cx));
        !checking && idle
    })
    .await;
    if let Ok(Some(words)) = this.read_with(cx, |shell, _| {
        shell
            .library()
            .last_check
            .as_ref()
            .map(|outcome| outcome.words())
    }) {
        eprintln!("relatitor: start: library check: {words}");
    }
    ended.into()
}

pub(super) async fn row_menu(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    library: bool,
    index: usize,
) -> Outcome {
    if !library_ready(this, cx).await {
        return Outcome::TimedOut;
    }
    let row = if library {
        RowMenu::Library(index)
    } else {
        RowMenu::Saved(index)
    };
    update(this, cx, |shell, window, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        shell.open_row_menu(id, row, window, cx);
        if shell.open_row_menu_of(id) == Some(row) {
            Ok(())
        } else {
            Err("there is no such row")
        }
    })
}

pub(super) async fn safe_mode(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    on: bool,
) -> Outcome {
    let started = update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        shell.set_query_safe_mode(id, on, cx);
        Ok(())
    });
    if !matches!(started, Outcome::Done) {
        return started;
    }
    // The store opens again with the new setting, off the UI thread.
    until(this, cx, |shell, _, cx| {
        shell.open_showing().is_none_or(|id| {
            let idle = shell.query.get(id).is_none_or(|tab| !tab.is_busy(cx));
            let set = shell
                .route
                .workspace()
                .get(id)
                .and_then(|db| db.session())
                .is_none_or(|session| session.safe_mode() == on);
            idle && set
        })
    })
    .await
    .into()
}

pub(super) fn param(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    name: &str,
    kind: ParamKind,
    text: &str,
) -> Outcome {
    update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        let tab = shell
            .query
            .get_mut(id)
            .ok_or("the Query tab is not ready")?;
        let row = relatitor_core::query::ParamRow {
            name: name.to_owned(),
            kind,
            text: text.to_owned(),
        };
        let mut rows = tab.params.to_rows(cx);
        rows.retain(|old| old.clean_name() != row.clean_name());
        rows.push(row);
        tab.params.set_rows(&rows, cx);
        tab.params.set_open(true);
        cx.notify();
        eprintln!(
            "relatitor: start: param: ${} = {text} ({})",
            name.trim().trim_start_matches('$'),
            kind.title()
        );
        Ok(())
    })
}

/// Waits until the library has been read and the saved statements of the
/// database showing too, so that a library word can copy or run.
async fn library_ready(this: &WeakEntity<Shell>, cx: &mut AsyncWindowContext) -> bool {
    until(this, cx, |shell, _, _| {
        let Some(id) = shell.open_showing() else {
            return true;
        };
        let prefs = shell
            .route
            .workspace()
            .get(id)
            .is_some_and(|db| matches!(db.preferences(), PreferencesState::Loaded(_)));
        (shell.library().ready() || shell.library().failed.is_some()) && prefs
    })
    .await
}

/// Opens the Save name field of the database showing, once its saved
/// statements have been read. False if it did not open in time.
async fn open_save_field(this: &WeakEntity<Shell>, cx: &mut AsyncWindowContext) -> bool {
    until(this, cx, |shell, window, cx| {
        let Some(id) = shell.open_showing() else {
            return false;
        };
        shell.start_saving(id, window, cx);
        shell
            .query
            .get(id)
            .is_some_and(|tab| tab.sidebar.editing.is_some())
    })
    .await
}
