//! Edit a clicked graph element beside the canvas, with the inspector's
//! typed controls. Losing this selection or result retires the form.
use super::{Changes, Details, Element, Field, Map, Shell, Target, Value, editable};
use crate::{
    shell::tabs::query::views::graph,
    theme::ActiveTheme,
    typography::{BODY, HEADING, SMALL},
    ui::{button::Button, section_caption::SectionCaption},
};
use gpui::{AnyElement, Context, FocusHandle, KeyDownEvent, Window, div, prelude::*};
use relatitor_core::{
    edit::canvas,
    graph::bridge,
    result::{fold_text, table::cell_text},
    shell::{DatabaseId, DatabaseTab, OpenDatabase, Selected, SelectedElements},
};
use std::collections::BTreeSet;

pub(in crate::shell::inspector) struct GraphProperty {
    pub(super) target: Target,
    pub(super) pending: Option<Map>,
    previous: SelectedElements,
    heading: String,
    revision: u64,
    pub(super) focus: FocusHandle,
    pub(super) error: Option<String>,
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
            pending: canvas::pending_properties(stage, target).cloned(),
            focus: cx.focus_handle(),
            error: None,
        };
        let selected = match clicked {
            bridge::Target::Node { id } => Selected::Node(id),
            bridge::Target::Relationship { id } => Selected::Relationship(id),
        };
        self.inspect_graph_selection(cx);
        graph::show_selection(self, id, Some(selected), cx);
        super::super::prepare_state(self, cx);
        if let Some(state) = self.inspector.get_mut(id) {
            state.form = None;
            window.focus(&panel.focus, cx);
            state.property_target = Some(panel);
        }
    }

    pub(in crate::shell) fn property_target_current(&self, id: DatabaseId) -> bool {
        let Some(state) = self.inspector.get(id) else {
            return false;
        };
        let Some(panel) = &state.property_target else {
            return false;
        };
        let Some(db) = self.workspace().get(id) else {
            return false;
        };
        self.canvas_live(id)
            && self
                .edits
                .stage(id)
                .is_some_and(|s| s.revision() == panel.revision)
            && !db.selected_elements().is_many()
            && db.selection() == state.showing()
            && db
                .graph(DatabaseTab::Query)
                .is_some_and(|model| match state.showing() {
                    Some(Selected::Node(id)) => model.node(id).is_some(),
                    Some(Selected::Relationship(id)) => model.relationship(id).is_some(),
                    _ => false,
                })
    }

    pub(in crate::shell) fn close_property_target(&mut self, id: DatabaseId) {
        if let Some(state) = self.inspector.get_mut(id)
            && state.property_target.take().is_some()
        {
            state.form = None;
        }
    }

    pub(super) fn cancel_field(
        &mut self,
        id: DatabaseId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self.property_target_current(id);
        if let Some(state) = self.inspector.get_mut(id) {
            state.form = None;
            if let Some(panel) = state.property_target.take()
                && current
                && let Some(db) = self.route.workspace_mut().get_mut(id)
            {
                db.select_many(panel.previous);
                graph::sync_selection(self, id, cx);
            }
        }
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(in crate::shell) fn property_check_failed(
        &mut self,
        id: DatabaseId,
        why: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(state) = self.inspector.get_mut(id) {
            if let Some(panel) = &mut state.property_target {
                panel.error = Some(why.to_owned());
            }
            if let Some(form) = &state.form {
                form.focus_value(window, cx);
            }
        }
        cx.notify();
    }
}

pub(super) fn current_text(value: &Value) -> String {
    if !editable(value) {
        return "Vector · read-only".into();
    }
    let text;
    let raw = match value {
        Value::String(s) => s.as_str(),
        _ => {
            text = cell_text(value);
            &text
        }
    };
    let folded = fold_text(raw, 1, 48);
    let suffix = if folded.is_folded() { "…" } else { "" };
    format!("{} · {}{suffix}", value.type_name(), folded.shown)
}

pub(in crate::shell::inspector) fn property_panel(
    shell: &Shell,
    db: &OpenDatabase,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let id = db.id();
    let state = shell.inspector.get(id)?;
    let panel = state.property_target.as_ref()?;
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
    let Some(element) = Element::read(state).filter(|e| e.target == panel.target) else {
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
    let changes = Changes::for_target(shell.edits.stage(id)?, element.target);
    if let Some(form) = &state.form {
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
        let text = current_text(value);
        let name = key.to_owned();
        let label = format!("Edit {key} · {text}");
        let selector = format!("property-edit-{key}");
        body = body.child(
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
                }),
        );
    }
    Some(body.into_any_element())
}
