//! The content of each database tab, one module per tab, so each issue that
//! builds a tab adds its view in its own file.
//!
//! [`content`] draws the tab that is showing. While the database showing is
//! opening, has failed to open or is closing, that state is drawn in place of
//! the tab. The tabs that draw a graph, Query and Overview, show the database's
//! graph surface when their model has nodes (ADR-0047); every tab not built yet
//! is an empty state naming the milestone that builds it.

mod ask;
mod explore;
mod ontology;
mod operate;
mod overview;
mod query;
mod schema;

use gpui::{AnyElement, Context, Window, div, prelude::*};
use relatitor_core::shell::{DatabaseTab, OpenDatabase, OpenState};

use super::Shell;
use super::pages::{arrives, placeholder, tab_icon};
use crate::icons::Icon;
use crate::ui::button::Button;
use crate::ui::empty_state::EmptyState;
use crate::ui::progress::InlineProgress;

/// The content of `tab` for the database showing, or the state it is in.
pub fn content(
    tab: DatabaseTab,
    shell: &Shell,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    if let Some(db) = shell.route().workspace().active()
        && let Some(state) = state_view(db, cx)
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

/// What `db` shows in place of its tabs while it is not open, if anything.
fn state_view(db: &OpenDatabase, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let icon = state_icon(db.state())?;
    let name = db.database().name.clone();
    let view = match db.state() {
        OpenState::Open => return None,
        OpenState::Opening => div().debug_selector(|| "database-opening".into()).child(
            EmptyState::new(icon, opening_title(&name))
                .message("The store opens read-only, as a snapshot.")
                .action(InlineProgress::new("opening-progress", "Opening")),
        ),
        OpenState::Failed(err) => {
            let id = db.id();
            div().debug_selector(|| "database-failed".into()).child(
                EmptyState::new(icon, failed_title(&name))
                    .message(err.to_string())
                    .action(Button::new("close-failed-database", "Close").on_click(
                        cx.listener(move |shell, _, _, cx| shell.close_database(id, cx)),
                    )),
            )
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
/// has one with nodes in it; otherwise `empty`.
fn graph_or(shell: &Shell, tab: DatabaseTab, empty: impl FnOnce() -> AnyElement) -> AnyElement {
    let surface = shell.route().workspace().active().and_then(|db| {
        let has_nodes = db.graph(tab).is_some_and(|model| !model.nodes().is_empty());
        let surface = shell.surfaces.get(db.id())?;
        (has_nodes && shell.surfaces.tab_of(db.id()) == Some(tab)).then(|| surface.clone())
    });
    match surface {
        Some(surface) => div()
            .debug_selector(|| "graph-slot".into())
            .size_full()
            .child(surface)
            .into_any_element(),
        None => empty(),
    }
}

#[cfg(test)]
mod tests;
