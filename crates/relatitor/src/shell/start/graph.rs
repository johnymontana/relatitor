//! Graph start words. Wait for the tab that owns the surface before
//! selecting its nodes, and for the page's report after changing zoom.

use gpui::{AsyncWindowContext, WeakEntity};
use relatitor_core::graph::{Selection, bridge::Layout};
use relatitor_core::shell::{
    DatabaseId, DatabaseTab, PreferencesState, Scope, Selected, StartLayout, StartSelect, Viewport,
};

use super::{NO_DATABASE, Outcome, Shell, until, update};
use crate::shell::tabs::query::views::graph::show_selection;

pub(super) fn select(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    select: &StartSelect,
) -> Outcome {
    update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        let selected = resolve(shell, id, select)?;
        show_selection(shell, id, Some(selected), cx);
        Ok(())
    })
}

pub(super) fn style(this: &WeakEntity<Shell>, cx: &mut AsyncWindowContext) -> Outcome {
    update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        let open = shell
            .query
            .get(id)
            .is_some_and(|tab| tab.views.graph.style_open());
        if !open {
            shell.toggle_style_panel(id, cx);
        }
        Ok(())
    })
}

pub(super) async fn colour_by(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    label: &str,
    property: &str,
) -> Outcome {
    // The style changes only once the preferences are read.
    let loaded = until(this, cx, |shell, _, _| {
        shell.open_showing().is_none_or(|id| {
            shell
                .route
                .workspace()
                .get(id)
                .is_none_or(|db| matches!(db.preferences(), PreferencesState::Loaded(_)))
        })
    })
    .await;
    if !loaded {
        return Outcome::TimedOut;
    }
    update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        let (label, property) = (label.to_owned(), property.to_owned());
        shell.change_preferences(
            id,
            move |p| p.graph_style.set_colour_by(&label, Some(property)),
            cx,
        );
        Ok(())
    })
}

pub(super) async fn expand(this: &WeakEntity<Shell>, cx: &mut AsyncWindowContext) -> Outcome {
    let started = update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        shell
            .selected_node(id)
            .ok_or("no single node is selected on the Query graph")?;
        shell.expand_selected(id, cx);
        Ok(())
    });
    if !matches!(started, Outcome::Done) {
        return started;
    }
    until(this, cx, |shell, _, cx| {
        shell.open_showing().is_none_or(|id| {
            shell
                .query
                .get(id)
                .is_none_or(|tab| tab.views.graph.expansion_ended(cx))
        })
    })
    .await
    .into()
}

pub(super) fn hide(this: &WeakEntity<Shell>, cx: &mut AsyncWindowContext, label: &str) -> Outcome {
    update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        shell.toggle_label_hidden(id, label, cx);
        Ok(())
    })
}

pub(super) fn layout(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    layout: &StartLayout,
) -> Outcome {
    update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        match layout {
            StartLayout::Force => shell.set_graph_layout(id, Layout::ForceDirected, cx),
            StartLayout::Hierarchy => shell.set_graph_layout(id, Layout::Hierarchical, cx),
            StartLayout::Rerun => shell.relayout_graph(id, cx),
        }
        Ok(())
    })
}

pub(super) fn viewport(this: &WeakEntity<Shell>, cx: &mut AsyncWindowContext) -> Outcome {
    match this.read_with(cx, |shell, _| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        let tab = shell.surfaces.tab_of(id).ok_or(NO_SURFACE)?;
        eprintln!(
            "relatitor: start: viewport: {}",
            viewport_words(tab, shell.surfaces.viewport(id, tab))
        );
        Ok(())
    }) {
        Ok(Ok(())) => Outcome::Done,
        Ok(Err(why)) => Outcome::Skipped(why),
        Err(_) => Outcome::Skipped("the window is gone"),
    }
}

/// Why a graph word did nothing: the database showing has no graph surface.
const NO_SURFACE: &str = "the database showing has no graph surface; show a graph first";

/// Zooms the graph surface of the database showing to `scale`, waits until the
/// page reports its viewport for the tab whose graph it holds, and prints it
/// (issue #165).
pub(super) async fn zoom(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    scale: f64,
) -> Outcome {
    let sent = this.update(cx, |shell, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        let tab = shell.surfaces.tab_of(id).ok_or(NO_SURFACE)?;
        let before = shell.surfaces.viewport(id, tab);
        let surface = shell.surfaces.get(id).ok_or(NO_SURFACE)?.clone();
        surface.update(cx, |surface, _| surface.zoom(scale));
        Ok((id, tab, before))
    });
    let (id, tab, before) = match sent {
        Ok(Ok(sent)) => sent,
        Ok(Err(why)) => return Outcome::Skipped(why),
        Err(_) => return Outcome::Skipped("the window is gone"),
    };
    // The page reports once the zoom has rested; NVL may hold the zoom to its
    // limits, so any new report ends the wait.
    let reported = until(this, cx, |shell, _, _| {
        let now = shell.surfaces.viewport(id, tab);
        now.is_some_and(|v| (v.zoom - scale).abs() < 1e-9) || (now.is_some() && now != before)
    })
    .await;
    if !reported {
        return Outcome::TimedOut;
    }
    let now = this
        .read_with(cx, |shell, _| shell.surfaces.viewport(id, tab))
        .ok()
        .flatten();
    eprintln!("relatitor: start: viewport: {}", viewport_words(tab, now));
    Outcome::Done
}

/// A tab's viewport as the start words print it.
fn viewport_words(tab: DatabaseTab, viewport: Option<Viewport>) -> String {
    let tab = tab.title();
    match viewport {
        Some(v) => format!("{tab} zoom={:.3} pan={:.1},{:.1}", v.zoom, v.pan_x, v.pan_y),
        None => format!("{tab} none reported"),
    }
}

/// A box selection of the first `n` nodes of the graph showing (issue #434).
pub(super) async fn select_many(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    n: usize,
) -> Outcome {
    let ready = until(this, cx, |shell, _, cx| {
        shell
            .open_showing()
            .is_none_or(|id| match shell.route.tab() {
                DatabaseTab::Explore => shell.explore_lens_settled(id, cx),
                DatabaseTab::Overview => shell.overview.get(id).is_some_and(|tab| !tab.is_busy(cx)),
                _ => true,
            })
    })
    .await;
    if !ready {
        return Outcome::TimedOut;
    }
    update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        let tab = shell.route.tab();
        let graph = shell
            .route
            .workspace()
            .get(id)
            .filter(|db| shell.route.scope() == Scope::Database && db.draws_graph())
            .and_then(|db| db.graph(tab))
            .ok_or("the tab showing has no graph")?;
        let nodes = graph.nodes().get(..n).ok_or("the graph has fewer nodes")?;
        let selection = Selection::of_nodes(nodes.iter().map(|node| node.id.clone()));
        // A real box has already drawn its selection before reporting it.
        if shell.surfaces.tab_of(id) == Some(tab)
            && let Some(surface) = shell.surfaces.get(id)
        {
            surface.update(cx, |surface, _| surface.select(selection.clone()));
        }
        shell.record_page_selection(id, tab, selection, cx);
        Ok(())
    })
}

/// The element a `select:` word names, from database `id`'s Query graph.
fn resolve(shell: &Shell, id: DatabaseId, select: &StartSelect) -> Result<Selected, &'static str> {
    let graph = || {
        shell
            .route
            .workspace()
            .get(id)
            .and_then(|db| db.graph(DatabaseTab::Query))
            .ok_or("the Query tab has no graph")
    };
    Ok(match select {
        StartSelect::Node(at) => Selected::Node(
            (graph()?
                .nodes()
                .get(*at)
                .ok_or("the Query graph has fewer nodes")?
                .id
                .clone())
            .into(),
        ),
        StartSelect::Relationship(at) => Selected::Relationship(
            (graph()?
                .relationships()
                .get(*at)
                .ok_or("the Query graph has fewer relationships")?
                .id
                .clone())
            .into(),
        ),
        StartSelect::Label(label) => Selected::Label(label.clone()),
        StartSelect::Type(rel_type) => Selected::RelationshipType(rel_type.clone()),
    })
}
