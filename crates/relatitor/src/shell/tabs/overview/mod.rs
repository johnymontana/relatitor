//! The Overview tab (issue #18): a one-page summary of the database, with no
//! query typed (`docs/design/screens.md`, "B. Database overview"; ADR-0041).
//!
//! - Headline tiles: nodes, relationships, labels, relationship types,
//!   indexes, constraints, size on disk, form and format. Counts the cold read
//!   does not have show as "unknown" until the store is counted (ADR-0037).
//! - Labels and relationship types with their counts.
//! - The catalog: indexes by kind, and constraints.
//! - Four groups of findings, each with an "Open in Query" button.
//! - The schema graph (issue #19): labels as nodes and relationship types
//!   as edges, on the database's graph surface ([`schema_graph`]).
//!
//! [`prepare`] starts loading when the Overview of an open database first
//! shows; [`state`] says how. Everything loads off the UI thread, shows as
//! "Counting…" with Stop while it runs, and lands in the workspace's
//! [`CatalogState`](relatitor_core::catalog::CatalogState) for other tabs.

mod catalog_list;
mod findings;
mod headline;
mod resize;
mod schema_graph;
mod state;

use gpui::{AnyElement, Context, ScrollHandle, Window, actions, div, prelude::*, px};
use relatitor_core::catalog::{Catalog, CatalogSource, CatalogState, Count, headline};
use relatitor_core::shell::{DatabaseId, DatabaseTab, OpenState, Scope};

pub use state::OverviewTabs;

use super::super::registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError};
use crate::icons::Icon;
use crate::shell::Shell;
use crate::ui::button::Button;

actions!(
    overview,
    [
        /// Read the database's catalog and counts again.
        Reload,
        RestoreFindings,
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

pub(in crate::shell) fn register_findings_actions(
    r: &mut ActionRegistry,
) -> Result<(), RegistryError> {
    r.register(ActionEntry::new::<RestoreFindings>(
        "overview.restore_findings",
        "Restore dismissed findings in Overview",
        ActionScope::Database,
        MapsTo::AppOnly,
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
    schema_graph::prepare(shell, id, cx);
    super::ontology::drift::ensure_summary(shell, id, cx);
}

/// Starts loading database `id`'s catalog if it has not loaded for its
/// current session, whatever tab shows.
///
/// Cheap to call every frame: it returns at once when the catalog has loaded,
/// or is loading, for the session's current snapshot time.
pub(in crate::shell) fn ensure_catalog(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    state::ensure(shell, id, cx)
}

/// Stops counting. The cold catalog, if there is one, stays.
fn stop(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    if let Some(tab) = shell.overview.get(id) {
        let (runner, checks, schema) = (tab.runner.clone(), tab.checks.clone(), tab.schema.clone());
        runner.update(cx, |r, cx| r.stop(cx));
        checks.update(cx, |r, cx| r.stop(cx));
        schema.update(cx, |r, cx| r.stop(cx));
    }
}

/// Reads the catalog and counts again.
pub(in crate::shell) fn reload(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    if shell.route().workspace().get(id).map(|db| db.state()) == Some(&OpenState::Open) {
        super::ontology::drift::invalidate(shell, id);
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

pub fn render(shell: &Shell, window: &mut Window, cx: &mut Context<Shell>) -> AnyElement {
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

    // Keep scrolling local to this visit so Show on schema graph doesn't
    // return to a position far down the catalog.
    let scroll = window
        .use_keyed_state(("overview-scroll", id.get()), cx, |_, _| {
            ScrollHandle::new()
        })
        .read(cx)
        .clone();
    let (schema_graph, grip) = resize::panel(
        id,
        tab.graph_height,
        schema_graph::slot(shell, id, cx),
        &scroll,
        window,
        cx,
    );

    let lists = catalog_list::labels_and_types(catalog, &tab.labels, &tab.types, cx);
    let entries = catalog_list::catalog_entries(catalog, cx);
    let findings = findings::panel(db, tab, state.is_loaded(), cx);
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
        .track_scroll(&scroll)
        .flex()
        .flex_col()
        .p(px(16.))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .mb(px(16.))
                .flex_none()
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
                .children(super::ontology::drift::summary(shell, id, cx)),
        )
        .child(schema_graph)
        .child(grip)
        .child(
            div()
                .flex_none()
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
        )
        .into_any_element()
}

#[cfg(test)]
mod tests;
