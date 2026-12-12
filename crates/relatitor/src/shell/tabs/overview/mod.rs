//! The Overview tab (issue #18): a one-page summary of the database, with no
//! query typed (`docs/design/screens.md`, "B. Database overview"; ADR-0041).
//!
//! - Headline tiles: nodes, relationships, labels, relationship types,
//!   indexes, constraints, size on disk, form and format. Counts the cold read
//!   does not have show as "unknown" until the store is counted (ADR-0037).
//! - Labels and relationship types with their counts.
//! - The catalog: indexes by kind, and constraints.
//! - Findings, catalog-level only, each with an "Open in Query" button.
//! - A slot for the schema graph, which issue #19 fills.
//!
//! [`prepare`] starts loading when the Overview of an open database first
//! shows; [`state`] says how. Everything loads off the UI thread, shows as
//! "Counting…" with Stop while it runs, and lands in the workspace's
//! [`CatalogState`](relatitor_core::catalog::CatalogState) for other tabs.

mod catalog_list;
mod findings;
mod headline;
mod state;

use gpui::{AnyElement, Context, Window, actions, div, prelude::*, px};
use relatitor_core::catalog::{Catalog, CatalogSource, CatalogState, Count, headline};
use relatitor_core::shell::{DatabaseId, DatabaseTab, OpenState, Scope};

pub use state::OverviewTabs;

use super::super::pages::arrives;
use super::super::registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError};
use crate::icons::Icon;
use crate::shell::Shell;
use crate::theme::ActiveTheme;
use crate::ui::button::Button;
use crate::ui::empty_state::EmptyState;

actions!(
    overview,
    [
        /// Read the database's catalog and counts again.
        Reload,
    ]
);

/// The Overview's actions. Reload runs the catalog statements again
/// (`db.schema.*`, `SHOW INDEXES`, `SHOW CONSTRAINTS` and the counts).
pub fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    r.register(ActionEntry::new::<Reload>(
        "overview.reload",
        "Reload the overview",
        ActionScope::Database,
        MapsTo::Relate("db.schema.*"),
    ))?;
    Ok(())
}

/// Starts loading the Overview of the database showing, if the Overview is
/// showing, the database is open, and it has not loaded for this session.
pub fn prepare(shell: &mut Shell, _window: &mut Window, cx: &mut Context<Shell>) {
    if shell.route().scope() != Scope::Database || shell.route().tab() != DatabaseTab::Overview {
        return;
    }
    let Some(db) = shell.route().workspace().active() else {
        return;
    };
    if db.state() != &OpenState::Open {
        return;
    }
    let id = db.id();
    state::ensure(shell, id, cx);
}

/// Starts loading database `id`'s catalog if it has not loaded for its
/// current session, whatever tab shows. For the Schema tab (#20) and
/// completion (#22).
///
/// Cheap to call every frame: it returns at once when the catalog has loaded,
/// or is loading, for the session's current snapshot time.
#[cfg_attr(not(test), allow(dead_code))] // #20 and #22 are its first callers.
pub(in crate::shell) fn ensure_catalog(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    state::ensure(shell, id, cx)
}

/// Stops counting. The cold catalog, if there is one, stays.
fn stop(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    if let Some(tab) = shell.overview.get(id) {
        let (runner, vectors) = (tab.runner.clone(), tab.vectors.clone());
        runner.update(cx, |r, cx| r.stop(cx));
        vectors.update(cx, |r, cx| r.stop(cx));
    }
}

/// Reads the catalog and counts again.
fn reload(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    if shell.route().workspace().get(id).map(|db| db.state()) == Some(&OpenState::Open) {
        state::start(shell, id, cx);
        cx.notify();
    }
}

/// A catalog with nothing known, for the moment before the cold read is in.
fn nothing_yet() -> Catalog {
    Catalog {
        source: CatalogSource::Cold,
        nodes: Count::Unknown,
        relationships: Count::Unknown,
        labels: Vec::new(),
        relationship_types: Vec::new(),
        indexes: Vec::new(),
        constraints: Vec::new(),
    }
}

pub fn render(shell: &Shell, _window: &mut Window, cx: &mut Context<Shell>) -> AnyElement {
    let theme = cx.theme().clone();
    let Some(db) = shell.route().workspace().active() else {
        return super::not_built(DatabaseTab::Overview);
    };
    let (Some(session), Some(tab)) = (db.session(), shell.overview.get(db.id())) else {
        return super::not_built(DatabaseTab::Overview);
    };
    let id = db.id();
    let state = db.catalog();
    let catalog = state.catalog();
    let blank = nothing_yet();
    let head = headline(session.store(), catalog.unwrap_or(&blank), tab.size);
    let busy = tab.is_busy(cx);
    let notice = match state {
        CatalogState::Failed { cold, error } => Some(headline::load_notice(error, cold.is_some())),
        _ => None,
    };
    let strip = headline::strip(id, busy, notice, cx);

    let schema_graph = div()
        .debug_selector(|| "overview-schema-graph".into())
        .h(px(280.))
        .rounded(px(6.))
        .border_1()
        .border_color(theme.line)
        .overflow_hidden()
        .child(super::graph_or(shell, DatabaseTab::Overview, || {
            super::placeholder_element(
                EmptyState::new(
                    Icon::Graph,
                    arrives("The schema graph", DatabaseTab::Overview.milestone()),
                )
                .message("Labels as nodes and relationship types as edges.")
                .into_any_element(),
            )
        }));

    let lists = catalog_list::labels_and_types(catalog, &tab.labels, &tab.types, cx);
    let entries = catalog_list::catalog_entries(catalog, cx);
    let findings = findings::panel(id, tab.findings(), state.is_loaded(), cx);
    let reload_button = Button::new("overview-reload", "Reload")
        .icon(Icon::Sync)
        .disabled(busy)
        .on_click(cx.listener(move |shell, _, _, cx| reload(shell, id, cx)));

    div()
        .id("overview")
        .debug_selector(|| "overview".into())
        .on_action(cx.listener(move |shell, _: &Reload, _, cx| reload(shell, id, cx)))
        .size_full()
        .overflow_y_scroll()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .p(px(16.))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(12.))
                        .child(div().flex_1().min_w_0().child(headline::tiles(&head, cx)))
                        .child(
                            div()
                                .flex_none()
                                .debug_selector(|| "overview-reload".into())
                                .child(reload_button),
                        ),
                )
                .children(strip)
                .child(schema_graph)
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(24.))
                        .child(div().flex_1().min_w(px(280.)).child(lists))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(320.))
                                .flex()
                                .flex_col()
                                .gap(px(24.))
                                .child(findings)
                                .child(entries),
                        ),
                ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests;
