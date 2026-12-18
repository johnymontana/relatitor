//! Graph popups share one description and one route for answers (#69).
//! GPUI draws them over the native view. A child view draws its own copy.
mod create;
mod model;

use super::edit::canvas::{Command, GestureReply};
use model::Layout;
pub(in crate::shell) use model::{CanvasEditor, CreateInputs, field, item, node_fields};

use gpui::{
    AnyElement, Context, DismissEvent, Div, Entity, Focusable, Subscription, Window, actions,
    anchored, deferred, div, point, prelude::*, px,
};
use relatitor_core::{
    edit::canvas::{self, ConnectionDraft, Draft, FormError, NodeDraft},
    graph::{
        Point, Selection,
        bridge::{FromPage, Popup, PopupKind, Target, ToPage},
    },
    shell::{DatabaseId, DatabaseTab, Scope},
};

use super::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError, Shell};
use crate::{
    theme::ActiveTheme,
    ui::{
        button::{Button, ButtonKind},
        context_menu::{ContextMenu, MenuItem},
        interaction::overlay_shadow,
        text_input::{InputEvent, TextInput},
    },
};

const PAGE: bool = !cfg!(target_os = "macos") && !cfg!(test);

actions!(graph, [InspectGraphSelection]);

pub fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    r.register(ActionEntry::new::<InspectGraphSelection>(
        "graph.inspect",
        "Show graph selection in Inspector",
        ActionScope::Database,
        MapsTo::AppOnly,
    ))
}

#[derive(Default)]
pub(super) struct Popups {
    serial: u32,
    open: Option<Open>,
}

struct Open {
    database: DatabaseId,
    tab: DatabaseTab,
    request: Option<u64>,
    popup: Popup,
    target: Option<Target>,
    bulk: Option<Selection>,
    native: Native,
    layout: Layout,
    diagnostic: Option<FormDiagnostic>,
}

enum Native {
    Page,
    Menu {
        menu: Entity<ContextMenu>,
        _dismiss: Subscription,
    },
    Fields {
        inputs: Vec<Entity<TextInput>>,
        _subscriptions: Vec<Subscription>,
    },
    Create(Box<create::Create>),
}

enum Reply<'a> {
    Command(Command),
    Type(String),
    Gesture(GestureReply<'a>),
    Bulk,
    View(View),
}

enum View {
    Inspect,
    Expand,
    Remove,
    Fit,
    Reset,
}

impl<'a> Reply<'a> {
    /// Only an enabled item from this popup reaches here. The type menu
    /// already holds the exact name, so its wire id stays opaque.
    fn decode(
        popup: &Popup,
        layout: &Layout,
        token: u32,
        action: &str,
        values: &'a [String],
    ) -> Option<Self> {
        let item = popup.accepted_item(token, action, values.len())?;
        if let Layout::TypeChoices { choices, .. } = layout {
            return Some(Self::Type(choices.get(&item.action)?.clone()));
        }
        let connection = || {
            let [kind, properties, rest @ ..] = values else {
                return None;
            };
            let node = match rest {
                [] => None,
                [labels, properties] => Some(NodeDraft {
                    labels: labels.clone(),
                    properties: properties.clone(),
                }),
                _ => return None,
            };
            Some(ConnectionDraft {
                kind: kind.clone(),
                properties: properties.clone(),
                node,
            })
        };
        Some(match item.action.as_str() {
            "graph.create" => Self::Command(Command::Create),
            "graph.draw" => Self::Command(Command::Draw),
            "graph.edit" => Self::Command(Command::Edit),
            "graph.delete" => Self::Command(Command::Delete),
            "graph.stage" if matches!(layout, Layout::Create(_)) => {
                let [labels, properties] = values else {
                    return None;
                };
                Self::Gesture(GestureReply::Stage(Draft::Create(NodeDraft {
                    labels: labels.clone(),
                    properties: properties.clone(),
                })))
            }
            "graph.stage" => Self::Gesture(GestureReply::Stage(Draft::Connect(connection()?))),
            "graph.choose_type" => Self::Gesture(GestureReply::ChooseType(connection()?)),
            "graph.cancel" => Self::Gesture(GestureReply::Cancel),
            "graph.preview" => Self::Gesture(GestureReply::Preview(values.try_into().ok()?)),
            "graph.reverse" => Self::Gesture(GestureReply::Reverse(connection()?)),
            "edit.bulk_selection" => Self::Bulk,
            "graph.inspect" => Self::View(View::Inspect),
            "graph.expand" => Self::View(View::Expand),
            "graph.remove_from_view" => Self::View(View::Remove),
            "graph.fit" => Self::View(View::Fit),
            "graph.reset_view" => Self::View(View::Reset),
            _ => return None,
        })
    }
}

/// Owned by one popup id. Closing or replacing the editor retires the
/// diagnostic without touching the session notice or query diagnostics.
struct FormDiagnostic {
    revision: u64,
    error: FormError,
}

fn includes_in_group(selection: &Selection, target: &Target) -> bool {
    selection.nodes.len() + selection.relationships.len() >= 2
        && match target {
            Target::Node { id } => selection.nodes.contains(id),
            Target::Relationship { id } => selection.relationships.contains(id),
        }
}

impl Shell {
    pub(in crate::shell) fn graph_popup_id(&self, cx: &Context<Self>) -> Option<u32> {
        self.graph_popups
            .open
            .as_ref()
            .filter(|open| self.popup_current(open, cx))
            .map(|open| open.popup.id)
    }

    pub(in crate::shell) fn close_query_popup(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        if self
            .graph_popups
            .open
            .as_ref()
            .is_some_and(|o| o.database == id && o.tab == DatabaseTab::Query)
        {
            self.graph_popups.open = None;
            self.send_popup(id, None, cx);
        }
    }

    pub(in crate::shell) fn graph_menu_open(&self) -> bool {
        self.graph_popups.open.is_some()
    }

    pub(in crate::shell) fn graph_tip(
        &self,
        id: DatabaseId,
        tip: Option<(Point, String)>,
        cx: &mut Context<Self>,
    ) {
        if self.graph_menu_open() || self.surfaces.tab_of(id) != Some(DatabaseTab::Query) {
            return;
        }
        self.send_popup(
            id,
            tip.map(|(at, title)| Popup {
                id: 0,
                at,
                title,
                kind: PopupKind::Tooltip,
                items: Vec::new(),
                fields: Vec::new(),
            }),
            cx,
        );
    }

    pub(super) fn inspect_graph_selection(&mut self, cx: &mut Context<Self>) {
        if self.route.ask_open() {
            self.route.toggle_ask();
        }
        if self.layout.inspector.collapsed {
            self.layout.inspector.collapsed = false;
            self.schedule_save(cx);
        }
        cx.notify();
    }

    fn send_popup(&self, id: DatabaseId, popup: Option<Popup>, cx: &mut Context<Self>) {
        if !cfg!(target_os = "macos")
            && let Some(view) = self.surfaces.get(id)
        {
            view.update(cx, |surface, _| surface.send(ToPage::SetPopup { popup }));
        }
    }

    pub(super) fn graph_popup_event(
        &mut self,
        id: DatabaseId,
        event: &FromPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.route.workspace().active_id() != Some(id) || self.route.scope() != Scope::Database {
            return;
        }
        let tab = self.route.tab();
        if self.surfaces.tab_of(id) != Some(tab) {
            return;
        }
        self.canvas_event(id, event, window, cx);
        match event {
            FromPage::ContextMenu { at, target, .. } => {
                self.open_graph_menu(id, tab, *at, target.clone(), window, cx);
            }
            FromPage::PopupResult {
                id: token,
                action,
                values,
            } if !cfg!(target_os = "macos") => {
                self.answer_popup(*token, action.as_deref(), values, window, cx);
            }
            FromPage::Ready { .. }
            | FromPage::Resized { .. }
            | FromPage::Viewport { .. }
            | FromPage::NodesMoved { .. }
            | FromPage::SelectionChanged { .. } => {
                if let Some(open) = &self.graph_popups.open {
                    self.answer_popup(open.popup.id, None, &[], window, cx);
                }
            }
            _ => {}
        }
    }

    pub(in crate::shell) fn open_graph_menu(
        &mut self,
        id: DatabaseId,
        tab: DatabaseTab,
        at: Point,
        target: Option<Target>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(graph) = self.route.workspace().get(id).and_then(|db| db.graph(tab)) else {
            return;
        };
        if !at.x.is_finite() || !at.y.is_finite() {
            return;
        }
        match &target {
            Some(Target::Node { id }) if graph.node(id).is_none() => return,
            Some(Target::Relationship { id }) if graph.relationship(id).is_none() => return,
            _ => {}
        }
        let editing = self.edits.stage(id).is_some()
            && !self.edits.busy(id)
            && target
                .as_ref()
                .is_some_and(|t| includes_in_group(graph.selection(), t));
        let mut menu =
            Popup::graph_menu(0, at, target.as_ref(), tab == DatabaseTab::Query, editing);
        if tab == DatabaseTab::Query {
            self.canvas_menu(id, &mut menu, target.as_ref());
        }
        self.show_graph_popup(id, tab, target, menu, window, cx);
    }

    pub(in crate::shell) fn show_canvas_form(
        &mut self,
        id: DatabaseId,
        editor: CanvasEditor,
        warning: Option<FormError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (popup, revision, layout) = match editor {
            CanvasEditor::Create(inputs) => {
                (inputs.popup(PAGE), inputs.revision, Layout::Create(inputs))
            }
            CanvasEditor::Fields { popup, revision } => (popup, revision, Layout::Standard),
        };
        let diagnostic = warning.map(|error| FormDiagnostic { revision, error });
        self.present_popup(
            id,
            DatabaseTab::Query,
            None,
            (popup, layout, diagnostic),
            window,
            cx,
        );
    }

    fn recheck_properties(&mut self, token: u32, field: usize, cx: &mut Context<Self>) {
        let Some(open) = self
            .graph_popups
            .open
            .as_mut()
            .filter(|o| o.popup.id == token)
        else {
            return;
        };
        let (Native::Fields { inputs, .. }, Some(diagnostic)) = (&open.native, &open.diagnostic)
        else {
            return;
        };
        if !matches!(diagnostic.error, FormError::Properties { field: affected, .. } if affected == field)
            || self
                .edits
                .stage(open.database)
                .is_none_or(|s| s.revision() != diagnostic.revision)
        {
            return;
        }
        open.diagnostic = canvas::properties(field, inputs[field].read(cx).text())
            .err()
            .map(|error| FormDiagnostic {
                revision: diagnostic.revision,
                error,
            });
        cx.notify();
    }

    pub(in crate::shell) fn show_type_choices(
        &mut self,
        id: DatabaseId,
        at: Point,
        names: Vec<String>,
        draft: ConnectionDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (popup, layout) = Layout::type_choices(at, names, draft);
        self.present_popup(
            id,
            DatabaseTab::Query,
            None,
            (popup, layout, None),
            window,
            cx,
        );
    }

    pub(in crate::shell) fn show_graph_popup(
        &mut self,
        id: DatabaseId,
        tab: DatabaseTab,
        target: Option<Target>,
        popup: Popup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.present_popup(id, tab, target, (popup, Layout::Standard, None), window, cx);
    }

    fn present_popup(
        &mut self,
        id: DatabaseId,
        tab: DatabaseTab,
        target: Option<Target>,
        (mut popup, layout, diagnostic): (Popup, Layout, Option<FormDiagnostic>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.graph_popups.serial = self.graph_popups.serial.wrapping_add(1);
        let token = self.graph_popups.serial;
        popup.id = token;
        self.on_graph_hover(id, tab, None, None, cx);
        let native = if PAGE {
            Native::Page
        } else if let Layout::Create(inputs) = &layout {
            Native::Create(Box::new(create::Create::new(
                self, id, token, inputs, window, cx,
            )))
        } else if popup.kind == PopupKind::Menu {
            Native::menu(&popup, window, cx)
        } else {
            Native::fields(&popup, window, cx)
        };
        let bulk = popup
            .items
            .iter()
            .any(|item| item.action == "edit.bulk_selection")
            .then(|| {
                self.route
                    .workspace()
                    .get(id)?
                    .graph(tab)
                    .map(|g| g.selection().clone())
            })
            .flatten();
        let open = Open {
            database: id,
            bulk,
            tab,
            target,
            popup,
            native,
            layout,
            diagnostic,
            request: self.surfaces.get(id).map(|s| s.read(cx).graph_request()),
        };
        if PAGE {
            self.send_popup(id, Some(open.page_popup()), cx);
        }
        self.graph_popups.open = Some(open);
        cx.notify();
    }

    fn submit_popup(
        &mut self,
        token: u32,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = &self.graph_popups.open else {
            return;
        };
        let Some(item) = open.popup.items.get(index) else {
            return;
        };
        let action = item.action.clone();
        let Native::Fields { inputs, .. } = &open.native else {
            return;
        };
        let values: Vec<_> = inputs
            .iter()
            .map(|f| f.read(cx).text().to_owned())
            .collect();
        self.answer_popup(token, Some(&action), &values, window, cx);
    }

    fn popup_current(&self, open: &Open, cx: &Context<Self>) -> bool {
        self.route.scope() == Scope::Database
            && self.route.workspace().active_id() == Some(open.database)
            && self.route.tab() == open.tab
            && self
                .surfaces
                .get(open.database)
                .map(|s| s.read(cx).graph_request())
                == open.request
            && (open.request.is_none() || self.surfaces.tab_of(open.database) == Some(open.tab))
    }

    pub(in crate::shell) fn answer_popup(
        &mut self,
        token: u32,
        action: Option<&str>,
        values: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.dismiss_popup(token, window, cx) else {
            return;
        };
        let Some(reply) = action
            .and_then(|action| Reply::decode(&open.popup, &open.layout, token, action, values))
        else {
            return;
        };
        let id = open.database;
        match reply {
            Reply::Command(command) => {
                self.canvas_command(id, command, open.target, open.popup.at, window, cx)
            }
            Reply::Type(name) => {
                let Layout::TypeChoices { mut draft, .. } = open.layout else {
                    return;
                };
                draft.kind = name;
                self.answer_gesture(id, GestureReply::Type(draft), window, cx);
            }
            Reply::Gesture(reply) => self.answer_gesture(id, reply, window, cx),
            Reply::Bulk => {
                if let Some(original) = &open.bulk
                    && let Some(graph) = self
                        .route
                        .workspace()
                        .get(id)
                        .and_then(|db| db.graph(open.tab))
                    && graph.selection() == original
                    && open
                        .target
                        .as_ref()
                        .is_some_and(|t| includes_in_group(original, t))
                {
                    self.edit_activity(cx);
                    self.open_bulk(false, cx);
                }
            }
            Reply::View(view) => self.answer_view(open, view, cx),
        }
    }

    fn dismiss_popup(
        &mut self,
        token: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Open> {
        if self.graph_popups.open.as_ref()?.popup.id != token {
            return None;
        }
        let open = self.graph_popups.open.take().unwrap();
        let id = open.database;
        self.send_popup(id, None, cx);
        cx.notify();
        if !self.popup_current(&open, cx) {
            return None;
        }
        if let Some(view) = self.surfaces.get(id) {
            let focus = view.read(cx).page_focus(cx);
            if let Some(focus) = focus {
                window.focus(&focus, cx);
            }
        } else {
            window.focus(&self.focus_handle, cx);
        }
        Some(open)
    }

    fn answer_view(&mut self, open: Open, view: View, cx: &mut Context<Self>) {
        let id = open.database;
        if let Some(target) = &open.target {
            let Some(graph) = self
                .route
                .workspace()
                .get(id)
                .and_then(|db| db.graph(open.tab))
            else {
                return;
            };
            let selection = match target {
                Target::Node { id } if graph.node(id).is_some() => {
                    Selection::of_nodes([id.clone()])
                }
                Target::Relationship { id } if graph.relationship(id).is_some() => Selection {
                    nodes: Vec::new(),
                    relationships: vec![id.clone()],
                },
                _ => return,
            };
            self.record_page_selection(id, open.tab, selection.clone(), cx);
            if let Some(view) = self.surfaces.get(id) {
                view.update(cx, |surface, _| surface.select(selection));
            }
        }
        self.edit_activity(cx);
        match view {
            View::Inspect => self.inspect_graph_selection(cx),
            View::Expand => self.expand_selected(id, cx),
            View::Remove => self.remove_from_view(id, cx),
            View::Fit => self.fit_graph(id, open.tab, cx),
            View::Reset => self.reset_graph_view(id, cx),
        }
    }

    pub(super) fn popup_layer(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.graph_popups.open.as_ref()?;
        let id = open.database;
        if !self.popup_current(open, cx)
            || (open.request.is_some() && !self.surfaces.drawn_this_frame(id))
        {
            self.graph_popups.open = None;
            self.send_popup(id, None, cx);
            return None;
        }
        if PAGE {
            return None;
        }
        let origin = self
            .surfaces
            .get(id)
            .and_then(|view| view.read(cx).slot())
            .map(|bounds| bounds.origin)
            .unwrap_or_default();
        let at = origin + point(px(open.popup.at.x as f32), px(open.popup.at.y as f32));
        let layer = match &open.native {
            Native::Menu { menu, .. } => menu.clone().into_any_element(),
            Native::Fields { inputs, .. } => open.render_fields(inputs, cx).into_any_element(),
            Native::Create(create) => create.render(self, open, cx).into_any_element(),
            Native::Page => return None,
        };
        Some(
            deferred(anchored().position(at).snap_to_window().child(layer))
                .with_priority(3)
                .into_any_element(),
        )
    }
}

impl Native {
    fn menu(popup: &Popup, window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let token = popup.id;
        let owner = cx.weak_entity();
        let entity = ContextMenu::new(window, cx, |mut menu| {
            for item in &popup.items {
                let action = item.action.clone();
                let weak = owner.clone();
                let entry = MenuItem::new(item.label.clone())
                    .disabled(!item.enabled)
                    .selector(format!("graph-menu-{}", item.action))
                    .on_select(move |window, cx| {
                        let _ = weak.update(cx, |shell, cx| {
                            shell.answer_popup(token, Some(&action), &[], window, cx);
                        });
                    });
                menu = menu.item(entry);
            }
            menu
        });
        let dismiss = cx.subscribe_in(
            &entity,
            window,
            move |shell, _, _: &DismissEvent, window, cx| {
                shell.answer_popup(token, None, &[], window, cx);
            },
        );
        Native::Menu {
            menu: entity,
            _dismiss: dismiss,
        }
    }

    fn fields(popup: &Popup, window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let token = popup.id;
        let mut inputs = Vec::new();
        let mut subscriptions = Vec::new();
        for (index, field) in popup.fields.iter().enumerate() {
            let input = cx.new(|cx| {
                TextInput::new(cx)
                    .placeholder(field.label.clone())
                    .text_value(&field.value)
            });
            subscriptions.push(cx.subscribe_in(
                &input,
                window,
                move |shell, _, event, window, cx| match event {
                    InputEvent::Changed => shell.recheck_properties(token, index, cx),
                    InputEvent::Submitted => shell.submit_popup(token, 0, window, cx),
                },
            ));
            inputs.push(input);
        }
        if let Some(first) = inputs.first() {
            window.focus(&first.focus_handle(cx), cx);
        }
        Native::Fields {
            inputs,
            _subscriptions: subscriptions,
        }
    }
}

impl Open {
    fn title(&self) -> String {
        let mut title = self.popup.title.clone();
        if let Native::Create(create) = &self.native
            && let Some(error) = &create.label_error
        {
            title.push_str(&format!("\n{error}"));
        }
        if let Some(diagnostic) = &self.diagnostic {
            title.push_str(&format!("\n{}", diagnostic.error));
        }
        title
    }

    fn page_popup(&self) -> Popup {
        Popup {
            title: self.title(),
            ..self.popup.clone()
        }
    }

    fn panel(&self, width: f32, cx: &mut Context<Shell>) -> gpui::Stateful<Div> {
        let theme = cx.theme().clone();
        let token = self.popup.id;
        let title = self.title();
        div()
            .id("graph-popup-editor")
            .occlude()
            .flex()
            .flex_col()
            .debug_selector(|| "graph-editor".into())
            .w(px(width))
            .p(px(10.))
            .gap(px(6.))
            .bg(theme.ground)
            .text_color(theme.text)
            .rounded(px(7.))
            .border_1()
            .border_color(theme.line_strong)
            .shadow(overlay_shadow(&theme))
            .child(
                div()
                    .id("graph-editor-title")
                    .role(gpui::Role::Heading)
                    .aria_label(title.clone())
                    .child(title),
            )
            .on_mouse_down_out(cx.listener(move |shell, _, window, cx| {
                shell.answer_popup(token, None, &[], window, cx);
                cx.stop_propagation();
            }))
            .on_key_down(
                cx.listener(move |shell, ev: &gpui::KeyDownEvent, window, cx| {
                    if ev.keystroke.key == "escape" {
                        shell.answer_popup(token, None, &[], window, cx);
                        cx.stop_propagation();
                    }
                }),
            )
    }

    fn render_fields(
        &self,
        inputs: &[Entity<TextInput>],
        cx: &mut Context<Shell>,
    ) -> gpui::Stateful<Div> {
        let token = self.popup.id;
        let editor = self
            .panel(380., cx)
            .children(inputs.iter().zip(&self.popup.fields).map(|(input, field)| {
                div()
                    .flex()
                    .flex_col()
                    .child(field.label.clone())
                    .child(input.clone())
            }));
        let buttons =
            div()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .children(self.popup.items.iter().enumerate().map(|(i, item)| {
                    Button::new(("graph-popup-item", i), item.label.clone())
                        .kind(if i == 0 {
                            ButtonKind::Primary
                        } else {
                            ButtonKind::Default
                        })
                        .disabled(!item.enabled)
                        .on_click(cx.listener(move |shell, _, window, cx| {
                            shell.submit_popup(token, i, window, cx)
                        }))
                }));

        editor.child(buttons)
    }
}

#[cfg(test)]
impl Shell {
    pub(in crate::shell) fn graph_editor_title(&self) -> Option<String> {
        let open = self.graph_popups.open.as_ref()?;
        (open.popup.kind == PopupKind::Editor).then(|| open.title())
    }

    pub(in crate::shell) fn graph_popup_for_test(&mut self) -> &mut Popup {
        &mut self.graph_popups.open.as_mut().unwrap().popup
    }

    pub(in crate::shell) fn submit_graph_test(
        &mut self,
        values: &[&str],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = self.graph_popups.open.as_ref().expect("open graph editor");
        assert_eq!(open.popup.kind, PopupKind::Editor);
        if let Native::Fields { inputs, .. } = &open.native {
            assert_eq!(inputs.len(), values.len());
            for (field, value) in inputs.iter().zip(values) {
                field.update(cx, |input, cx| input.set_text(value, cx));
            }
            self.submit_popup(open.popup.id, 0, window, cx);
        } else {
            let [labels, properties] = values else {
                panic!("expected two creation values")
            };
            self.submit_creation_test(open.popup.id, labels, properties, window, cx);
        }
    }
}

#[test]
fn typed_create_page_replies_require_the_offered_action_and_exact_values() {
    let inputs = CreateInputs {
        revision: 1,
        at: Point { x: 8., y: 8. },
        labels: String::new(),
        properties: "{}".into(),
    };
    let mut popup = inputs.popup(true);
    popup.id = 32;
    let layout = Layout::Create(inputs);
    let values = ["Item".into(), "{}".into()];
    assert!(matches!(
        Reply::decode(&popup, &layout, 32, "graph.stage", &values),
        Some(Reply::Gesture(GestureReply::Stage(Draft::Create(node)))) if node.labels == values[0] && node.properties == values[1]
    ));
    assert!(Reply::decode(&popup, &layout, 31, "graph.stage", &values).is_none());
    assert!(Reply::decode(&popup, &layout, 32, "graph.reverse", &values).is_none());
    assert!(Reply::decode(&popup, &layout, 32, "graph.stage", &values[..1]).is_none());
    assert!(
        Reply::decode(
            &popup,
            &layout,
            32,
            "graph.stage",
            &[String::new(), String::new(), String::new()]
        )
        .is_none()
    );
    popup.items[0].enabled = false;
    assert!(Reply::decode(&popup, &layout, 32, "graph.stage", &values).is_none());
}
