//! Graph popups share one description and one route for answers (#69).
//! GPUI draws them over the native view. A child view draws its own copy.
mod create;

use gpui::{
    AnyElement, Context, DismissEvent, Entity, Focusable, Subscription, Window, actions, anchored,
    deferred, div, point, prelude::*, px,
};
use relatitor_core::{
    edit::canvas::{self, FormError},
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
    menu: Option<Entity<ContextMenu>>,
    fields: Vec<Entity<TextInput>>,
    diagnostic: Option<FormDiagnostic>,
    create: Option<create::Create>,
    _subscriptions: Vec<Subscription>,
}

/// Owned by one popup id. Closing or replacing the editor retires the
/// diagnostic without touching the session notice or query diagnostics.
struct FormDiagnostic {
    revision: u64,
    heading: String,
    error: FormError,
}

impl FormDiagnostic {
    fn title(&self) -> String {
        format!("{}\n{}", self.heading, self.error)
    }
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
        mut popup: Popup,
        revision: u64,
        warning: Option<FormError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let diagnostic = warning.map(|error| {
            let diagnostic = FormDiagnostic {
                revision,
                heading: std::mem::take(&mut popup.title),
                error,
            };
            popup.title = diagnostic.title();
            diagnostic
        });
        self.show_graph_popup(id, DatabaseTab::Query, None, popup, window, cx);
        if let Some(open) = self.graph_popups.open.as_mut() {
            open.diagnostic = diagnostic;
        }
    }

    fn recheck_properties(&mut self, token: u32, field: usize, cx: &mut Context<Self>) {
        let Some(open) = self.graph_popups.open.as_mut() else {
            return;
        };
        if open.popup.id != token {
            return;
        }
        let (revision, text) = if let Some(create) = &open.create {
            if !create.advanced || field != 1 {
                return;
            }
            (create.revision, create.editor.read(cx).text())
        } else {
            let Some(diagnostic) = &open.diagnostic else {
                return;
            };
            if !matches!(diagnostic.error, FormError::Properties { field: affected, .. } if affected == field)
            {
                return;
            }
            (diagnostic.revision, open.fields[field].read(cx).text())
        };
        if self
            .edits
            .stage(open.database)
            .is_none_or(|s| s.revision() != revision)
        {
            return;
        }
        if let Err(error) = canvas::properties(field, text) {
            if let Some(create) = &open.create
                && let Some(range) = error.property_range(text)
                // Keep typing a new entry after a comma possible.
                && create.editor.read(cx).cursor() != range.end
            {
                create.editor.update(cx, |e, cx| e.reveal(range, cx));
            }
            let diagnostic = FormDiagnostic {
                revision,
                heading: open
                    .diagnostic
                    .take()
                    .map_or_else(|| std::mem::take(&mut open.popup.title), |d| d.heading),
                error,
            };
            open.popup.title = diagnostic.title();
            open.diagnostic = Some(diagnostic);
        } else if let Some(diagnostic) = open.diagnostic.take() {
            open.popup.title = diagnostic.heading;
        }
        cx.notify();
    }

    pub(in crate::shell) fn show_graph_popup(
        &mut self,
        id: DatabaseId,
        tab: DatabaseTab,
        target: Option<Target>,
        mut popup: Popup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.graph_popups.serial = self.graph_popups.serial.wrapping_add(1);
        let token = self.graph_popups.serial;
        popup.id = token;
        self.on_graph_hover(id, tab, None, None, cx);
        let mut subscriptions = Vec::new();
        let mut fields = Vec::new();
        let mut menu = None;
        let mut create = None;
        if cfg!(target_os = "macos") || cfg!(test) {
            if popup.kind == PopupKind::Menu {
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
                subscriptions.push(cx.subscribe_in(
                    &entity,
                    window,
                    move |shell, _, _: &DismissEvent, window, cx| {
                        shell.answer_popup(token, None, &[], window, cx);
                    },
                ));
                menu = Some(entity);
            } else {
                if popup
                    .items
                    .first()
                    .is_some_and(|i| i.action == "graph.stage")
                    && let Some(revision) =
                        self.edits.canvas(id).and_then(|c| c.creation_revision())
                {
                    create = Some(create::Create::new(
                        token,
                        revision,
                        &popup.fields[1].value,
                        window,
                        cx,
                    ));
                    self.load_creation_ontology(id, token, cx);
                }
                let count = if create.is_some() {
                    1
                } else {
                    popup.fields.len()
                };
                for (index, field) in popup.fields.iter().take(count).enumerate() {
                    let input = cx.new(|cx| {
                        TextInput::new(cx)
                            .placeholder(field.label.clone())
                            .text_value(&field.value)
                    });
                    subscriptions.push(cx.subscribe_in(
                        &input,
                        window,
                        move |shell, _, event, window, cx| match event {
                            InputEvent::Changed if shell.creation(token).is_some() => cx.notify(),
                            InputEvent::Changed => shell.recheck_properties(token, index, cx),
                            InputEvent::Submitted => shell.submit_popup(token, 0, window, cx),
                        },
                    ));
                    fields.push(input);
                }
                if let Some(first) = fields.first() {
                    window.focus(&first.focus_handle(cx), cx);
                }
            }
        } else {
            self.send_popup(id, Some(popup.clone()), cx);
        }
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
        self.graph_popups.open = Some(Open {
            database: id,
            bulk,
            tab,
            target,
            popup,
            menu,
            fields,
            diagnostic: None,
            create,
            _subscriptions: subscriptions,
            request: self.surfaces.get(id).map(|s| s.read(cx).graph_request()),
        });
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
        let mut values: Vec<_> = open
            .fields
            .iter()
            .map(|f| f.read(cx).text().to_owned())
            .collect();
        if let Some(create) = &open.create {
            if action == "graph.stage" {
                let Ok(text) = create.properties(cx) else {
                    return;
                };
                values.push(text);
            } else {
                values.push(String::new());
            }
        }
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
        let Some(open) = self.graph_popups.open.as_ref() else {
            return;
        };
        if open.popup.id != token {
            return;
        }
        let open = self.graph_popups.open.take().unwrap();
        let id = open.database;
        self.send_popup(id, None, cx);
        cx.notify();
        if !self.popup_current(&open, cx) {
            return;
        }
        if let Some(view) = self.surfaces.get(id) {
            let focus = view.read(cx).page_focus(cx);
            if let Some(focus) = focus {
                window.focus(&focus, cx);
            }
        } else {
            window.focus(&self.focus_handle, cx);
        }
        let Some(action) = action.filter(|key| open.popup.accepts(token, key, values)) else {
            return;
        };
        if matches!(
            action,
            "graph.create" | "graph.draw" | "graph.edit" | "graph.delete"
        ) {
            self.canvas_command(id, action, open.target, open.popup.at, window, cx);
            return;
        }
        if matches!(
            action,
            "graph.stage"
                | "graph.choose_type"
                | "graph.cancel"
                | "graph.preview"
                | "graph.reverse"
        ) || action.starts_with("graph.type.")
        {
            self.answer_gesture(id, action, values, window, cx);
            return;
        }
        if action == "edit.bulk_selection" {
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
            return;
        }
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
        match action {
            "graph.inspect" => self.inspect_graph_selection(cx),
            "graph.expand" => self.expand_selected(id, cx),
            "graph.remove_from_view" => self.remove_from_view(id, cx),
            "graph.fit" => self.fit_graph(id, open.tab, cx),
            "graph.reset_view" => self.reset_graph_view(id, cx),
            _ => {}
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
        if !cfg!(target_os = "macos") && !cfg!(test) {
            return None;
        }
        let origin = self
            .surfaces
            .get(id)
            .and_then(|view| view.read(cx).slot())
            .map(|bounds| bounds.origin)
            .unwrap_or_default();
        let at = origin + point(px(open.popup.at.x as f32), px(open.popup.at.y as f32));
        let token = open.popup.id;
        let layer =
            if let Some(menu) = &open.menu {
                menu.clone().into_any_element()
            } else {
                let theme = cx.theme().clone();
                let editor =
                    div()
                        .id("graph-popup-editor")
                        .occlude()
                        .flex()
                        .flex_col()
                        .debug_selector(|| "graph-editor".into())
                        .w(px(if open.create.is_some() { 760. } else { 380. }))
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
                                .aria_label(open.popup.title.clone())
                                .child(open.popup.title.clone()),
                        )
                        .on_mouse_down_out(cx.listener(move |shell, _, window, cx| {
                            shell.answer_popup(token, None, &[], window, cx);
                            cx.stop_propagation();
                        }))
                        .on_key_down(cx.listener(
                            move |shell, ev: &gpui::KeyDownEvent, window, cx| {
                                if ev.keystroke.key == "escape" {
                                    shell.answer_popup(token, None, &[], window, cx);
                                    cx.stop_propagation();
                                }
                            },
                        ))
                        .children(open.fields.iter().zip(&open.popup.fields).map(
                            |(input, field)| {
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(field.label.clone())
                                    .child(input.clone())
                            },
                        ));
                let mut invalid = false;
                let editor = if let Some(create) = &open.create {
                    let catalog = self
                        .workspace()
                        .get(id)
                        .and_then(|db| db.catalog().catalog());
                    let keys = canvas::node_keys(
                        open.fields[0].read(cx).text(),
                        catalog,
                        create.stored.as_ref(),
                    );
                    let error = if create.advanced {
                        open.diagnostic
                            .as_ref()
                            .filter(|d| matches!(d.error, FormError::Properties { .. }))
                            .map(|d| d.error.to_string())
                    } else {
                        create.typed_properties(cx).err()
                    };
                    invalid = error.is_some();
                    editor.child(create.render(token, &keys, error, cx))
                } else {
                    editor
                };
                let buttons = div().flex().flex_wrap().gap(px(6.)).children(
                    open.popup.items.iter().enumerate().map(|(i, item)| {
                        Button::new(("graph-popup-item", i), item.label.clone())
                            .kind(if i == 0 {
                                ButtonKind::Primary
                            } else {
                                ButtonKind::Default
                            })
                            .disabled(!item.enabled || (i == 0 && invalid))
                            .on_click(cx.listener(move |shell, _, window, cx| {
                                shell.submit_popup(token, i, window, cx)
                            }))
                    }),
                );
                editor.child(buttons).into_any_element()
            };
        Some(
            deferred(anchored().position(at).snap_to_window().child(layer))
                .with_priority(3)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
impl Shell {
    pub(in crate::shell) fn graph_editor_title(&self) -> Option<&str> {
        let open = self.graph_popups.open.as_ref()?;
        (open.popup.kind == PopupKind::Editor).then_some(&open.popup.title)
    }

    pub(in crate::shell) fn submit_graph_test(
        &mut self,
        values: &[&str],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = self.graph_popups.open.as_ref().expect("open graph editor");
        assert_eq!(open.popup.kind, PopupKind::Editor);
        if open.create.is_some() {
            let values = values.iter().map(|v| v.to_string()).collect::<Vec<_>>();
            self.answer_popup(open.popup.id, Some("graph.stage"), &values, window, cx);
            return;
        }
        assert_eq!(open.fields.len(), values.len());
        for (field, value) in open.fields.iter().zip(values) {
            field.update(cx, |input, cx| input.set_text(value, cx));
        }
        self.submit_popup(open.popup.id, 0, window, cx);
    }
}
