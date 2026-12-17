//! The inspector (issue #31): the right-hand panel that shows what is
//! selected (`docs/design/screens.md`, "Shell" and "Inspector for a node").
//!
//! One selection source: the database's selection in the core workspace
//! (`db.selected_elements()`, its first element `db.selection()`). The graph,
//! the table's chips, the legend and the inspector's own links all set it; the
//! inspector draws it.
//!
//! - A node ([`node`]): label chips, caption, element id, properties drawn by
//!   type (vectors as stripes, ADR-0019), a note when two vector properties
//!   are identical, the actions, and the relationships grouped by type and
//!   direction in the shared virtual list (#132), read a page at a time.
//!   Find similar ([`similar`], issue #52) lists its nearest neighbours
//!   through a vector index on one of its labels.
//! - A relationship ([`relationship`]): its type, its two ends as chips and
//!   its properties.
//! - In edit mode [`fields`] stages properties and labels for a single
//!   node or properties for a single relationship (#68).
//! - A label or relationship type ([`schema_type`]): from the catalog, with
//!   Show on schema graph and Open in Schema (issue #252).
//! - Several elements ([`many`]): a count and a list; a click narrows to one.
//!
//! Reading happens off the UI thread ([`state`]).

pub(super) mod fields;
mod many;
mod node;
mod relationship;
mod schema_type;
mod similar;
mod state;

#[cfg(test)]
mod tests;

use gpui::{AnyElement, Context, Div, SharedString, Window, actions, div, prelude::*, px};
use relatitor_core::graph::{LABEL_SLOTS, style};
use relatitor_core::result::{self, Value};
use relatitor_core::shell::{DatabaseId, DatabaseTab, OpenDatabase, OpenState, Selected};

pub use similar::SimilarStates;
pub use state::InspectorStates;
pub(super) use state::prepare as prepare_state;

use super::registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError};
use crate::icons::Icon;
use crate::shell::Shell;
use crate::theme::{ActiveTheme, Theme};
use crate::typography::SMALL;
use crate::ui::empty_state::EmptyState;
use crate::ui::section_caption::SectionCaption;

actions!(
    inspector,
    [
        /// Copy the selected element as JSON.
        CopyJson,
        /// Copy a statement that matches the selected element by id.
        CopyCypher,
        /// Open a statement that matches the selected element in the Query
        /// tab, with its id as the `$id` parameter.
        OpenInQuery,
        /// Find the selected node's nearest neighbours through a vector index.
        FindSimilar,
        /// Show the selected label or relationship type on the Overview's
        /// schema graph.
        ShowOnSchemaGraph,
        /// Open the Schema tab filtered to the selected label or relationship
        /// type.
        OpenInSchema,
    ]
);

/// Before the shell is drawn: starts reading the element the inspector shows
/// when it changed.
pub fn prepare(shell: &mut Shell, _window: &mut Window, cx: &mut Context<Shell>) {
    prepare_state(shell, cx);
    if let Some(id) = shell.workspace().active_id()
        && !shell.property_target_current(id)
    {
        shell.close_property_target(id);
    }
    similar::prepare(shell, cx);
}

/// The colour slot of a chip for a node with `labels` (ADR-0017): its first
/// label's saved slot once the database's preferences are loaded
/// (`graph::style::label_slot`, issue #30), so the chip matches the graph and
/// the table; before that, the slot the label has in the graph of the tab
/// showing, else in the Query graph (`many::row_graphs`), or the neutral when
/// neither has a node with that label.
fn chip_slot(db: &OpenDatabase, labels: &[String]) -> u32 {
    if let Some(colours) = db.label_colours() {
        return style::label_slot(Some(colours), labels);
    }
    let Some(first) = labels.first() else {
        return LABEL_SLOTS;
    };
    many::row_graphs(db)
        .into_iter()
        .flatten()
        .find_map(|model| {
            model
                .nodes()
                .iter()
                .find(|n| n.labels.first() == Some(first))
                .map(|n| n.slot)
        })
        .unwrap_or(LABEL_SLOTS)
}

/// A label chip: the label on its colour, with the label's ink.
fn label_chip(label: &str, slot: u32, theme: &Theme) -> Div {
    let colour = theme.label(slot as usize);
    SMALL
        .apply(div())
        .flex_none()
        .px(px(6.))
        .rounded(px(9.))
        .bg(colour.fill)
        .text_color(colour.ink)
        .child(SharedString::from(label.to_owned()))
}

/// A relationship type chip: the type in a neutral outline.
fn type_chip(rel_type: &str, theme: &Theme) -> Div {
    SMALL
        .apply(div())
        .flex_none()
        .px(px(6.))
        .rounded(px(9.))
        .border_1()
        .border_color(theme.line_strong)
        .text_color(theme.muted)
        .child(SharedString::from(rel_type.to_owned()))
}

/// A node's caption: its `name`, `title` or `caption`, else `#id`.
pub(in crate::shell) fn caption(node: &result::Node) -> String {
    result::CAPTION_KEYS
        .iter()
        .find_map(|key| match node.properties.get(*key) {
            Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
            _ => None,
        })
        .unwrap_or_else(|| format!("#{}", node.id))
}

/// A muted line of words, as the inspector says what it is waiting for.
fn note(text: impl Into<SharedString>, theme: &Theme) -> Div {
    SMALL
        .apply(div())
        .px(px(12.))
        .py(px(4.))
        .text_color(theme.muted)
        .child(text.into())
}

/// Reuse the inspector's selection read for a plotted vector.
pub(in crate::shell) fn selected_vector_node(
    shell: &Shell,
    id: DatabaseId,
) -> Option<&result::Node> {
    match shell.inspector.get(id)?.details() {
        state::Details::Node(details) => Some(&details.node),
        state::Details::Loading {
            node: Some(node), ..
        } => Some(node),
        _ => None,
    }
}

/// The inspector panel's content for the database showing.
pub fn render(shell: &Shell, window: &mut Window, cx: &mut Context<Shell>) -> AnyElement {
    let theme = cx.theme().clone();
    if let Some(panel) = crate::shell::tabs::reader::inspector(shell, cx) {
        return panel;
    }
    if let Some(panel) = crate::shell::tabs::vectors::inspector(shell, cx) {
        return panel;
    }
    let db = shell.route.workspace().active();
    if let Some(panel) = db.and_then(|db| fields::property_panel(shell, db, cx)) {
        return panel;
    }
    let elements = db.map(|db| db.selected_elements().clone());
    let body = match (db, elements) {
        (Some(db), Some(elements)) if elements.is_many() => many::render(shell, db, &elements, cx),
        (Some(db), Some(elements)) => match elements.first() {
            Some(Selected::Node(_)) => node::render(shell, db, window, cx),
            Some(Selected::Relationship(_)) => relationship::render(shell, db, cx),
            Some(selected @ (Selected::Label(_) | Selected::RelationshipType(_))) => {
                schema_type::render(db, selected, &theme, cx)
            }
            None => nothing_selected(),
        },
        _ => nothing_selected(),
    };
    div()
        .id("inspector")
        .debug_selector(|| "inspector".into())
        .flex()
        .flex_col()
        .pb(px(12.))
        .on_action(cx.listener(|shell, _: &CopyJson, _, cx| shell.inspector_copy_json(cx)))
        .on_action(cx.listener(|shell, _: &CopyCypher, _, cx| shell.inspector_copy_cypher(cx)))
        .on_action(cx.listener(|shell, _: &OpenInQuery, _, cx| shell.inspector_open_in_query(cx)))
        .on_action(cx.listener(|shell, _: &FindSimilar, _, cx| shell.find_similar_selected(cx)))
        .child(SectionCaption::new("Inspector").rule())
        .child(body)
        .into_any_element()
}

fn nothing_selected() -> AnyElement {
    div()
        .pt(px(24.))
        .debug_selector(|| "inspector-empty".into())
        .child(
            EmptyState::new(Icon::Info, "Nothing selected")
                .message("Select a node, relationship or type to see it here."),
        )
        .into_any_element()
}

/// The inspector's actions. Each changes only the clipboard or the Query
/// tab's editor and runs nothing, so none maps to a Relate command; none has
/// a shortcut. Copy Cypher gives a statement that matches by id, with the id
/// written in by the core, which `relate query` runs as pasted. Open in Query
/// (issue #243) loads the same match into the Query tab with the id as the
/// `$id` parameter in the Params panel.
pub fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    r.register(ActionEntry::new::<CopyJson>(
        "inspector.copy_json",
        "Copy the selected element as JSON",
        ActionScope::Inspector,
        MapsTo::AppOnly,
    ))?;
    r.register(ActionEntry::new::<CopyCypher>(
        "inspector.copy_cypher",
        "Copy a statement that matches the selected element",
        ActionScope::Inspector,
        MapsTo::AppOnly,
    ))?;
    r.register(ActionEntry::new::<OpenInQuery>(
        "inspector.open_in_query",
        "Open a statement that matches the selected element in the Query tab",
        ActionScope::Inspector,
        MapsTo::AppOnly,
    ))
}

/// Find similar (issue #52): runs `db.index.vector.queryNodes` with the
/// selected node's own vector. No shortcut.
pub fn register_similar_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    r.register(ActionEntry::new::<FindSimilar>(
        "inspector.find_similar",
        "Find nodes similar to the selected node through a vector index",
        ActionScope::Inspector,
        MapsTo::Relate("db.index.vector.queryNodes"),
    ))
}

/// Show on schema graph and Open in Schema (issue #252): from a selected
/// label or relationship type to the Overview's schema graph, with it
/// selected there, or to the Schema tab filtered to it. Each changes only
/// what the window shows and runs nothing, so neither maps to a Relate
/// command; neither has a shortcut.
pub fn register_schema_link_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    r.register(ActionEntry::new::<ShowOnSchemaGraph>(
        "inspector.show_on_schema_graph",
        "Show the selected label or type on the Overview's schema graph",
        ActionScope::Inspector,
        MapsTo::AppOnly,
    ))?;
    r.register(ActionEntry::new::<OpenInSchema>(
        "inspector.open_in_schema",
        "Open the selected label or type in the Schema tab",
        ActionScope::Inspector,
        MapsTo::AppOnly,
    ))
}

/// The handlers of Show on schema graph and Open in Schema, on the shell's
/// root, so the palette reaches them wherever the focus is.
pub(in crate::shell) fn on_schema_link_actions<E: InteractiveElement>(
    this: E,
    cx: &mut Context<Shell>,
) -> E {
    this.on_action(
        cx.listener(|shell, _: &ShowOnSchemaGraph, _, cx| shell.show_selected_on_schema_graph(cx)),
    )
    .on_action(cx.listener(|shell, _: &OpenInSchema, _, cx| shell.open_selected_in_schema(cx)))
}

/// The database showing and its one selected label or relationship type,
/// when it is open and that is what is selected.
fn selected_schema_type(shell: &Shell) -> Option<(DatabaseId, Selected)> {
    let db = shell.route.workspace().active()?;
    if db.state() != &OpenState::Open {
        return None;
    }
    let elements = db.selected_elements();
    if elements.is_many() {
        return None;
    }
    match elements.first()? {
        selected @ (Selected::Label(_) | Selected::RelationshipType(_)) => {
            Some((db.id(), selected.clone()))
        }
        _ => None,
    }
}

impl Shell {
    /// Show on schema graph: the Overview of the database showing, the
    /// selected label or relationship type kept as the selection, which the
    /// schema graph mirrors as its node or arrows once it is built. Does
    /// nothing unless one label or type is selected.
    pub(in crate::shell) fn show_selected_on_schema_graph(&mut self, cx: &mut Context<Self>) {
        let Some((id, selected)) = selected_schema_type(self) else {
            return;
        };
        if let Some(db) = self.route.workspace_mut().get_mut(id) {
            db.select(Some(selected));
        }
        self.select_tab(DatabaseTab::Overview, cx);
    }

    /// Open in Schema: the Schema tab of the database showing, filtered to
    /// the selected label or relationship type. Does nothing unless one label
    /// or type is selected.
    pub(in crate::shell) fn open_selected_in_schema(&mut self, cx: &mut Context<Self>) {
        let Some((id, selected)) = selected_schema_type(self) else {
            return;
        };
        self.open_schema_at(id, selected.key(), cx);
    }
}
