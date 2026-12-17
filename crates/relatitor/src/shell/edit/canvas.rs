//! Canvas proposals are scoped to the writer lease and the Query graph.
//! DrawInteraction removes the provisional edge before Rust sees the event.
use super::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError, Shell};
use crate::shell::tabs::query::ResultView;
use gpui::{AppContext as _, Context, Window, actions};
use relatitor_core::{
    edit::{
        Change, TempId,
        canvas::{self, Gesture},
    },
    graph::{
        GraphModel, Point, Selection,
        bridge::{FromPage, Popup, PopupField, PopupItem, PopupKind, Target},
    },
    shell::{DatabaseId, DatabaseTab, Scope},
};
use std::{collections::BTreeMap, rc::Rc};

actions!(
    graph,
    [
        CreateGraphNode,
        DrawRelationship,
        EditGraphElement,
        DeleteGraphElements
    ]
);

pub fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    r.register(ActionEntry::new::<CreateGraphNode>(
        "graph.create",
        "Stage a new graph node",
        ActionScope::Database,
        MapsTo::AppOnly,
    ))?;
    r.register(ActionEntry::new::<DrawRelationship>(
        "graph.draw",
        "Draw a relationship",
        ActionScope::Database,
        MapsTo::AppOnly,
    ))?;
    r.register(ActionEntry::new::<EditGraphElement>(
        "graph.edit",
        "Edit a graph property",
        ActionScope::Database,
        MapsTo::AppOnly,
    ))?;
    r.register(ActionEntry::new::<DeleteGraphElements>(
        "graph.delete",
        "Stage deletion of selected graph elements",
        ActionScope::Database,
        MapsTo::AppOnly,
    ))
}

#[derive(Default)]
pub(in crate::shell) struct Canvas {
    pub(in crate::shell) drawing: bool,
    pub(in crate::shell) positions: BTreeMap<TempId, Point>,
    form: Option<Form>,
    saved: Vec<String>,
    checking: Option<Rc<()>>,
    pub(in crate::shell) position: Option<Point>,
}

struct Form {
    revision: u64,
    gesture: Gesture,
    at: Point,
    position: Option<Point>,
    types: Vec<String>,
}

const QUERY: DatabaseTab = DatabaseTab::Query;
const DEFAULT_ANCHOR: Point = Point { x: 48., y: 48. };

fn item(action: &str, label: &str) -> PopupItem {
    PopupItem {
        action: action.into(),
        label: label.into(),
        enabled: true,
    }
}
fn field(label: &str, value: &str) -> PopupField {
    PopupField {
        label: label.into(),
        value: value.into(),
    }
}
fn new_node(fields: &mut Vec<PopupField>) {
    fields.push(field("Labels, separated by commas", ""));
    fields.push(field("Properties (JSON object)", "{}"));
}

impl Form {
    fn popup(&self, values: &[String], warning: Option<&str>) -> Popup {
        let mut fields = Vec::new();
        let mut items = vec![item("graph.stage", "Stage")];
        let title = match &self.gesture {
            Gesture::CreateNode => {
                new_node(&mut fields);
                "Create node"
            }
            Gesture::Connect { to, .. } => {
                fields.push(field(
                    "Relationship type",
                    self.types.first().map(String::as_str).unwrap_or(""),
                ));
                fields.push(field("Relationship properties (JSON object)", "{}"));
                if to.is_none() {
                    new_node(&mut fields);
                }
                if self.types.len() > 1 {
                    items.push(item("graph.choose_type", "Choose type…"));
                }
                if to.is_some() {
                    "Connect nodes"
                } else {
                    "Connect to a new node"
                }
            }
            Gesture::Edit(_) => {
                fields.push(field("Property name", ""));
                fields.push(field("Value (JSON)", "\"\""));
                "Set a property"
            }
            Gesture::Delete(_) => "Delete selection",
        };
        items.push(item("graph.cancel", "Cancel"));
        for (field, value) in fields.iter_mut().zip(values) {
            field.value.clone_from(value);
        }
        Popup {
            id: 0,
            at: self.at,
            kind: PopupKind::Editor,
            title: warning
                .map(|why| format!("{title} · {why}"))
                .unwrap_or_else(|| title.into()),
            fields,
            items,
        }
    }
}

impl super::EditModes {
    pub(in crate::shell) fn canvas(&self, id: DatabaseId) -> Option<&Canvas> {
        self.0.get(&id).map(|l| &l.canvas)
    }
    pub(in crate::shell) fn canvas_mut(&mut self, id: DatabaseId) -> Option<&mut Canvas> {
        self.0.get_mut(&id).map(|l| &mut l.canvas)
    }
}

fn selected(graph: &GraphModel) -> Option<Target> {
    let selection = graph.selection();
    match (&selection.nodes[..], &selection.relationships[..]) {
        ([id], []) => Some(Target::Node { id: id.clone() }),
        ([], [id]) => Some(Target::Relationship { id: id.clone() }),
        _ => None,
    }
}

impl Shell {
    pub(in crate::shell) fn canvas_live(&self, id: DatabaseId) -> bool {
        self.route.scope() == Scope::Database
            && self.route.tab() == QUERY
            && self.route.workspace().active_id() == Some(id)
            && self.edits.stage(id).is_some()
            && !self.edits.busy(id)
            && self.query_shows_canvas(id)
    }

    pub(in crate::shell) fn canvas_menu(
        &self,
        id: DatabaseId,
        menu: &mut Popup,
        target: Option<&Target>,
    ) {
        if !self.canvas_live(id) {
            return;
        }
        match target {
            None => {
                menu.items.push(item("graph.create", "Create node…"));
                menu.items.push(item("graph.draw", "Draw relationship"));
            }
            Some(target) => {
                if matches!(target,Target::Node{id}|Target::Relationship{id} if id.starts_with("pending:"))
                {
                    menu.items.clear();
                }
                menu.items.push(item("graph.edit", "Edit property…"));
                menu.items.push(item("graph.delete", "Stage deletion"));
            }
        }
    }

    pub(in crate::shell) fn canvas_action(
        &mut self,
        action: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.route.workspace().active_id() else {
            return;
        };
        if self.edits.stage(id).is_none() || self.edits.busy(id) {
            self.edit_warning(id, "Enter edit mode before making a canvas change.", cx);
            return;
        }
        if matches!(action, "graph.create" | "graph.draw") {
            self.select_tab(QUERY, cx);
            self.ensure_query_tab(id, cx);
            if let Some(canvas) = self.edits.canvas_mut(id) {
                canvas.position = None;
            }
            self.show_result_view(id, ResultView::Graph, cx);
        }
        self.canvas_command(id, action, None, DEFAULT_ANCHOR, window, cx);
    }

    pub(in crate::shell) fn canvas_command(
        &mut self,
        id: DatabaseId,
        action: &str,
        target: Option<Target>,
        at: Point,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.canvas_live(id) {
            self.edit_warning(id, "Choose the Query graph in edit mode.", cx);
            return;
        }
        let Some(graph) = self.route.workspace().get(id).and_then(|d| d.graph(QUERY)) else {
            return;
        };
        let mut position = None;
        let gesture = match action {
            "graph.draw" => {
                self.set_graph_select_mode(id, QUERY, false, cx);
                if let Some(canvas) = self.edits.canvas_mut(id) {
                    canvas.drawing = true;
                }
                cx.notify();
                return;
            }
            "graph.create" => {
                position = self.edits.canvas_mut(id).and_then(|c| c.position.take());
                Gesture::CreateNode
            }
            "graph.edit" => {
                let Some(t) = target.or_else(|| selected(graph)) else {
                    self.edit_warning(id, "Select one node or relationship to edit.", cx);
                    return;
                };
                Gesture::Edit(t)
            }
            "graph.delete" => {
                let mut group = graph.selection().clone();
                match target {
                    Some(Target::Node { id }) if !group.nodes.contains(&id) => {
                        group = Selection::of_nodes([id])
                    }
                    Some(Target::Relationship { id }) if !group.relationships.contains(&id) => {
                        group = Selection {
                            nodes: vec![],
                            relationships: vec![id],
                        }
                    }
                    _ => {}
                }
                Gesture::Delete(group)
            }
            _ => return,
        };
        self.start_gesture(id, gesture, at, position, window, cx);
    }

    pub(in crate::shell) fn canvas_event(
        &mut self,
        id: DatabaseId,
        event: &FromPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.canvas_live(id) {
            return;
        }
        match event {
            FromPage::ContextMenu { position, .. } => {
                if let Some(canvas) = self.edits.canvas_mut(id) {
                    canvas.position = *position;
                }
            }
            FromPage::CanvasDoubleClick { at, position } => {
                self.start_gesture(id, Gesture::CreateNode, *at, Some(*position), window, cx)
            }
            FromPage::NodeDoubleClick { id: node, at, .. } => self.start_gesture(
                id,
                Gesture::Edit(Target::Node { id: node.clone() }),
                at.unwrap_or(DEFAULT_ANCHOR),
                None,
                window,
                cx,
            ),
            FromPage::DrawEnded { from, to, at }
                if self.edits.canvas(id).is_some_and(|c| c.drawing) =>
            {
                // SetMode dismisses an in-page editor. Finish drawing before
                // opening the form, so a later render cannot cancel it.
                self.set_graph_select_mode(id, QUERY, false, cx);
                self.start_gesture(
                    id,
                    Gesture::Connect {
                        from: from.clone(),
                        to: to.clone(),
                    },
                    DEFAULT_ANCHOR,
                    *at,
                    window,
                    cx,
                );
            }
            FromPage::UnhandledKey {
                key,
                modifiers,
                repeat: false,
                ..
            } if *modifiers == Default::default() && !self.graph_menu_open() => {
                if matches!(key.as_str(), "Delete" | "Backspace") {
                    self.canvas_command(id, "graph.delete", None, DEFAULT_ANCHOR, window, cx);
                } else if key == "Escape"
                    && let Some(c) = self.edits.canvas_mut(id)
                {
                    c.drawing = false;
                    cx.notify();
                }
            }
            _ => {}
        }
    }

    pub(in crate::shell) fn start_gesture(
        &mut self,
        id: DatabaseId,
        gesture: Gesture,
        at: Point,
        position: Option<Point>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.canvas_live(id)
            || !at.x.is_finite()
            || !at.y.is_finite()
            || position.is_some_and(|p| !p.x.is_finite() || !p.y.is_finite())
        {
            return;
        }
        let Some(db) = self.route.workspace().get(id) else {
            return;
        };
        let types = db
            .catalog()
            .catalog()
            .map(|catalog| {
                catalog
                    .relationship_types
                    .iter()
                    .map(|t| t.name.clone())
                    .collect()
            })
            .unwrap_or_default();
        let Some(lease) = self.edits.0.get_mut(&id) else {
            return;
        };
        if lease.canvas.checking.is_some() {
            self.edit_warning(
                id,
                "Wait for the previous graph change to finish checking.",
                cx,
            );
            return;
        }
        let form = Form {
            revision: lease.stage.revision(),
            gesture,
            at,
            position,
            types,
        };
        if matches!(form.gesture, Gesture::Delete(_)) {
            self.accept_gesture(id, form, &[], window, cx);
        } else {
            let popup = form.popup(&[], None);
            lease.canvas.form = Some(form);
            self.show_graph_popup(id, QUERY, None, popup, window, cx);
        }
    }

    pub(in crate::shell) fn answer_gesture(
        &mut self,
        id: DatabaseId,
        action: &str,
        values: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.canvas_live(id) {
            return;
        }
        let Some(canvas) = self.edits.canvas_mut(id) else {
            return;
        };
        let Some(form) = canvas.form.take() else {
            return;
        };
        if action == "graph.stage" {
            self.accept_gesture(id, form, values, window, cx);
            return;
        }
        if action == "graph.choose_type" {
            let mut editor = form.popup(values, None);
            let items = form
                .types
                .iter()
                .enumerate()
                .map(|(i, name)| item(&format!("graph.type.{i}"), name))
                .collect();
            editor.kind = PopupKind::Menu;
            editor.items = items;
            canvas.saved = values.to_vec();
            editor.fields.clear();
            canvas.form = Some(form);
            self.show_graph_popup(id, QUERY, None, editor, window, cx);
        } else if let Some(name) = action
            .strip_prefix("graph.type.")
            .and_then(|n| n.parse::<usize>().ok())
            .and_then(|n| form.types.get(n))
            && let Some(value) = canvas.saved.first_mut()
        {
            value.clone_from(name);
            let popup = form.popup(&canvas.saved, None);
            canvas.saved.clear();
            canvas.form = Some(form);
            self.show_graph_popup(id, QUERY, None, popup, window, cx);
        }
    }

    fn accept_gesture(
        &mut self,
        id: DatabaseId,
        form: Form,
        values: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(lease) = self.edits.0.get(&id) else {
            return;
        };
        if form.revision != lease.stage.revision() || lease.review.busy {
            self.edit_warning(id, "The stage changed. Open the editor again.", cx);
            return;
        }
        let Some(db) = self.route.workspace().get(id) else {
            return;
        };
        let Some(graph) = db.graph(QUERY) else {
            return;
        };
        let protected = if let Gesture::Edit(target) = &form.gesture
            && let Some(key) = values.first()
        {
            self.query
                .get(id)
                .and_then(|t| t.views.graph.canvas_property(target, key.trim()))
                .is_some_and(|v| !relatitor_core::edit::fields::editable(v))
        } else {
            false
        };
        let proposal = if protected {
            Err("Vector properties are read-only.".to_owned())
        } else {
            canvas::propose(&lease.stage, graph, &form.gesture, values)
        };
        let candidate = match proposal {
            Ok(stage) => stage,
            Err(message) => {
                self.edit_warning(id, &message, cx);
                if !matches!(form.gesture, Gesture::Delete(_)) {
                    let popup = form.popup(values, Some(&message));
                    self.edits.canvas_mut(id).unwrap().form = Some(form);
                    self.show_graph_popup(id, QUERY, None, popup, window, cx);
                }
                return;
            }
        };
        let Some(session) = db.session() else {
            return;
        };
        let pending = candidate.validate(session, self.ask_guardrails(id).run_options());
        let marker = Rc::new(());
        self.edits.canvas_mut(id).unwrap().checking = Some(marker.clone());
        let op = self
            .begin_notice(id, cx)
            .expect("validating an open database");
        let job = cx.background_spawn(async move { pending.wait() });
        self.edit_activity(cx);
        cx.spawn(async move |this, cx| {
            let checked = job.await;
            this.update(cx, |s, cx| {
                let Some(lease) = s.edits.0.get_mut(&id) else {
                    return;
                };
                if !lease
                    .canvas
                    .checking
                    .as_ref()
                    .is_some_and(|m| Rc::ptr_eq(m, &marker))
                {
                    return;
                }
                lease.canvas.checking = None;
                if lease.review.busy || lease.stage.revision() != form.revision {
                    return;
                }
                let refusal = match checked {
                    Ok(report) => report
                        .problems()
                        .iter()
                        .find(|p| p.blocking)
                        .map(|p| p.description()),
                    Err(e) => Some(e.to_string()),
                };
                if let Some(why) = refusal {
                    s.set_notice(op, Some(crate::shell::StatusMessage::warning(why)), cx);
                    return;
                }
                if let Some(p) = form.position
                    && let Some(temporary) =
                        candidate
                            .changes()
                            .skip(lease.stage.len())
                            .find_map(|c| match c {
                                Change::CreateNode { temporary, .. } => Some(*temporary),
                                _ => None,
                            })
                {
                    lease.canvas.positions.insert(temporary, p);
                }
                lease.stage = candidate;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}
