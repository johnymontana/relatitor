//! Canvas proposals are scoped to the writer lease and the Query graph.
//! DrawInteraction removes the provisional edge before Rust sees the event.
use super::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError, Shell};
use crate::{
    icons::Icon,
    shell::{
        StatusMessage,
        graph_popup::{CanvasEditor, CreateInputs, node_fields},
        inspector::fields::PropertyCheck,
        tabs::query::ResultView,
    },
    ui::pill::PillTone,
};
use gpui::{AppContext as _, Context, Window, actions};
use relatitor_core::{
    edit::{
        Change, Stage, TempId,
        canvas::{self, FormError, Gesture},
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
        ConnectNodes,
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
    r.register(ActionEntry::new::<ConnectNodes>(
        "graph.connect",
        "Connect nodes",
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

#[derive(Clone, Copy)]
pub(in crate::shell) enum Command {
    Create,
    Draw,
    Connect,
    Edit,
    Delete,
}

pub(in crate::shell) enum GestureReply<'a> {
    Preview(&'a [String; 2]),
    Create(canvas::NewNode),
    Stage(&'a [String]),
    Reverse(&'a [String]),
    ChooseType(&'a [String]),
    Type(String),
    Cancel,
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

pub(in crate::shell) fn item(action: &str, label: &str) -> PopupItem {
    PopupItem {
        action: action.into(),
        label: label.into(),
        enabled: true,
    }
}
pub(in crate::shell) fn field(label: &str, value: &str) -> PopupField {
    PopupField {
        label: label.into(),
        value: value.into(),
    }
}

impl Form {
    fn editor(&self, values: &[String], direction: Option<String>) -> CanvasEditor {
        let mut fields = Vec::new();
        let mut items = vec![item("graph.stage", "Stage")];
        let title = match &self.gesture {
            Gesture::CreateNode => {
                let (labels, properties) = match values {
                    [labels, properties] => (labels.clone(), properties.clone()),
                    _ => (String::new(), "{}".into()),
                };
                return CanvasEditor::Create(CreateInputs {
                    revision: self.revision,
                    at: self.at,
                    labels,
                    properties,
                });
            }
            Gesture::Connect { from, to } => {
                fields.push(field(
                    "Relationship type",
                    self.types.first().map(String::as_str).unwrap_or(""),
                ));
                fields.push(field("Relationship properties (JSON object)", "{}"));
                if from.is_none() || to.is_none() {
                    fields.extend(node_fields("", "{}"));
                }
                items.push(item("graph.reverse", "Reverse"));
                if self.types.len() > 1 {
                    items.push(item("graph.choose_type", "Choose type…"));
                }
                "Connect nodes"
            }
            Gesture::Delete(_) => "Delete selection",
        };
        items.push(item("graph.cancel", "Cancel"));
        for (field, value) in fields.iter_mut().zip(values) {
            field.value.clone_from(value);
        }
        let title = match direction {
            Some(detail) => format!("{title}\n{detail}"),
            None => title.into(),
        };
        CanvasEditor::Fields {
            revision: self.revision,
            popup: Popup {
                id: 0,
                at: self.at,
                kind: PopupKind::Editor,
                title,
                fields,
                items,
            },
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
    pub(in crate::shell) fn canvas_checking(&self, id: DatabaseId) -> bool {
        self.edits.canvas(id).is_some_and(|c| c.checking.is_some())
    }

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
        action: Command,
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
        if matches!(action, Command::Create | Command::Draw | Command::Connect) {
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
        action: Command,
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
            Command::Connect => {
                let fields = match graph.selection().nodes.as_slice() {
                    [a, b] => [format!("#{a}"), format!("#{b}")],
                    [a] => [format!("#{a}"), String::new()],
                    _ => Default::default(),
                };
                self.set_graph_select_mode(id, QUERY, false, cx);
                self.pick_endpoints(id, &fields, None, window, cx);
                return;
            }
            Command::Draw => {
                self.set_graph_select_mode(id, QUERY, false, cx);
                if let Some(canvas) = self.edits.canvas_mut(id) {
                    canvas.drawing = true;
                }
                cx.notify();
                return;
            }
            Command::Create => {
                position = self.edits.canvas_mut(id).and_then(|c| c.position.take());
                Gesture::CreateNode
            }
            Command::Edit => {
                let Some(t) = target.or_else(|| selected(graph)) else {
                    self.edit_warning(id, "Select one node or relationship to edit.", cx);
                    return;
                };
                self.open_property_target(id, t, window, cx);
                return;
            }
            Command::Delete => {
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
            FromPage::NodeDoubleClick { id: node, .. } => {
                self.open_property_target(id, Target::Node { id: node.clone() }, window, cx)
            }
            FromPage::DrawEnded { from, to, at }
                if self.edits.canvas(id).is_some_and(|c| c.drawing) =>
            {
                // SetMode dismisses an in-page editor. Finish drawing before
                // opening the form, so a later render cannot cancel it.
                self.set_graph_select_mode(id, QUERY, false, cx);
                self.start_gesture(
                    id,
                    Gesture::Connect {
                        from: Some(from.clone()),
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
                    self.canvas_command(id, Command::Delete, None, DEFAULT_ANCHOR, window, cx);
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

    fn pick_endpoints(
        &mut self,
        id: DatabaseId,
        values: &[String],
        warning: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let popup = Popup {
            id: 0,
            at: DEFAULT_ANCHOR,
            title: warning.unwrap_or_else(|| "Choose nodes in view".into()),
            kind: PopupKind::Editor,
            fields: vec![
                field("From · caption or #ID", &values[0]),
                field("To · caption or #ID", &values[1]),
            ],
            items: vec![
                item("graph.preview", "Preview"),
                item("graph.cancel", "Cancel"),
            ],
        };
        self.show_graph_popup(id, QUERY, None, popup, window, cx);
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
            self.check_gesture(id, form, &[], false, window, cx);
        } else {
            self.show_form(id, form, &[], None, window, cx);
        }
    }

    fn show_form(
        &mut self,
        id: DatabaseId,
        form: Form,
        values: &[String],
        warning: Option<FormError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(lease) = self.edits.0.get_mut(&id) else {
            return;
        };
        let direction = if let Gesture::Connect { from, to } = &form.gesture {
            let Some(graph) = self
                .route
                .workspace()
                .get(id)
                .and_then(|db| db.graph(QUERY))
            else {
                return;
            };
            match canvas::direction(&lease.stage, graph, from.as_deref(), to.as_deref()) {
                Ok(detail) => Some(detail),
                Err(why) => {
                    self.edit_warning(id, why, cx);
                    return;
                }
            }
        } else {
            None
        };
        let editor = form.editor(values, direction);
        lease.canvas.form = Some(form);
        self.show_canvas_form(id, editor, warning, window, cx);
    }

    pub(in crate::shell) fn answer_gesture(
        &mut self,
        id: DatabaseId,
        reply: GestureReply<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.canvas_live(id) {
            return;
        }
        if let GestureReply::Preview(values @ [a, b]) = reply {
            let Some(graph) = self
                .route
                .workspace()
                .get(id)
                .and_then(|db| db.graph(QUERY))
            else {
                return;
            };
            match (canvas::endpoint(graph, a), canvas::endpoint(graph, b)) {
                (Ok(from), Ok(to)) => self.start_gesture(
                    id,
                    Gesture::Connect {
                        from: Some(from),
                        to: Some(to),
                    },
                    DEFAULT_ANCHOR,
                    None,
                    window,
                    cx,
                ),
                (Err(why), _) => {
                    self.pick_endpoints(id, values, Some(format!("From · {why}")), window, cx)
                }
                (_, Err(why)) => {
                    self.pick_endpoints(id, values, Some(format!("To · {why}")), window, cx)
                }
            }
            return;
        }
        let Some(lease) = self.edits.0.get_mut(&id) else {
            return;
        };
        let canvas = &mut lease.canvas;
        let Some(mut form) = canvas.form.take() else {
            return;
        };
        if form.revision != lease.stage.revision() {
            self.edit_warning(id, "The stage changed. Open the editor again.", cx);
            return;
        }
        match reply {
            GestureReply::Create(node) => {
                if matches!(form.gesture, Gesture::CreateNode) {
                    let candidate = canvas::propose_node(&lease.stage, node);
                    self.check_canvas_candidate(id, candidate, form.position, None, window, cx);
                }
            }
            GestureReply::Stage(values) => self.check_gesture(id, form, values, false, window, cx),
            GestureReply::Reverse(values) => {
                let Gesture::Connect { from, to } = &mut form.gesture else {
                    return;
                };
                std::mem::swap(from, to);
                self.check_gesture(id, form, values, true, window, cx);
            }
            GestureReply::ChooseType(values) => {
                let menu = Popup {
                    id: 0,
                    at: form.at,
                    title: "Connect nodes".into(),
                    kind: PopupKind::Menu,
                    fields: Vec::new(),
                    items: form
                        .types
                        .iter()
                        .enumerate()
                        .map(|(i, name)| item(&format!("graph.type.{i}"), name))
                        .collect(),
                };
                canvas.saved = values.to_vec();
                canvas.form = Some(form);
                self.show_type_choices(id, menu, window, cx);
            }
            GestureReply::Type(name) => {
                let mut values = std::mem::take(&mut canvas.saved);
                let Some(kind) = values.first_mut() else {
                    return;
                };
                *kind = name;
                self.show_form(id, form, &values, None, window, cx);
            }
            GestureReply::Cancel | GestureReply::Preview(_) => {}
        }
    }

    fn check_gesture(
        &mut self,
        id: DatabaseId,
        form: Form,
        values: &[String],
        preview: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(lease) = self.edits.0.get(&id) else {
            return;
        };
        let Some(db) = self.route.workspace().get(id) else {
            return;
        };
        let Some(graph) = db.graph(QUERY) else {
            return;
        };
        let candidate = match canvas::propose(&lease.stage, graph, &form.gesture, values) {
            Ok(stage) => stage,
            Err(error) => {
                // Only deletion has no form in which to report the error.
                if matches!(form.gesture, Gesture::Delete(_)) {
                    self.edit_warning(id, error.to_string(), cx);
                } else {
                    self.show_form(id, form, values, Some(error), window, cx);
                }
                return;
            }
        };
        if !preview {
            self.check_canvas_candidate(id, candidate, form.position, None, window, cx);
            return;
        }
        let Some(session) = db.session() else {
            return;
        };
        let pending = candidate.validate(session, self.ask_guardrails(id).run_options());
        // A reverse checks an independent candidate against the writer's
        // ontology. Only the same, still-open popup can receive that answer.
        let checking = Popup {
            id: 0,
            at: form.at,
            kind: PopupKind::Menu,
            title: "Checking direction…".into(),
            fields: Vec::new(),
            items: vec![item("graph.cancel", "Cancel direction check")],
        };
        self.show_graph_popup(id, QUERY, None, checking, window, cx);
        let Some(token) = self.graph_popup_id(cx) else {
            return;
        };
        let values = values.to_vec();
        let job = cx.background_spawn(async move { pending.wait() });
        cx.spawn_in(window, async move |this, cx| {
            let checked = job.await;
            this.update_in(cx, |s, window, cx| {
                if !s.canvas_live(id) || s.graph_popup_id(cx) != Some(token) {
                    return;
                }
                let stage = s.edits.stage(id).unwrap();
                if stage.revision() != form.revision {
                    s.edit_warning(id, "The stage changed. Open the editor again.", cx);
                    s.answer_popup(token, None, &[], window, cx);
                    return;
                }
                let warning = match checked {
                    Ok(report) => report
                        .problems()
                        .iter()
                        .find(|problem| problem.index >= stage.len())
                        .map(|problem| problem.description()),
                    Err(e) => Some(e.to_string()),
                };
                s.show_form(
                    id,
                    form,
                    &values,
                    warning.map(FormError::Message),
                    window,
                    cx,
                );
            })
            .ok();
        })
        .detach();
    }

    pub(in crate::shell) fn check_canvas_candidate(
        &mut self,
        id: DatabaseId,
        candidate: Stage,
        position: Option<Point>,
        property: Option<PropertyCheck>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(lease) = self.edits.0.get_mut(&id) else {
            return;
        };
        let Some(session) = self.route.workspace().get(id).and_then(|db| db.session()) else {
            return;
        };
        let revision = lease.stage.revision();
        let marker = Rc::new(());
        lease.canvas.checking = Some(marker.clone());
        let pending = candidate.validate(session, self.ask_guardrails(id).run_options());
        let op = self
            .begin_notice(id, cx)
            .expect("validating an open database");
        let job = cx.background_spawn(async move { pending.wait() });
        self.edit_activity(cx);
        cx.spawn_in(window, async move |this, cx| {
            let checked = job.await;
            this.update_in(cx, |s, window, cx| {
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
                if lease.review.busy || lease.stage.revision() != revision {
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
                if let Some(check) = property {
                    s.finish_property_check(
                        id,
                        check,
                        refusal.map_or(Ok(candidate), Err),
                        op,
                        window,
                        cx,
                    );
                    return;
                }
                if let Some(why) = refusal {
                    s.set_notice(op, Some(StatusMessage::warning(why)), cx);
                    return;
                }
                if let Some(p) = position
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
                if let Some(
                    change @ (Change::CreateNode { .. } | Change::CreateRelationship { .. }),
                ) = lease.stage.changes().last()
                {
                    let message = format!("Staged · {}", change.description());
                    s.set_notice(
                        op,
                        Some(StatusMessage {
                            text: message.into(),
                            tone: PillTone::Confirmed,
                            icon: Icon::Check,
                        }),
                        cx,
                    );
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}
