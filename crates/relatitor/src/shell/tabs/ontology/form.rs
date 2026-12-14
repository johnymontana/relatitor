//! Graph operations edit a validated draft, never the open database.

use crate::{
    shell::{Shell, panel::Side},
    theme::ActiveTheme,
    typography::SMALL,
    ui::{
        button::{Button, ButtonKind},
        text_input::{InputEvent, TextInput},
    },
};
use gpui::{AnyElement, App, Context, Entity, Focusable, Subscription, Window, div, prelude::*};
use relatitor_core::{
    ontology::studio::{Edit, Type},
    shell::DatabaseId,
};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Mode {
    Node,
    Relationship,
    Rename,
    Property,
}

impl Mode {
    fn label(self) -> &'static str {
        match self {
            Self::Node => "Add node type",
            Self::Relationship => "Add relationship type",
            Self::Rename => "Rename",
            Self::Property => "Set property",
        }
    }
}

pub(super) struct Form {
    mode: Mode,
    fields: Vec<(&'static str, Entity<TextInput>)>,
    error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl Form {
    pub(super) fn pick_endpoint(&mut self, entry: Option<&Type>, cx: &mut Context<Shell>) -> bool {
        if self.mode != Mode::Relationship {
            return false;
        }
        if let Some(Type::Node(id)) = entry {
            let index = if self.fields[1].1.read(cx).text().is_empty() {
                1
            } else {
                2
            };
            self.fields[index]
                .1
                .update(cx, |input, cx| input.set_text(id, cx));
        }
        true
    }

    fn edit(&self, selected: Option<Type>, cx: &App) -> Result<Edit, String> {
        let value = |i: usize| self.fields[i].1.read(cx).text().trim().to_owned();
        let selected = selected.ok_or("Select a type first.");
        Ok(match self.mode {
            Mode::Node => Edit::Node(value(0)),
            Mode::Relationship => Edit::Relationship {
                kind: value(0),
                from: value(1),
                to: value(2),
            },
            Mode::Rename => Edit::Rename(selected?, value(0)),
            Mode::Property => Edit::Property {
                entry: selected?,
                key: value(0),
                kind: value(1),
            },
        })
    }

    pub(super) fn render(&self, id: DatabaseId, cx: &mut Context<Shell>) -> AnyElement {
        let theme = cx.theme().clone();
        div()
            .flex()
            .flex_col()
            .p_3()
            .gap_2()
            .child(self.mode.label())
            .when(self.mode == Mode::Relationship, |d| {
                d.child(
                    SMALL
                        .apply(div())
                        .text_color(theme.muted)
                        .child("Select the endpoints in the graph or enter their YAML IDs."),
                )
            })
            .children(self.fields.iter().map(|(label, field)| {
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(SMALL.apply(div()).text_color(theme.muted).child(*label))
                    .child(field.clone())
            }))
            .when_some(self.error.clone(), |d, error| {
                d.child(SMALL.apply(div()).text_color(theme.danger).child(error))
            })
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("apply-ontology-edit", "Apply to draft")
                            .kind(ButtonKind::Primary)
                            .on_click(cx.listener(move |shell, _, _, cx| {
                                shell.apply_ontology_edit(id, cx)
                            })),
                    )
                    .child(
                        Button::new("cancel-ontology-edit", "Cancel").on_click(cx.listener(
                            move |shell, _, _, cx| {
                                if let Some(studio) = shell.ontology.get_mut(id) {
                                    studio.form = None;
                                    cx.notify();
                                }
                            },
                        )),
                    ),
            )
            .into_any_element()
    }
}

impl Shell {
    pub(super) fn start_ontology_edit(
        &mut self,
        id: DatabaseId,
        mode: Mode,
        property: Option<(&str, &str)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.route.ask_open() {
            self.route.toggle_ask();
        }
        if self.layout.inspector.collapsed {
            self.toggle_panel(Side::Right, cx);
        }
        let Some(studio) = self.ontology.get_mut(id).filter(|s| s.valid()) else {
            return;
        };
        let fields = match mode {
            Mode::Node => vec![("Label", "", "Book")],
            Mode::Relationship => {
                let start = match &studio.selected {
                    Some(Type::Node(id)) => id.as_str(),
                    _ => "",
                };
                vec![
                    ("Type", "", "WROTE"),
                    ("From", start, "person"),
                    ("To", "", "Book"),
                ]
            }
            Mode::Rename => {
                let Some(name) = studio
                    .selected
                    .as_ref()
                    .and_then(|t| t.name(studio.draft.document().model()))
                else {
                    return;
                };
                vec![("Name", name, "New name")]
            }
            Mode::Property => {
                let (name, kind) = property.unwrap_or(("", "STRING"));
                vec![
                    ("Property", name, "title"),
                    ("Type", kind, "STRING, DATE, INTEGER…"),
                ]
            }
        };
        let mut form = Form {
            mode,
            fields: Vec::new(),
            error: None,
            _subscriptions: Vec::new(),
        };
        for (label, value, placeholder) in fields {
            let field = cx.new(|cx| {
                TextInput::new(cx)
                    .placeholder(placeholder)
                    .text_value(value)
            });
            form._subscriptions.push(cx.subscribe(
                &field,
                move |shell, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Submitted) {
                        shell.apply_ontology_edit(id, cx);
                    }
                },
            ));
            form.fields.push((label, field));
        }
        window.focus(&form.fields[0].1.focus_handle(cx), cx);
        studio.form = Some(form);
        cx.notify();
    }

    fn apply_ontology_edit(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        let Some(studio) = self.ontology.get_mut(id).filter(|s| s.valid()) else {
            return;
        };
        let Some(form) = &mut studio.form else {
            return;
        };
        let result = form
            .edit(studio.selected.clone(), cx)
            .and_then(|edit| studio.draft.edit(edit));
        match result {
            Ok((draft, selected)) => {
                let range = draft.key(&selected).unwrap_or(0..0);
                studio.form = None;
                studio.selected = Some(selected);
                studio.draft = draft;
                studio.editor.update(cx, |editor, cx| {
                    editor.set_text(studio.draft.document().source(), cx);
                    editor.reveal_definition(range, cx);
                });
                self.refresh_ontology_graph(id, cx);
            }
            Err(error) => form.error = Some(error),
        }
        cx.notify();
    }
}
