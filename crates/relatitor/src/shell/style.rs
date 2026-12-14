//! Label colours and graph style per database (issue #30, ADR-0017,
//! ADR-0031). Once the shell loads preferences, assign any free slots to
//! new labels by count, preserving saved slots. Apply changes to the
//! Query graph and table chips.

use std::collections::BTreeSet;

use gpui::Context;
use relatitor_core::graph::style::assign_label_colours_except;
use relatitor_core::settings::{DatabasePreferences, GraphStyle, LabelColours};
use relatitor_core::shell::{DatabaseId, DatabaseTab, OpenState, PreferencesState};

use super::{Shell, tabs, tabs::query::views};

pub(super) struct AppliedStyle {
    colours: LabelColours,
    graph: GraphStyle,
}

impl AppliedStyle {
    fn matches(&self, prefs: &DatabasePreferences) -> bool {
        self.colours == prefs.label_colours && self.graph == prefs.graph_style
    }
}

pub(super) fn prepare(shell: &mut Shell, cx: &mut Context<Shell>) {
    let Some(db) = shell.route.workspace().active() else {
        return;
    };
    let id = db.id();
    if !matches!(db.preferences(), PreferencesState::Loaded(_)) || db.state() != &OpenState::Open {
        return;
    }
    // The catalog is read when there is something to colour: the Query graph
    // has nodes. The Overview, the Schema tab and completion read it too; a
    // database that only opens does not start counting here.
    let has_nodes = db
        .graph(DatabaseTab::Query)
        .is_some_and(|model| !model.nodes().is_empty());
    if has_nodes && !db.catalog().is_loaded() {
        tabs::ensure_catalog(shell, id, cx);
    }
    assign(shell, id, cx);
    if let Some(tab) = shell.query.get_mut(id)
        && let Some(db) = shell.route.workspace().get(id)
        && let PreferencesState::Loaded(prefs) = db.preferences()
        && !tab
            .applied_style
            .as_ref()
            .is_some_and(|style| style.matches(prefs))
    {
        tab.applied_style = Some(AppliedStyle {
            colours: prefs.label_colours.clone(),
            graph: prefs.graph_style.clone(),
        });
        views::graph::restyle(shell, id, cx);
        views::table::restyle(shell, id, cx);
    }
}

/// Gives labels of database `id`'s catalog without a slot the free ones, once
/// the catalog has loaded, and saves any new assignments.
fn assign(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(db) = shell.route.workspace().get(id) else {
        return;
    };
    let (Some(catalog), PreferencesState::Loaded(prefs)) = (
        db.catalog()
            .is_loaded()
            .then(|| db.catalog().catalog())
            .flatten(),
        db.preferences(),
    ) else {
        return;
    };
    let neutral: BTreeSet<String> = prefs
        .graph_style
        .labels
        .iter()
        .filter(|(_, style)| style.neutral)
        .map(|(label, _)| label.clone())
        .collect();
    let colours = assign_label_colours_except(&prefs.label_colours, catalog, &neutral);
    if colours != prefs.label_colours {
        shell.change_preferences(id, |prefs| prefs.label_colours = colours, cx);
    }
}

#[cfg(test)]
mod tests;
