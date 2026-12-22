//! Label colours and graph style per database (issue #30, ADR-0017,
//! ADR-0031). Once the shell loads preferences, assign any free slots to
//! new labels by count, preserving saved slots. Apply changes to the
//! Query graph and table chips.

use std::collections::BTreeSet;

use gpui::Context;
use relatitor_core::catalog::{Catalog, CatalogState};
use relatitor_core::graph::style::assign_label_colours_except;
use relatitor_core::settings::{DatabasePreferences, GraphStyle, LabelColours};
use relatitor_core::shell::{DatabaseTab, OpenState, PreferencesState};

use super::{Shell, tabs, tabs::query::views};

pub(super) struct AppliedStyle {
    colours: LabelColours,
    graph: GraphStyle,
    /// Whether the catalog said the database is composed, which decides
    /// the colouring.
    composed: bool,
}

impl AppliedStyle {
    fn matches(&self, colours: &LabelColours, graph: &GraphStyle, composed: bool) -> bool {
        self.colours == *colours && self.graph == *graph && self.composed == composed
    }
}

pub(super) fn prepare(shell: &mut Shell, cx: &mut Context<Shell>) {
    let Some(db) = shell.route.workspace().active() else {
        return;
    };
    let (OpenState::Open, PreferencesState::Loaded(prefs)) = (db.state(), db.preferences()) else {
        return;
    };
    let id = db.id();
    // Cold catalogs cannot assign colours. Only request the full catalog
    // here if there are already nodes to colour.
    let (assigned, request_catalog) = match db.catalog() {
        CatalogState::Loaded(catalog) => (assign(catalog, prefs), false),
        _ => (
            None,
            db.graph(DatabaseTab::Query)
                .is_some_and(|model| !model.nodes().is_empty()),
        ),
    };
    let colours = assigned.as_ref().unwrap_or(&prefs.label_colours);
    let composed = db.is_composed();
    let refresh = shell.query.get_mut(id).is_some_and(|tab| {
        if tab
            .applied_style
            .as_ref()
            .is_some_and(|style| style.matches(colours, &prefs.graph_style, composed))
        {
            return false;
        }
        tab.applied_style = Some(AppliedStyle {
            colours: colours.clone(),
            graph: prefs.graph_style.clone(),
            composed,
        });
        true
    });

    if request_catalog {
        tabs::ensure_catalog(shell, id, cx);
    }
    if let Some(colours) = assigned {
        shell.change_preferences(id, |prefs| prefs.label_colours = colours, cx);
    }
    if refresh {
        views::graph::restyle(shell, id, cx);
        views::table::restyle(shell, id, cx);
    }
}

fn assign(catalog: &Catalog, prefs: &DatabasePreferences) -> Option<LabelColours> {
    let neutral: BTreeSet<String> = prefs
        .graph_style
        .labels
        .iter()
        .filter(|(_, style)| style.neutral)
        .map(|(label, _)| label.clone())
        .collect();
    let colours = assign_label_colours_except(&prefs.label_colours, catalog, &neutral);
    (colours != prefs.label_colours).then_some(colours)
}

#[cfg(test)]
mod tests;
