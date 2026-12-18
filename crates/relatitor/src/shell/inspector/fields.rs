//! Editing applies to the fully loaded inspector selection only (#68).
//! Input lives with the selection. Staged changes live with the lease.

mod form;
mod graph;

pub(in crate::shell) use graph::PropertyCheck;
pub(super) use graph::{GraphProperty, property_panel};

use gpui::{Context, Div, Window, actions, div, prelude::*};
use relatitor_core::{
    edit::{
        self, ElementId, Target,
        fields::{Changes, editable},
    },
    result::{Map, Value, fold_text, table::cell_text},
    shell::{DatabaseId, Mode, OpenDatabase},
};
use std::collections::BTreeSet;
use std::rc::Rc;

use super::{
    Shell,
    node::{PropertyCell, property_row},
    state::{Details, Editing, InspectorState},
};
use crate::{
    icons::Icon,
    shell::registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError},
    theme::{ActiveTheme, Theme},
    typography::SMALL,
    ui::{button::Button, section_caption::SectionCaption},
};

pub(super) use form::Form;

actions!(inspector, [AddProperty, AddLabel]);

pub fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    r.register(ActionEntry::new::<AddProperty>(
        "inspector.add_property",
        "Stage a property in the inspector",
        ActionScope::Inspector,
        MapsTo::AppOnly,
    ))?;
    r.register(ActionEntry::new::<AddLabel>(
        "inspector.add_label",
        "Stage a label in the inspector",
        ActionScope::Inspector,
        MapsTo::AppOnly,
    ))?;
    Ok(())
}

#[derive(Clone)]
enum Field {
    Property(String),
    NewProperty,
    Label(String),
    NewLabel,
}

struct Element<'a> {
    target: Target,
    properties: &'a Map,
    labels: &'a [String],
}

impl<'a> Element<'a> {
    fn stored(details: &'a Details) -> Option<Self> {
        match details {
            Details::Node(d) => Some(Self {
                target: Target::Node(ElementId::Stored(d.node.id)),
                properties: &d.node.properties,
                labels: &d.node.labels,
            }),
            Details::Relationship(d) => Some(Self {
                target: Target::Relationship(ElementId::Stored(d.relationship.id)),
                properties: &d.relationship.properties,
                labels: &[],
            }),
            _ => None,
        }
    }
}

fn current_text(value: &Value) -> String {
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

impl Editing {
    fn form_mut(&mut self) -> Option<&mut Form> {
        match self {
            Editing::Idle => None,
            Editing::Inline(form) => Some(form),
            Editing::Graph(panel) => panel.form.as_mut(),
        }
    }
}

/// Palette actions reach the form from the root, regardless of key focus.
pub(in crate::shell) fn on_actions<E: InteractiveElement>(this: E, cx: &mut Context<Shell>) -> E {
    this.on_action(
        cx.listener(|s, _: &AddProperty, w, cx| s.add_inspector_field(Field::NewProperty, w, cx)),
    )
    .on_action(cx.listener(|s, _: &AddLabel, w, cx| s.add_inspector_field(Field::NewLabel, w, cx)))
}

impl Shell {
    fn cancel_field(&mut self, id: DatabaseId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = self.inspector.get_mut(id)
            && let Editing::Graph(panel) = std::mem::replace(&mut state.editing, Editing::Idle)
        {
            self.restore_graph_selection(id, panel, cx);
        }
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn add_inspector_field(&mut self, field: Field, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.workspace().active_id() else {
            return;
        };
        if self.edits.stage(id).is_none() {
            self.edit_warning(id, "Enter edit mode to change inspector fields.", cx);
            return;
        }
        if self.route.ask_open() {
            self.route.toggle_ask();
            cx.notify();
        }
        if self.layout.inspector.collapsed {
            self.toggle_panel(crate::shell::Side::Right, cx);
        }
        super::prepare_state(self, cx);
        self.edit_field(id, field, window, cx);
    }

    fn field_action(
        &mut self,
        id: DatabaseId,
        target: Target,
        field: &Field,
        revert: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(element) = self
            .inspector
            .get(id)
            .filter(|state| !matches!(state.editing, Editing::Graph(_)))
            .and_then(|state| Element::stored(state.details()))
            .filter(|e| e.target == target)
        else {
            return;
        };
        let Some(stage) = self.edits.stage_mut(id) else {
            return;
        };
        match field {
            Field::Property(key) => {
                if revert {
                    stage.revert_property(target, key);
                } else {
                    edit::fields::remove_property(
                        stage,
                        target,
                        key.clone(),
                        element.properties.get(key),
                    );
                }
            }
            Field::Label(label) => {
                let Target::Node(node) = target else {
                    return;
                };
                if revert {
                    stage.revert_label(node, label);
                } else {
                    edit::fields::remove_label(
                        stage,
                        node,
                        label.clone(),
                        element.labels.contains(label),
                    );
                }
            }
            _ => return,
        }
        if let Some(state) = self.inspector.get_mut(id) {
            state.editing = Editing::Idle;
        }
        cx.notify();
    }
}

/// Use the ordinary property rows for values and the same copy and expand
/// controls. Do not clone large vectors when refreshing an unrelated field.
pub(super) fn render(
    shell: &Shell,
    db: &OpenDatabase,
    state: &InspectorState,
    cx: &mut Context<Shell>,
) -> Option<Div> {
    let id = db.id();
    if db.mode() != Mode::Editing {
        return None;
    }
    let element = Element::stored(state.details())?;
    let changes = Changes::for_target(shell.edits.stage(id)?, element.target);
    let theme = cx.theme().clone();
    let mut panel = div()
        .debug_selector(|| "inspector-fields".into())
        .flex()
        .flex_col()
        .gap_1();
    if changes.deleted {
        return Some(panel.child(super::note("Staged for deletion.", &theme)));
    }
    if let Editing::Inline(form) = &state.editing {
        return Some(panel.child(form.render(id, &element, &changes, cx)));
    }
    let is_node = matches!(element.target, Target::Node(_));
    if is_node {
        let labels: BTreeSet<_> = element
            .labels
            .iter()
            .map(String::as_str)
            .chain(changes.labels.keys().copied())
            .collect();
        panel = panel.child(SectionCaption::new("Labels").end(
            div().debug_selector(|| "inspector-add-label".into()).child(
                Button::new("inspector-add-label", "+ Label").on_click(
                    cx.listener(move |s, _, w, cx| s.edit_field(id, Field::NewLabel, w, cx)),
                ),
            ),
        ));
        for (index, label) in labels.into_iter().enumerate() {
            let action = changes
                .labels
                .get(label)
                .map(|added| if *added { "Added" } else { "Removed" });
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_3()
                    .child(div().min_w_0().flex_1().truncate().child(label.to_owned()))
                    .child(controls(
                        id,
                        element.target,
                        Field::Label(label.into()),
                        index,
                        action,
                        &theme,
                        cx,
                    )),
            );
        }
    }
    panel = panel.child(
        SectionCaption::new("Properties").end(
            div()
                .debug_selector(|| "inspector-add-property".into())
                .child(
                    Button::new("inspector-add-property", "+ Property").on_click(
                        cx.listener(move |s, _, w, cx| s.edit_field(id, Field::NewProperty, w, cx)),
                    ),
                ),
        ),
    );
    let mut index = 0;
    for cell in state.cells.cells() {
        let key = &*cell.key;
        let proposed = changes.properties.get(key);
        let replacement;
        let current = if let Some(Some(value)) = proposed {
            replacement = PropertyCell {
                key: cell.key.clone(),
                value: Rc::new((*value).clone()),
            };
            &replacement
        } else {
            cell
        };
        let marker = proposed.map(|v| if v.is_some() { "Changed" } else { "Removed" });
        panel = panel.child(row(id, element.target, current, index, marker, state, cx));
        index += 1;
    }
    for (&key, value) in &changes.properties {
        if element.properties.contains_key(key) {
            continue;
        }
        if let Some(value) = value {
            let cell = PropertyCell {
                key: key.to_owned().into(),
                value: Rc::new((*value).clone()),
            };
            panel = panel.child(row(
                id,
                element.target,
                &cell,
                index,
                Some("Added"),
                state,
                cx,
            ));
            index += 1;
        }
    }
    Some(panel.children(super::node::vector_notes(element.properties, &theme)))
}

fn row(
    id: DatabaseId,
    target: Target,
    cell: &PropertyCell,
    index: usize,
    marker: Option<&'static str>,
    state: &InspectorState,
    cx: &mut Context<Shell>,
) -> Div {
    let theme = cx.theme().clone();
    let key = cell.key.to_string();
    let controls = if editable(&cell.value) {
        controls(
            id,
            target,
            Field::Property(key.clone()),
            index,
            marker,
            &theme,
            cx,
        )
    } else {
        SMALL
            .apply(div())
            .text_color(theme.muted)
            .child("Vector · read-only")
    };
    div()
        .flex()
        .flex_col()
        .gap_1()
        .py_1()
        .border_b_1()
        .border_color(theme.line)
        .child(property_row(
            id,
            index,
            cell,
            state.open_values.contains(&key),
            &theme,
            cx,
        ))
        .child(div().flex().px_3().justify_end().child(controls))
}

fn controls(
    id: DatabaseId,
    target: Target,
    field: Field,
    index: usize,
    marker: Option<&'static str>,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> Div {
    let (area, key) = match &field {
        Field::Property(key) => ("property", key),
        Field::Label(key) => ("label", key),
        _ => unreachable!(),
    };
    let remove = field.clone();
    let edit = field.clone();
    let mut buttons = div().flex().flex_wrap().gap_1().items_center();
    if let Some(marker) = marker {
        let selector = format!("inspector-revert-{area}-{key}");
        let revert = field.clone();
        buttons =
            buttons
                .child(SMALL.apply(div()).text_color(theme.warn).child(marker))
                .child(
                    div().debug_selector(move || selector).child(
                        Button::new(
                            (
                                if area == "label" {
                                    "revert-label"
                                } else {
                                    "revert-property"
                                },
                                index,
                            ),
                            "Revert",
                        )
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.field_action(id, target, &revert, true, cx)
                        })),
                    ),
                );
    }
    if marker != Some("Removed") {
        if area == "property" {
            let selector = format!("inspector-edit-{key}");
            buttons = buttons.child(div().debug_selector(move || selector).child(
                Button::icon_only(("edit-property", index), Icon::Edit, "Edit property").on_click(
                    cx.listener(move |s, _, window, cx| s.edit_field(id, edit.clone(), window, cx)),
                ),
            ));
        }
        let selector = format!("inspector-remove-{area}-{key}");
        buttons = buttons.child(
            div().debug_selector(move || selector).child(
                Button::icon_only(
                    (
                        if area == "label" {
                            "remove-label"
                        } else {
                            "remove-property"
                        },
                        index,
                    ),
                    Icon::Trash,
                    "Stage removal",
                )
                .on_click(
                    cx.listener(move |s, _, _, cx| s.field_action(id, target, &remove, false, cx)),
                ),
            ),
        );
    }
    buttons
}

/// Copy what is shown, including a value staged after the last database read.
pub(super) fn proposed<'a>(shell: &'a Shell, id: DatabaseId, key: &str) -> Option<&'a Value> {
    let element = Element::stored(shell.inspector.get(id)?.details())?;
    let changes = Changes::for_target(shell.edits.stage(id)?, element.target);
    changes.properties.get(key).copied().flatten()
}
