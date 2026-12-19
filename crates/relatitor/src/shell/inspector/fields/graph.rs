//! Edit a clicked graph element beside the canvas, with the inspector's
//! typed controls. Losing this selection or result retires the form.
#[cfg(test)]
use super::InspectorState;
use super::{
    Changes, Details, Editing, Element, Field, Form, Shell, Target, Value, current_text, editable,
};
use crate::{
    shell::{StatusMessage, edit::canvas::StageCompletion, tabs::query::views::graph},
    theme::ActiveTheme,
    typography::{BODY, HEADING, SMALL},
    ui::{button::Button, section_caption::SectionCaption},
};
use gpui::{AnyElement, Context, EntityId, FocusHandle, KeyDownEvent, Window, div, prelude::*};
use relatitor_core::{
    edit::{Stage, canvas},
    graph::bridge,
    shell::{DatabaseId, DatabaseTab, NoticeId, OpenDatabase, Selected, SelectedElements},
};
use std::collections::BTreeSet;

/// A new form on the same element and revision has a different input entity.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::shell) struct PropertyCheck {
    target: Target,
    revision: u64,
    owner: EntityId,
}

pub(in crate::shell::inspector) struct GraphProperty {
    target: Target,
    pub(super) form: Option<Form>,
    previous: SelectedElements,
    heading: String,
    revision: u64,
    focus: FocusHandle,
    error: Option<String>,
}

impl GraphProperty {
    fn element<'a>(&self, details: &'a Details, stage: &'a Stage) -> Option<Element<'a>> {
        if let Some(properties) = canvas::pending_properties(stage, self.target) {
            Some(Element {
                target: self.target,
                properties,
                labels: &[],
            })
        } else {
            Element::stored(details).filter(|element| element.target == self.target)
        }
    }

    fn check(&self, form: &Form) -> PropertyCheck {
        PropertyCheck {
            target: self.target,
            revision: self.revision,
            owner: form.owner(),
        }
    }

    pub(super) fn clear_rejection(&mut self) {
        self.error = None;
    }
}

#[cfg(test)]
impl InspectorState {
    pub(in crate::shell) fn property_check(&self) -> Option<PropertyCheck> {
        let Editing::Graph(panel) = &self.editing else {
            return None;
        };
        Some(panel.check(panel.form.as_ref()?))
    }
}

impl Shell {
    pub(in crate::shell) fn open_property_target(
        &mut self,
        id: DatabaseId,
        clicked: bridge::Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.canvas_live(id) || self.canvas_checking(id) {
            return;
        }
        let Some(db) = self.workspace().get(id) else {
            return;
        };
        let (Some(stage), Some(model)) = (self.edits.stage(id), db.graph(DatabaseTab::Query))
        else {
            return;
        };
        let (target, heading) = match canvas::property_target(stage, model, &clicked) {
            Ok(target) => target,
            Err(why) => {
                self.edit_warning(id, why, cx);
                return;
            }
        };
        let panel = GraphProperty {
            target,
            heading,
            revision: stage.revision(),
            previous: db.selected_elements().clone(),
            form: None,
            focus: cx.focus_handle(),
            error: None,
        };
        let selected = match clicked {
            bridge::Target::Node { id } => Selected::Node(id.into()),
            bridge::Target::Relationship { id } => Selected::Relationship(id.into()),
        };
        self.inspect_graph_selection(cx);
        graph::show_selection(self, id, Some(selected), cx);
        super::super::prepare_state(self, cx);
        if let Some(state) = self.inspector.get_mut(id) {
            window.focus(&panel.focus, cx);
            state.editing = Editing::Graph(panel);
        }
    }

    pub(in crate::shell) fn property_target_current(&self, id: DatabaseId) -> bool {
        let Some(state) = self.inspector.get(id) else {
            return false;
        };
        let Editing::Graph(panel) = &state.editing else {
            return false;
        };
        self.property_target_matches(id, panel.target, panel.revision, state.showing())
    }

    fn property_target_matches(
        &self,
        id: DatabaseId,
        target: Target,
        revision: u64,
        showing: Option<&Selected>,
    ) -> bool {
        let Some(db) = self.workspace().get(id) else {
            return false;
        };
        self.canvas_live(id)
            && self
                .edits
                .stage(id)
                .is_some_and(|s| s.revision() == revision)
            && !db.selected_elements().is_many()
            && db.selection() == showing
            && db
                .graph(DatabaseTab::Query)
                .is_some_and(|model| match (target, showing) {
                    (Target::Node(n), Some(Selected::Node(id))) => {
                        *id == canvas::graph_id(n).into() && model.node(id).is_some()
                    }
                    (Target::Relationship(r), Some(Selected::Relationship(id))) => {
                        *id == canvas::graph_id(r).into() && model.relationship(id).is_some()
                    }
                    _ => false,
                })
    }

    pub(in crate::shell::inspector) fn prepare_property_target(&mut self, id: DatabaseId) {
        if !self.property_target_current(id) {
            self.close_property_target(id);
        }
    }

    pub(in crate::shell) fn close_property_target(&mut self, id: DatabaseId) {
        if let Some(state) = self.inspector.get_mut(id)
            && matches!(state.editing, Editing::Graph(_))
        {
            state.editing = Editing::Idle;
        }
    }

    pub(super) fn restore_graph_selection(
        &mut self,
        id: DatabaseId,
        panel: GraphProperty,
        cx: &mut Context<Self>,
    ) {
        let showing = self.inspector.get(id).and_then(|state| state.showing());
        if self.property_target_matches(id, panel.target, panel.revision, showing)
            && let Some(db) = self.route.workspace_mut().get_mut(id)
        {
            db.select_many(panel.previous);
            graph::sync_selection(self, id, cx);
        }
    }

    pub(super) fn edit_graph_field(
        &mut self,
        id: DatabaseId,
        field: Field,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.property_target_current(id) || self.canvas_checking(id) {
            return;
        }
        if let Some(state) = self.inspector.get_mut(id)
            && let Editing::Graph(panel) = &mut state.editing
            && let Some(stage) = self.edits.stage(id)
            && let Some(element) = panel.element(&state.details, stage)
            && let Some(form) = Form::open(id, field, element, stage, window, cx)
        {
            panel.form = Some(form);
            panel.error = None;
            cx.notify();
        }
    }

    pub(super) fn submit_graph_field(
        &mut self,
        id: DatabaseId,
        owner: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.property_target_current(id) || self.canvas_checking(id) {
            return;
        }
        let (Some(state), Some(stage)) = (self.inspector.get(id), self.edits.stage(id)) else {
            return;
        };
        let Editing::Graph(panel) = &state.editing else {
            return;
        };
        let (Some(form), Some(element)) = (&panel.form, panel.element(state.details(), stage))
        else {
            return;
        };
        let Some(change) = form.change(owner, &element, stage, cx) else {
            return;
        };
        let check = panel.check(form);
        let mut candidate = stage.clone();
        candidate.push(change);
        window.focus(&panel.focus, cx);
        self.check_canvas_candidate(id, candidate, StageCompletion::Property(check), window, cx);
        cx.notify();
    }

    pub(in crate::shell) fn finish_property_check(
        &mut self,
        id: DatabaseId,
        check: PropertyCheck,
        result: Result<Stage, String>,
        notice: NoticeId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.inspector.get(id) else {
            return;
        };
        if !self.property_target_matches(id, check.target, check.revision, state.showing()) {
            return;
        }
        let Some(state) = self.inspector.get_mut(id) else {
            return;
        };
        let Editing::Graph(panel) = &mut state.editing else {
            return;
        };
        let Some(form) = &panel.form else {
            return;
        };
        if panel.check(form) != check {
            return;
        }
        match result {
            Err(why) => {
                panel.error = Some(why.clone());
                form.focus_value(window, cx);
                self.set_notice(notice, Some(StatusMessage::warning(why)), cx);
            }
            Ok(candidate) => {
                let Some(stage) = self.edits.stage_mut(id) else {
                    return;
                };
                *stage = candidate;
                state.editing = Editing::Idle;
                window.focus(&self.focus_handle, cx);
            }
        }
        cx.notify();
    }
}

pub(in crate::shell::inspector) fn property_panel(
    shell: &Shell,
    db: &OpenDatabase,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let id = db.id();
    let state = shell.inspector.get(id)?;
    let Editing::Graph(panel) = &state.editing else {
        return None;
    };
    let theme = cx.theme().clone();
    let mut body = div()
        .id("graph-property-panel")
        .debug_selector(|| "graph-property-panel".into())
        .track_focus(&panel.focus)
        .flex()
        .flex_col()
        .gap_2()
        .pb_3()
        .on_key_down(cx.listener(move |s, ev: &KeyDownEvent, w, cx| {
            if ev.keystroke.key == "escape" {
                s.cancel_field(id, w, cx);
                cx.stop_propagation();
            }
        }))
        .child(SectionCaption::new("Edit property").rule())
        .child(
            HEADING
                .apply(div().id("property-target"))
                .role(gpui::Role::Heading)
                .aria_label(panel.heading.clone())
                .px_3()
                .whitespace_normal()
                .child(panel.heading.clone()),
        );
    let cancel = Button::new("property-cancel", "Cancel")
        .on_click(cx.listener(move |s, _, w, cx| s.cancel_field(id, w, cx)));
    if shell.canvas_checking(id) {
        return Some(
            body.child(super::super::note("Checking change…", &theme))
                .child(cancel)
                .into_any_element(),
        );
    }
    let stage = shell.edits.stage(id)?;
    let Some(element) = panel.element(state.details(), stage) else {
        let message = match state.details() {
            Details::NotFound => "This element is no longer in the store.",
            Details::Failed(why) => why,
            _ => "Reading properties…",
        };
        return Some(
            body.child(super::super::note(message.to_owned(), &theme))
                .child(cancel)
                .into_any_element(),
        );
    };
    let changes = Changes::for_target(stage, element.target);
    if let Some(form) = &panel.form {
        if let Some(error) = &panel.error {
            body = body.child(
                SMALL
                    .apply(div())
                    .px_3()
                    .text_color(theme.warn)
                    .debug_selector(|| "property-rejected".into())
                    .child(error.clone()),
            );
        }
        return Some(
            body.child(form.render(id, &element, &changes, cx))
                .into_any_element(),
        );
    }
    body = body.child(
        div()
            .flex()
            .flex_wrap()
            .gap_1()
            .px_3()
            .child(Button::new("property-add", "Add property").on_click(
                cx.listener(move |s, _, w, cx| s.edit_field(id, Field::NewProperty, w, cx)),
            ))
            .child(cancel),
    );
    let keys: BTreeSet<_> = element
        .properties
        .keys()
        .map(String::as_str)
        .chain(changes.properties.keys().copied())
        .collect();
    for (index, key) in keys.into_iter().enumerate() {
        let Some(value) = changes.property(element.properties, key) else {
            continue;
        };
        body = body.child(property_row(id, key, value, index, cx));
    }
    Some(body.into_any_element())
}

fn property_row(
    id: DatabaseId,
    key: &str,
    value: &Value,
    index: usize,
    cx: &mut Context<Shell>,
) -> gpui::Div {
    let theme = cx.theme().clone();
    let text = current_text(value);
    let name = key.to_owned();
    let label = format!("Edit {key} · {text}");
    let selector = format!("property-edit-{key}");
    div()
        .flex()
        .items_center()
        .gap_1()
        .px_3()
        .py_1()
        .border_b_1()
        .border_color(theme.line)
        .child(
            div()
                .min_w_0()
                .flex_1()
                .flex()
                .flex_col()
                .child(BODY.apply(div()).truncate().child(key.to_owned()))
                .child(
                    SMALL
                        .apply(div())
                        .text_color(theme.muted)
                        .truncate()
                        .child(text),
                ),
        )
        .when(editable(value), |row| {
            row.child(
                div().debug_selector(move || selector).child(
                    Button::new(("property-edit", index), "Edit")
                        .aria_label(label)
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.edit_field(id, Field::Property(name.clone()), w, cx)
                        })),
                ),
            )
        })
}
