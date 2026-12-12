//! The inspector's state for each open database, and how it loads.
//!
//! [`prepare`] runs before every frame. When the element the inspector shows
//! changes, the database's state is made again: the old runners are dropped,
//! which cancels anything they were reading, and the new element is read
//! through the session off the UI thread (`relatitor_core::inspect`). While it
//! reads, a node the last result holds is shown at once from the result.

use std::collections::{HashMap, HashSet};

use gpui::{AppContext as _, ClipboardItem, Context, Entity, Subscription, px};
use relatitor_core::graph::explore::Direction;
use relatitor_core::graph::{GraphModel, GraphNode, GraphRelationship};
use relatitor_core::inspect::expand::ExpandRequest;
use relatitor_core::inspect::{
    self, Neighbour, NeighbourGroup, NodeDetails, RelationshipDetails, parse_element_id,
};
use relatitor_core::result::{self, Value};
use relatitor_core::session::{RunOptions, Session};
use relatitor_core::settings::Guardrails;
use relatitor_core::shell::{
    DatabaseId, DatabaseTab, OpenState, ResultSlot, RightPanel, Scope, Selected,
};

use crate::icons::Icon;
use crate::query_runner::{QueryRunner, RunEvent, RunState};
use crate::shell::{Shell, StatusMessage};
use crate::ui::pill::PillTone;
use crate::ui::virtual_list::VirtualListState;

/// The height of one row of the relationship list and of the list of a
/// selection of several.
pub const ROW_HEIGHT: f32 = 26.;

/// The most rows the relationship list shows before it scrolls.
pub const VISIBLE_ROWS: usize = 12;

/// The inspector of every open database, by id.
#[derive(Default)]
pub struct InspectorStates {
    by_database: HashMap<DatabaseId, InspectorState>,
}

impl InspectorStates {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, id: DatabaseId) -> Option<&InspectorState> {
        self.by_database.get(&id)
    }

    pub fn get_mut(&mut self, id: DatabaseId) -> Option<&mut InspectorState> {
        self.by_database.get_mut(&id)
    }

    /// Forgets the inspector of `id`. Dropping its runners cancels what they
    /// were reading.
    pub fn drop_for(&mut self, id: DatabaseId) {
        self.by_database.remove(&id);
    }

    /// How many relationships of `node` an expansion of `request` can read,
    /// when database `id`'s inspector has read that node's groups (issue
    /// #33): the sum of the groups it follows. None when it has not.
    pub fn expansion_size(&self, id: DatabaseId, request: &ExpandRequest) -> Option<u64> {
        let state = self.by_database.get(&id)?;
        let Details::Node(details) = &state.details else {
            return None;
        };
        if details.node.id != request.node {
            return None;
        }
        Some(
            details
                .groups
                .iter()
                .filter(|g| request.rel_type.as_ref().is_none_or(|t| *t == g.rel_type))
                .filter(|g| match request.direction {
                    Direction::Both => true,
                    Direction::Outgoing => g.outgoing,
                    Direction::Incoming => !g.outgoing,
                })
                .map(|g| g.count)
                .sum(),
        )
    }
}

/// What the inspector has read about the element it shows.
#[derive(Debug, Clone, PartialEq)]
pub enum Details {
    /// Nothing to read: no element, several, or a label or type, which come
    /// from the catalog.
    Nothing,
    /// Reading. The node or relationship as the last result holds it, if it
    /// does, to show at once.
    Loading {
        node: Option<result::Node>,
        relationship: Option<result::Relationship>,
    },
    Node(NodeDetails),
    Relationship(RelationshipDetails),
    /// The store has no element with this id, or the id is not one.
    NotFound,
    /// The read failed, timed out or was refused: why, in words.
    Failed(String),
}

/// One group of a node's relationships as the list shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupView {
    pub group: NeighbourGroup,
    pub open: bool,
    /// The neighbours read so far, page by page.
    pub loaded: Vec<Neighbour>,
}

impl GroupView {
    /// How many of the group are not read yet.
    pub fn remaining(&self) -> u64 {
        self.group.count.saturating_sub(self.loaded.len() as u64)
    }
}

/// One row of the relationship list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelRow {
    /// A group's heading: its direction, type and count. A click opens or
    /// closes it.
    Header(usize),
    /// A neighbour of an open group: (group, index in its loaded neighbours).
    Neighbour(usize, usize),
    /// "Show more" under an open group that has more than it has read.
    More(usize),
}

/// The rows of the relationship list: each group's heading, and for an open
/// group the neighbours it has read and a Show more row while there are more.
pub fn relationship_rows(groups: &[GroupView]) -> Vec<RelRow> {
    let mut rows = Vec::new();
    for (g, group) in groups.iter().enumerate() {
        rows.push(RelRow::Header(g));
        if group.open {
            rows.extend((0..group.loaded.len()).map(|n| RelRow::Neighbour(g, n)));
            if group.remaining() > 0 {
                rows.push(RelRow::More(g));
            }
        }
    }
    rows
}

/// One database's inspector.
pub struct InspectorState {
    /// The element read, or none: for several elements, a label or a type
    /// nothing is read.
    pub(super) showing: Option<Selected>,
    pub(super) details: Details,
    pub(super) groups: Vec<GroupView>,
    /// The group whose next page is being read.
    pub(super) loading_group: Option<usize>,
    /// The relationship list.
    pub(super) rows: VirtualListState,
    /// The list of a selection of several elements.
    pub(super) many: VirtualListState,
    /// The property rows shown whole (long text, collections).
    pub(super) open_values: HashSet<String>,
    node: Entity<QueryRunner<Option<NodeDetails>>>,
    relationship: Entity<QueryRunner<Option<RelationshipDetails>>>,
    more: Entity<QueryRunner<Vec<Neighbour>>>,
    _subscriptions: Vec<Subscription>,
}

impl InspectorState {
    pub fn details(&self) -> &Details {
        &self.details
    }

    pub fn groups(&self) -> &[GroupView] {
        &self.groups
    }

    #[cfg_attr(not(test), allow(dead_code))] // The tests read it.
    pub fn showing(&self) -> Option<&Selected> {
        self.showing.as_ref()
    }

    /// Whether anything is being read.
    #[cfg_attr(not(test), allow(dead_code))] // The tests read it.
    pub fn is_busy(&self, cx: &gpui::App) -> bool {
        self.node.read(cx).is_busy()
            || self.relationship.read(cx).is_busy()
            || self.more.read(cx).is_busy()
    }

    fn set_rows(&mut self) {
        self.rows.set_count(relationship_rows(&self.groups).len());
    }
}

/// The options the inspector's statements run with: the default guardrails'
/// timeout, never the Query tab's, and the session's own safe mode, so
/// reading never reopens the store (ADR-0048).
fn options(session: &Session) -> RunOptions {
    RunOptions {
        safe_mode: session.safe_mode(),
        ..RunOptions::from(&Guardrails::default())
    }
}

/// What the inspector of the database showing must read: the one selected
/// element, or nothing for several or none.
fn target(shell: &Shell) -> Option<(DatabaseId, Option<Selected>)> {
    let db = shell.route.workspace().active()?;
    if db.state() != &OpenState::Open {
        return None;
    }
    let elements = db.selected_elements();
    let one = (!elements.is_many())
        .then(|| elements.first().cloned())
        .flatten();
    Some((db.id(), one))
}

/// Before the shell is drawn: when the inspector shows, starts reading the
/// element it shows if that changed, and the catalog for a label or a type.
pub fn prepare(shell: &mut Shell, cx: &mut Context<Shell>) {
    if shell.route.scope() != Scope::Database
        || shell.route.panels(&shell.layout).right != Some(RightPanel::Inspector)
    {
        return;
    }
    let Some((id, selected)) = target(shell) else {
        return;
    };
    let many = shell
        .route
        .workspace()
        .get(id)
        .map_or(0, |db| db.selected_elements().len());
    if matches!(
        selected,
        Some(Selected::Label(_) | Selected::RelationshipType(_))
    ) {
        crate::shell::tabs::ensure_catalog(shell, id, cx);
    }
    match shell.inspector.get_mut(id) {
        Some(state) if state.showing == selected => {
            if state.many.count() != many {
                state.many.set_count(many);
            }
        }
        _ => start(shell, id, selected, cx),
    }
}

/// Makes the inspector of `id` again for `selected`, and starts reading it.
fn start(shell: &mut Shell, id: DatabaseId, selected: Option<Selected>, cx: &mut Context<Shell>) {
    let node = cx.new(|_| QueryRunner::<Option<NodeDetails>>::new());
    let relationship = cx.new(|_| QueryRunner::<Option<RelationshipDetails>>::new());
    let more = cx.new(|_| QueryRunner::<Vec<Neighbour>>::new());
    let subscriptions = vec![
        cx.observe(&node, |_, _, cx| cx.notify()),
        cx.observe(&relationship, |_, _, cx| cx.notify()),
        cx.observe(&more, |_, _, cx| cx.notify()),
        cx.subscribe(&node, move |shell, _, event: &RunEvent, cx| {
            if *event == RunEvent::Done {
                node_done(shell, id, cx);
            }
        }),
        cx.subscribe(&relationship, move |shell, _, event: &RunEvent, cx| {
            if *event == RunEvent::Done {
                relationship_done(shell, id, cx);
            }
        }),
        cx.subscribe(&more, move |shell, _, event: &RunEvent, cx| {
            if *event == RunEvent::Done {
                more_done(shell, id, cx);
            }
        }),
    ];
    let Some(db) = shell.route.workspace().get(id) else {
        return;
    };
    let many = db.selected_elements().len();
    let from_result = match db.result() {
        ResultSlot::Ready(result) => Some(result.as_ref()),
        _ => None,
    };
    let element_id = match &selected {
        Some(Selected::Node(key) | Selected::Relationship(key)) => Some(parse_element_id(key)),
        _ => None,
    };
    let details = match (&selected, element_id) {
        (_, Some(None)) => Details::NotFound,
        (Some(Selected::Node(_)), Some(Some(n))) => Details::Loading {
            node: from_result.and_then(|r| inspect::node_in_result(r, n)),
            relationship: None,
        },
        (Some(Selected::Relationship(_)), Some(Some(r))) => Details::Loading {
            node: None,
            relationship: from_result.and_then(|res| inspect::relationship_in_result(res, r)),
        },
        _ => Details::Nothing,
    };
    let session_options = db.session().map(options);
    // The new state replaces the old one, whose runners' drop cancels them.
    shell.inspector.by_database.insert(
        id,
        InspectorState {
            showing: selected.clone(),
            details,
            groups: Vec::new(),
            loading_group: None,
            rows: VirtualListState::fixed(0, px(ROW_HEIGHT)),
            many: VirtualListState::fixed(many, px(ROW_HEIGHT)),
            open_values: HashSet::new(),
            node: node.clone(),
            relationship: relationship.clone(),
            more,
            _subscriptions: subscriptions,
        },
    );
    let (Some(session), Some(options), Some(Some(element))) = (
        shell.route.workspace().get(id).and_then(|db| db.session()),
        session_options,
        element_id,
    ) else {
        return;
    };
    let refused = match selected {
        Some(Selected::Node(_)) => node.update(cx, |runner, cx| {
            runner.start(cx, || inspect::load_node(session, element, options))
        }),
        Some(Selected::Relationship(_)) => relationship.update(cx, |runner, cx| {
            runner.start(cx, || inspect::load_relationship(session, element, options))
        }),
        _ => Ok(()),
    };
    if refused.is_err() {
        log::warn!("inspector: a new runner refused to start");
    }
}

/// The words for a read that did not finish, or none when it was stopped
/// (a newer selection replaced it).
fn ended(state: &RunState) -> Option<String> {
    match state {
        RunState::Failed(err) => Some(err.to_string()),
        RunState::TimedOut { limit } => Some(format!(
            "Reading stopped after {} s, the timeout.",
            limit.as_secs()
        )),
        _ => None,
    }
}

fn node_done(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(state) = shell.inspector.get_mut(id) else {
        return;
    };
    let (run, result) = state.node.update(cx, |runner, _| {
        (runner.state().clone(), runner.take_result())
    });
    state.details = match (result, ended(&run)) {
        (Some(Some(details)), _) => {
            state.groups = details
                .groups
                .iter()
                .enumerate()
                .map(|(g, group)| {
                    let loaded = details.first_pages.get(g).cloned();
                    GroupView {
                        group: group.clone(),
                        open: loaded.is_some(),
                        loaded: loaded.unwrap_or_default(),
                    }
                })
                .collect();
            state.set_rows();
            Details::Node(details)
        }
        (Some(None), _) => Details::NotFound,
        (None, Some(why)) => Details::Failed(why),
        (None, None) => return,
    };
    cx.notify();
}

fn relationship_done(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(state) = shell.inspector.get_mut(id) else {
        return;
    };
    let (run, result) = state.relationship.update(cx, |runner, _| {
        (runner.state().clone(), runner.take_result())
    });
    state.details = match (result, ended(&run)) {
        (Some(Some(details)), _) => Details::Relationship(details),
        (Some(None), _) => Details::NotFound,
        (None, Some(why)) => Details::Failed(why),
        (None, None) => return,
    };
    cx.notify();
}

fn more_done(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(state) = shell.inspector.get_mut(id) else {
        return;
    };
    let page = state.more.update(cx, |runner, _| runner.take_result());
    if let (Some(page), Some(g)) = (page, state.loading_group)
        && let Some(group) = state.groups.get_mut(g)
    {
        group.loaded.extend(page);
    }
    state.loading_group = None;
    state.set_rows();
    cx.notify();
}

impl Shell {
    /// Reads the next page of group `g` of the node database `id`'s inspector
    /// shows: at most one page, and only one page at a time.
    pub(super) fn inspector_show_more(&mut self, id: DatabaseId, g: usize, cx: &mut Context<Self>) {
        let Some(session) = self.route.workspace().get(id).and_then(|db| db.session()) else {
            return;
        };
        let Some(state) = self.inspector.get_mut(id) else {
            return;
        };
        let Details::Node(details) = &state.details else {
            return;
        };
        let Some(group) = state.groups.get(g) else {
            return;
        };
        if state.loading_group.is_some() || group.remaining() == 0 {
            return;
        }
        let (node, skip, group) = (details.node.id, group.loaded.len(), group.group.clone());
        let options = options(session);
        let started = state.more.update(cx, |runner, cx| {
            runner.start(cx, || {
                inspect::load_neighbours(session, node, &group, skip, options)
            })
        });
        if started.is_ok() {
            state.loading_group = Some(g);
            state.set_rows();
        }
        cx.notify();
    }

    /// Opens or closes group `g`. Opening one that has read nothing reads its
    /// first page.
    pub(super) fn inspector_toggle_group(
        &mut self,
        id: DatabaseId,
        g: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.inspector.get_mut(id) else {
            return;
        };
        let Some(group) = state.groups.get_mut(g) else {
            return;
        };
        group.open = !group.open;
        let read_first = group.open && group.loaded.is_empty();
        state.set_rows();
        if read_first {
            self.inspector_show_more(id, g, cx);
        }
        cx.notify();
    }

    /// Shows a property's whole value, or folds it again.
    pub(super) fn inspector_toggle_value(
        &mut self,
        id: DatabaseId,
        key: &str,
        cx: &mut Context<Self>,
    ) {
        if let Some(state) = self.inspector.get_mut(id) {
            if !state.open_values.remove(key) {
                state.open_values.insert(key.to_owned());
            }
            cx.notify();
        }
    }

    /// Selects `node`, and adds it to database `id`'s Query graph, with
    /// `also` and `relationships`, when the graph does not hold them: a click
    /// on a neighbour or on a relationship's end.
    pub(super) fn inspector_go_to(
        &mut self,
        id: DatabaseId,
        node: &result::Node,
        also: &[result::Node],
        relationships: &[result::Relationship],
        cx: &mut Context<Self>,
    ) {
        let mut nodes = also.to_vec();
        nodes.push(node.clone());
        self.add_to_query_graph(id, &nodes, relationships, cx);
        if let Some(db) = self.route.workspace_mut().get_mut(id) {
            db.select(Some(Selected::Node(node.id.to_string())));
        }
        cx.notify();
    }

    /// Adds the nodes and relationships database `id`'s Query graph does not
    /// hold, and shows them on its surface when it shows the Query graph.
    /// Once the Query tab has a result they are recorded in its exploration
    /// (issue #33), so a restyle or hiding a label keeps them; before that
    /// they are added to the graph as it is.
    pub(in crate::shell) fn add_to_query_graph(
        &mut self,
        id: DatabaseId,
        nodes: &[result::Node],
        relationships: &[result::Relationship],
        cx: &mut Context<Self>,
    ) {
        if crate::shell::tabs::query::views::graph::add_to_view(self, id, nodes, relationships, cx)
        {
            return;
        }
        let shows_query = self.surfaces.tab_of(id) == Some(DatabaseTab::Query);
        let Some(model) = self
            .route
            .workspace_mut()
            .get_mut(id)
            .and_then(|db| db.graph_mut(DatabaseTab::Query))
        else {
            return;
        };
        let (new_nodes, new_relationships) = missing_from(model, nodes, relationships);
        if new_nodes.is_empty() && new_relationships.is_empty() {
            return;
        }
        if let Err(err) = model.add(new_nodes.clone(), new_relationships.clone()) {
            log::warn!("inspector: could not add to the graph: {err}");
            return;
        }
        if shows_query && let Some(surface) = self.surfaces.get(id).cloned() {
            surface.update(cx, |surface, _| {
                if let Err(err) = surface.add(new_nodes, new_relationships) {
                    log::warn!("inspector: could not add to the graph page: {err}");
                }
            });
        }
    }

    /// Copies `text` and says on the status bar what was copied.
    pub(super) fn inspector_copy(&mut self, text: String, what: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        let message = StatusMessage {
            text: format!("Copied {what}").into(),
            icon: Icon::Copy,
            tone: PillTone::Neutral,
        };
        self.update_status_bar(cx, |bar| bar.set_message(Some(message)));
    }

    /// Copy as JSON: the element the inspector shows, in the typed form.
    pub(super) fn inspector_copy_json(&mut self, cx: &mut Context<Self>) {
        if let Some((text, what)) = self.inspector_json(cx) {
            self.inspector_copy(text, &what, cx);
        }
    }

    /// Copy Cypher: a statement that matches the element by id.
    pub(super) fn inspector_copy_cypher(&mut self, cx: &mut Context<Self>) {
        let Some((_, Some(selected))) = target(self) else {
            return;
        };
        if let Some(text) = inspect::cypher_to_copy(&selected) {
            let what = format!(
                "a statement that matches the {}",
                selected.kind().to_lowercase()
            );
            self.inspector_copy(text, &what, cx);
        }
    }

    /// The JSON Copy as JSON gives, and words for what it is.
    pub(super) fn inspector_json(&self, _cx: &gpui::App) -> Option<(String, String)> {
        let (id, selected) = target(self)?;
        let selected = selected?;
        let state = self.inspector.get(id)?;
        let value = match (&selected, &state.details) {
            (_, Details::Node(d)) => Value::Node(d.node.clone()),
            (_, Details::Relationship(d)) => Value::Relationship(d.relationship.clone()),
            (_, Details::Loading { node: Some(n), .. }) => Value::Node(n.clone()),
            (
                _,
                Details::Loading {
                    relationship: Some(r),
                    ..
                },
            ) => Value::Relationship(r.clone()),
            (Selected::Label(_) | Selected::RelationshipType(_), _) => {
                let catalog = self.route.workspace().get(id)?.catalog().catalog()?;
                let details = inspect::type_details(catalog, &selected)?;
                return Some((
                    inspect::type_json(&details),
                    format!("the {} as JSON", selected.kind().to_lowercase()),
                ));
            }
            _ => return None,
        };
        Some((
            inspect::element_json(&value),
            format!("the {} as JSON", selected.kind().to_lowercase()),
        ))
    }
}

/// The nodes and relationships of `nodes` and `relationships` that `model`
/// does not hold, as the surface draws them, each once. A relationship whose
/// ends will not both be in the graph is left out.
pub fn missing_from(
    model: &mut GraphModel,
    nodes: &[result::Node],
    relationships: &[result::Relationship],
) -> (Vec<GraphNode>, Vec<GraphRelationship>) {
    let mut new_nodes: Vec<GraphNode> = Vec::new();
    for node in nodes {
        let key = node.id.to_string();
        if model.node(&key).is_none() && !new_nodes.iter().any(|n| n.id == key) {
            let drawn = model.node_from_result(node);
            new_nodes.push(drawn);
        }
    }
    let present = |key: &str, model: &GraphModel| {
        model.node(key).is_some() || new_nodes.iter().any(|n| n.id == key)
    };
    let mut new_relationships: Vec<GraphRelationship> = Vec::new();
    for rel in relationships {
        let drawn = GraphModel::relationship_from_result(rel);
        if model.relationship(&drawn.id).is_none()
            && !new_relationships.iter().any(|r| r.id == drawn.id)
            && present(&drawn.from, model)
            && present(&drawn.to, model)
        {
            new_relationships.push(drawn);
        }
    }
    (new_nodes, new_relationships)
}
