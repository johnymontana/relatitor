//! The schema graph on the Overview (issue #19): labels as nodes,
//! relationship types as edges, drawn on the database's one graph surface
//! (ADR-0047), which Rust owns (ADR-0009).
//!
//! The core builds the model (`relatitor_core::graph::schema_view`) from the
//! loaded catalog and observed patterns (`db.schema.visualization(false)`),
//! which the Overview reads after the catalog. [`prepare`] puts the model in
//! the workspace as the Overview's graph when either changes; the workspace
//! reloads the surface from it when the tab changes. Each label takes its
//! saved colour slot (`OpenDatabase::label_colours`, issue #30), the same slot
//! the Query graph and the chips use; when only the colours change, the graph
//! is restyled in place.
//!
//! A click on the page selects through the one selection source
//! (`selected_from_page`): a schema node selects its label and an arrow its
//! relationship type, so the inspector shows the label's or type's count,
//! properties with types, indexes and constraints. [`prepare`] also keeps the
//! graph's selection in step with what the inspector shows, as the Query graph
//! does.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use gpui::{AnyElement, Context, Entity, div, prelude::*};
use relatitor_core::catalog::{Catalog, CatalogState, SchemaPattern};
use relatitor_core::graph::result_view::mirror_all;
use relatitor_core::graph::schema_view::schema_model;
use relatitor_core::session::SessionError;
use relatitor_core::settings::LabelColours;
use relatitor_core::shell::{DatabaseId, DatabaseTab};

use super::super::query::views::graph::{
    FitGraph, ToggleSelectMode, ZOOM_STEP, ZoomIn, ZoomOut, graph_tools, restyle_in_place,
};
use crate::icons::Icon;
use crate::query_runner::RunState;
use crate::shell::Shell;
use crate::ui::empty_state::EmptyState;

/// What a schema graph's shape is built from, as one number: the labels and
/// their counts, and the patterns. Equal inputs give equal numbers within a
/// run.
pub(super) fn fingerprint(catalog: &Catalog, patterns: &[SchemaPattern]) -> u64 {
    let mut hasher = DefaultHasher::new();
    for label in &catalog.labels {
        label.name.hash(&mut hasher);
        label.count.hash(&mut hasher);
    }
    patterns.hash(&mut hasher);
    hasher.finish()
}

/// The database's saved label colours as one number, or none before its
/// preferences are loaded. Equal colours give equal numbers within a run.
pub(super) fn colour_print(colours: Option<&LabelColours>) -> Option<u64> {
    let colours = colours?;
    let mut hasher = DefaultHasher::new();
    for (label, slot) in colours.iter() {
        label.hash(&mut hasher);
        slot.hash(&mut hasher);
    }
    Some(hasher.finish())
}

/// Before the Overview of database `id` is drawn: builds its schema graph
/// when what it is built from changed, and brings the graph's selection in
/// step with the inspector.
pub(super) fn prepare(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    build(shell, id, cx);
    sync_selection(shell, id, cx);
}

/// Puts the schema graph in the workspace once the catalog and the patterns
/// are in, and again when they change. When only the label colours change,
/// the graph in the workspace takes the new slots in place, so the viewport
/// and the moved nodes stay.
fn build(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(db) = shell.route.workspace().get(id) else {
        return;
    };
    let CatalogState::Loaded(catalog) = db.catalog() else {
        return;
    };
    let Some(tab) = shell.overview.get(id) else {
        return;
    };
    let Some(patterns) = tab.patterns.as_deref() else {
        return;
    };
    let colours = db.label_colours();
    let print = fingerprint(catalog, patterns);
    let coloured = colour_print(colours);
    let shape_same = tab.schema_built_for == Some(print);
    if shape_same && tab.schema_coloured_for == coloured {
        return;
    }
    let model = schema_model(catalog, patterns, colours);
    if let Some(tab) = shell.overview.get_mut(id) {
        tab.schema_built_for = Some(print);
        tab.schema_coloured_for = coloured;
    }
    if shape_same {
        restyle_in_place(shell, id, DatabaseTab::Overview, &model, cx);
        cx.notify();
    } else {
        shell.set_graph(id, DatabaseTab::Overview, model, cx);
    }
}

/// Brings database `id`'s schema graph, and the page when it shows it, in
/// step with what the inspector shows.
fn sync_selection(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let surface = overview_surface(shell, id);
    let Some(db) = shell.route.workspace_mut().get_mut(id) else {
        return;
    };
    let selected = db.selected_elements().clone();
    let Some(model) = db.graph_mut(DatabaseTab::Overview) else {
        return;
    };
    let Some(selection) = mirror_all(&selected, model) else {
        return;
    };
    model.select(selection.clone());
    if let Some(surface) = surface {
        surface.update(cx, |surface, _| surface.select(selection));
    }
}

/// The surface of database `id`, while it holds the Overview's graph.
fn overview_surface(shell: &Shell, id: DatabaseId) -> Option<Entity<crate::graph::GraphSurface>> {
    (shell.surfaces.tab_of(id) == Some(DatabaseTab::Overview))
        .then(|| shell.surfaces.get(id).cloned())
        .flatten()
}

/// What the schema graph's slot says when there is no graph to draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Empty {
    /// The catalog or the patterns are being read.
    Counting,
    /// The store has no labels.
    NoLabels,
    /// The patterns could not be read, and why.
    Failed(String),
    /// The catalog was not read, so neither were the patterns.
    NotRead,
    /// There is a graph, but no surface to draw it in this window.
    NoSurface { labels: usize, types: usize },
}

impl Empty {
    fn state(&self) -> EmptyState {
        match self {
            Empty::Counting => EmptyState::new(Icon::Graph, "Counting…")
                .message("The schema graph shows once the labels are counted."),
            Empty::NoLabels => EmptyState::new(Icon::Graph, "No labels yet")
                .message("The schema graph draws each label as a node."),
            Empty::Failed(reason) => {
                EmptyState::new(Icon::Warning, "The schema graph could not be read")
                    .message(reason.clone())
            }
            Empty::NotRead => EmptyState::new(Icon::Graph, "The schema graph is not drawn")
                .message("The catalog was not read. Reload to count again."),
            Empty::NoSurface { labels, types } => {
                EmptyState::new(Icon::Graph, "The schema graph cannot be drawn here").message(
                    format!(
                        "{} and {}. The graph surface is not available in this window.",
                        count(*labels, "label", "labels"),
                        count(*types, "relationship type", "relationship types"),
                    ),
                )
            }
        }
    }

    fn selector(&self) -> &'static str {
        match self {
            Empty::Counting => "overview-schema-counting",
            Empty::NoLabels => "overview-schema-no-labels",
            Empty::Failed(_) => "overview-schema-failed",
            Empty::NotRead => "overview-schema-not-read",
            Empty::NoSurface { .. } => "overview-schema-no-surface",
        }
    }
}

/// `1 label`, `2,048 labels`.
fn count(n: usize, one: &str, many: &str) -> String {
    format!(
        "{} {}",
        relatitor_core::result::group_thousands(n),
        if n == 1 { one } else { many }
    )
}

/// Why the patterns did not come in, from their runner's state.
pub(super) fn failure(state: &RunState) -> Option<String> {
    let err = match state {
        RunState::Failed(err) => err.clone(),
        RunState::TimedOut { limit } => SessionError::TimedOut { limit: *limit },
        RunState::Cancelled => SessionError::Cancelled,
        _ => return None,
    };
    Some(match err {
        SessionError::Cancelled => {
            "Reading the schema was stopped. Reload to read it again.".into()
        }
        SessionError::TimedOut { limit } => format!(
            "Reading the schema stopped after {} s, the statement timeout. Reload to read it again.",
            limit.as_secs().max(1)
        ),
        other => format!("{other}. Reload to read it again."),
    })
}

/// What the slot says for database `id`'s Overview when it draws no graph.
fn empty(shell: &Shell, id: DatabaseId, cx: &gpui::App) -> Empty {
    let (Some(db), Some(tab)) = (shell.route.workspace().get(id), shell.overview.get(id)) else {
        return Empty::NotRead;
    };
    let model = db.graph(DatabaseTab::Overview);
    if let Some(model) = model.filter(|m| !m.nodes().is_empty()) {
        let types: std::collections::BTreeSet<&str> = model
            .relationships()
            .iter()
            .map(|r| r.rel_type.as_str())
            .collect();
        return Empty::NoSurface {
            labels: model.nodes().len(),
            types: types.len(),
        };
    }
    reason(
        db.catalog(),
        tab.patterns.is_some(),
        tab.schema.read(cx).state(),
        tab.runner.read(cx).is_busy(),
    )
}

/// What the slot says when the Overview has no schema graph yet: from the
/// catalog's state, whether the patterns are in, their runner's state, and
/// whether the catalog is being counted.
pub(super) fn reason(
    catalog: &CatalogState,
    patterns_in: bool,
    schema: &RunState,
    counting: bool,
) -> Empty {
    match catalog {
        CatalogState::Loaded(catalog) => {
            if let Some(reason) = failure(schema) {
                Empty::Failed(reason)
            } else if !patterns_in || schema.is_busy() {
                Empty::Counting
            } else if catalog.labels.is_empty() {
                Empty::NoLabels
            } else {
                // The graph is built before the next frame.
                Empty::Counting
            }
        }
        CatalogState::Failed { .. } => Empty::NotRead,
        CatalogState::NotRead | CatalogState::Cold(_) if counting => Empty::Counting,
        CatalogState::NotRead | CatalogState::Cold(_) => Empty::NotRead,
    }
}

/// The schema graph's slot: the tools row and the graph, or what stands in
/// for it.
pub(super) fn slot(shell: &Shell, id: DatabaseId, cx: &mut Context<Shell>) -> AnyElement {
    let has_nodes = shell
        .route
        .workspace()
        .get(id)
        .and_then(|db| db.graph(DatabaseTab::Overview))
        .is_some_and(|m| !m.nodes().is_empty());
    let why = empty(shell, id, cx);
    let graph = super::super::graph_or(shell, DatabaseTab::Overview, move || {
        let selector = why.selector();
        super::super::placeholder_element(
            div()
                .debug_selector(move || selector.into())
                .child(why.state())
                .into_any_element(),
        )
    });
    div()
        .id("overview-schema-graph-view")
        .size_full()
        .flex()
        .flex_col()
        .min_h_0()
        .on_action(cx.listener(move |shell, _: &ZoomIn, _, cx| {
            shell.zoom_graph(id, DatabaseTab::Overview, ZOOM_STEP, cx)
        }))
        .on_action(cx.listener(move |shell, _: &ZoomOut, _, cx| {
            shell.zoom_graph(id, DatabaseTab::Overview, 1. / ZOOM_STEP, cx)
        }))
        .on_action(cx.listener(move |shell, _: &FitGraph, _, cx| {
            shell.fit_graph(id, DatabaseTab::Overview, cx)
        }))
        .on_action(cx.listener(move |shell, _: &ToggleSelectMode, _, cx| {
            let select = !shell.graph_select_mode(id, DatabaseTab::Overview, cx);
            shell.set_graph_select_mode(id, DatabaseTab::Overview, select, cx)
        }))
        .when(has_nodes, |this| {
            this.child(graph_tools(shell, id, DatabaseTab::Overview, cx))
        })
        .child(div().flex_1().min_h_0().child(graph))
        .into_any_element()
}
