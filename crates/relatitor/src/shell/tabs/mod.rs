//! The content of each database tab, one module per tab, so each issue that
//! builds a tab adds its view in its own file.
//!
//! [`content`] draws the tab that is showing. With no database open it draws
//! the home screen ([`super::home`]). While the database showing is opening,
//! has failed to open or is closing, that state is drawn in place of the tab; a
//! failure says what went wrong from the typed error ([`failure_view`]). The tabs that draw a graph, Query and Overview, show the database's
//! graph surface when their model has nodes (ADR-0047); every tab not built yet
//! is an empty state naming the milestone that builds it.

pub(super) mod ask;
mod explore;
pub(super) use explore::{reader, vectors};
pub(super) mod ontology;
pub(super) use explore::system_first_weekday;
mod operate;
mod overview;
pub(super) mod query;
mod schema;
pub(super) use explore::{
    ClearFilter as ExploreClearFilter, LensGraph, LensMap, LensReader, LensTable, LensTime,
    LensVectors, ShowCypher as ExploreShowCypher,
};
pub(super) use explore::{ExploreTabs, register_actions as register_explore_actions};
pub(super) use explore::{on_map_actions, register_map_actions};
pub(super) use operate::{
    BackUp as OperateBackUp, Extensions as OperateExtensions, Import as OperateImport,
    JumpToSection, Neo4jSync as OperateSync, OperateTabs, Serve as OperateServe, ServePanels,
    prepare as prepare_operate, register_actions as register_operate_actions, register_navigation,
};
pub(super) use overview::ensure_catalog;
pub(super) use overview::{
    OverviewTabs, Reload as OverviewReload, RestoreFindings, prepare as prepare_overview,
    register_actions as register_overview_actions, register_findings_actions,
    reload as reload_overview,
};
pub(super) use schema::{SchemaTabs, prepare as prepare_schema};

use gpui::{AnyElement, Context, Window, div, prelude::*, px};
use relatitor_core::session::SessionError;
use relatitor_core::shell::{DatabaseTab, OpenDatabase, OpenState, RAIL_WIDTH};

use super::Shell;
use super::pages::{arrives, placeholder, tab_icon};
use crate::icons::Icon;
use crate::ui::button::Button;
use crate::ui::empty_state::EmptyState;
use crate::ui::progress::InlineProgress;
pub(super) use query::{
    QueryTabs, prepare as prepare_query, register_actions as register_query_actions,
};

/// The width of the space between the rail and the panels, where the tab
/// draws, from the shell's own panel widths. The panels' borders are inside
/// their widths.
fn centre_width(shell: &Shell, window: &Window) -> f32 {
    let (sidebar, right) = shell.panel_widths(f32::from(window.viewport_size().width));
    let panels = sidebar.unwrap_or(0.) + right.map_or(0., |(_, width)| width);
    (f32::from(window.viewport_size().width) - RAIL_WIDTH - panels).max(0.)
}

/// The content of `tab` for the database showing, or the state it is in.
pub fn content(
    tab: DatabaseTab,
    shell: &Shell,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    // Nothing open: the home screen, to open a database or a recent one.
    if shell.route().workspace().is_empty() {
        return super::home::home(shell, cx);
    }
    if let Some(db) = shell.route().workspace().active()
        && let Some(state) = state_view(shell, db, cx)
    {
        return state;
    }
    match tab {
        DatabaseTab::Overview => overview::render(shell, window, cx),
        DatabaseTab::Query => query::render(shell, window, cx),
        DatabaseTab::Ask => ask::render(shell, window, cx),
        DatabaseTab::Explore => explore::render(shell, window, cx),
        DatabaseTab::Ontology => ontology::render(shell, window, cx),
        DatabaseTab::Schema => schema::render(shell, window, cx),
        DatabaseTab::Operate => operate::render(shell, window, cx),
    }
}

/// The words shown while a database opens: `Opening basic.rl…`.
pub fn opening_title(name: &str) -> String {
    format!("Opening {name}…")
}

/// The title shown when a database could not be opened.
pub fn failed_title(name: &str) -> String {
    format!("Could not open {name}")
}

/// The icon of the state a database shows in place of its tabs. A failure is
/// a warning, carried by an icon and words, not by colour alone.
pub fn state_icon(state: &OpenState) -> Option<Icon> {
    match state {
        OpenState::Open => None,
        OpenState::Opening | OpenState::Closing => Some(Icon::Database),
        OpenState::Failed(_) => Some(Icon::Warning),
    }
}

/// What a database that failed to open shows: a title, a sentence, and whether
/// trying again can help. Built from the typed error, never from its text
/// (ADR-0045). Close is always offered; "Open live" never is, since a store
/// that failed to open has nothing to follow, and a locked `.rl` file cannot be
/// read live at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailureView {
    pub title: String,
    pub message: String,
    /// Offer Retry: the cause can pass, such as a writer letting go of the store.
    pub retry: bool,
}

/// The failure view of database `name` for `err`. See [`FailureView`].
pub fn failure_view(name: &str, err: &SessionError) -> FailureView {
    match err {
        SessionError::Locked { path } => FailureView {
            title: format!("{name} is locked by a writer in another process"),
            message: format!(
                "Relate cannot read a .rl file while another process holds its writer lease. \
                 Retry once that process has closed {}.",
                path.display()
            ),
            retry: true,
        },
        SessionError::FormatTooNew {
            store_format,
            engine_version,
        } => FailureView {
            title: failed_title(name),
            message: format!(
                "This store uses snapshot format {store_format}, which is newer than \
                 Relate {engine_version} in this app can read. Open it with a newer Relatitor."
            ),
            retry: false,
        },
        SessionError::NotFound { path } => FailureView {
            title: failed_title(name),
            message: format!("No Relate store was found at {}.", path.display()),
            retry: false,
        },
        // Something is there, but not a store (issue #282): trying again
        // cannot help, and the recent is kept, since the path still exists.
        SessionError::NotAStore { path } => FailureView {
            title: format!("{name} is not a Relate store"),
            message: format!(
                "Relate could not read {} as a store. Open a folder that holds a store, \
                 or a .rl file.",
                path.display()
            ),
            retry: false,
        },
        other => FailureView {
            title: failed_title(name),
            message: other.to_string(),
            retry: true,
        },
    }
}

fn snapshot_progress(seconds: u64) -> String {
    match seconds {
        0 => "Opening".into(),
        1..60 => format!("Opening · {seconds} s"),
        _ => format!("Opening · {} min {} s", seconds / 60, seconds % 60),
    }
}

/// What `db` shows in place of its tabs while it is not open, if anything.
fn state_view(shell: &Shell, db: &OpenDatabase, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let icon = state_icon(db.state())?;
    let name = db.database().name.clone();
    let view = match db.state() {
        OpenState::Open => return None,
        OpenState::Opening if db.mode() == relatitor_core::shell::Mode::Editing => {
            div().debug_selector(|| "ontology-writing".into()).child(
                EmptyState::new(Icon::Edit, format!("Saving the ontology in {name}…"))
                    .action(InlineProgress::new("ontology-saving", "Editing")),
            )
        }
        OpenState::Opening if shell.snapshot_starts.contains_key(&db.id()) => {
            let id = db.id();
            let elapsed = shell.snapshot_starts[&id].elapsed().as_secs();
            div().debug_selector(|| "database-opening".into()).child(
                EmptyState::new(icon, opening_title(&name))
                    .message("Opening a read-only snapshot. Cancel closes this tab. The current read may finish in the background and will be discarded.")
                    .action(div().flex().items_center().gap(px(12.))
                        .child(InlineProgress::new("opening-progress", snapshot_progress(elapsed)))
                        .child(div().debug_selector(|| "cancel-open".into()).child(
                            Button::new("cancel-open", "Cancel").on_click(cx.listener(
                                move |shell, _, _, cx| {
                                    // A late click must not close an already opened store.
                                    if shell.snapshot_starts.contains_key(&id) {
                                        shell.close_database(id, cx);
                                    }
                                }
                            ))
                        )))
            )
        }
        OpenState::Opening => div().debug_selector(|| "database-opening".into()).child(
            EmptyState::new(icon, opening_title(&name))
                .message("The store opens read-only, as a snapshot.")
                .action(InlineProgress::new("opening-progress", "Opening")),
        ),
        OpenState::Failed(err) => {
            let id = db.id();
            let view = failure_view(&name, err);
            let locked = matches!(err, SessionError::Locked { .. });
            if locked && let Some(form) = shell.remote.as_ref().filter(|f| f.id == id) {
                return Some(placeholder_element(form.render(cx)));
            }
            let database = db.database().clone();
            let actions = div()
                .flex()
                .gap(px(8.))
                .flex_wrap()
                .when(locked, |d| d.child(super::remote::offer(cx)))
                .when(view.retry, |this| {
                    this.child(div().debug_selector(|| "retry-open".into()).child(
                        Button::new("retry-open", "Retry").on_click(cx.listener(
                            move |shell, _, _, cx| {
                                shell.open_database(database.clone(), cx);
                            },
                        )),
                    ))
                })
                .child(
                    div()
                        .debug_selector(|| "close-failed-database".into())
                        .child(Button::new("close-failed-database", "Close").on_click(
                            cx.listener(move |shell, _, _, cx| shell.close_database(id, cx)),
                        )),
                );
            let state = EmptyState::new(icon, view.title)
                .message(view.message)
                .action(actions);
            // A lock is told apart for the tests: it is the one failure a
            // writer in another process causes and Retry can clear.
            let state = if locked {
                div()
                    .debug_selector(|| "database-locked".into())
                    .child(state)
                    .into_any_element()
            } else {
                state.into_any_element()
            };
            div()
                .debug_selector(|| "database-failed".into())
                .child(state)
        }
        OpenState::Closing => div()
            .debug_selector(|| "database-closing".into())
            .child(EmptyState::new(icon, format!("Closing {name}…"))),
    };
    Some(placeholder_element(view.into_any_element()))
}

/// `element` in the middle of the space it is given.
fn placeholder_element(element: AnyElement) -> AnyElement {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .child(element)
        .into_any_element()
}

/// The empty state of a tab not built yet: what it is for and when it comes.
fn not_built(tab: DatabaseTab) -> AnyElement {
    placeholder(
        EmptyState::new(tab_icon(tab), arrives(tab.title(), tab.milestone()))
            .message(tab.summary()),
    )
}

/// The database's graph surface showing `tab`'s graph, if the database showing
/// has one with nodes in it; otherwise `empty`. A surface drawn here is recorded
/// for the frame, so that the shell can hide the ones it leaves out
/// ([`super::GraphSurfaces::end_frame`]).
fn graph_or(shell: &Shell, tab: DatabaseTab, empty: impl FnOnce() -> AnyElement) -> AnyElement {
    // Child windows on Windows and Linux would cover the quit dialog.
    if !cfg!(target_os = "macos") && shell.quit.is_some() {
        return empty();
    }
    let surface = shell.route().workspace().active().and_then(|db| {
        let has_nodes = db.graph(tab).is_some_and(|model| !model.nodes().is_empty());
        let surface = shell.surfaces.get(db.id())?;
        let editing = tab == DatabaseTab::Query && shell.edits.stage(db.id()).is_some();
        ((has_nodes || editing) && shell.surfaces.tab_of(db.id()) == Some(tab))
            .then(|| (db.id(), surface.clone()))
    });
    match surface {
        Some((id, surface)) => {
            shell.surfaces.mark_drawn(id);
            div()
                .debug_selector(|| "graph-slot".into())
                .size_full()
                .child(surface)
                .into_any_element()
        }
        None => empty(),
    }
}

#[cfg(test)]
mod tests;
