//! One open editor belongs to one selection. Preview and Stage both validate
//! against the current element and the stage, including changes made by undo.

use super::{Editing, Element, Field, Shell, current_text};
use crate::{
    shell::tabs::system_first_weekday,
    theme::ActiveTheme,
    typography::{BODY, SMALL},
    ui::{
        button::{Button, ButtonKind},
        date_picker::{DatePicker, DatePickerEvent},
        segmented::{Segment, SegmentedControl},
        text_input::{InputEvent, TextInput},
    },
};
use gpui::{
    App, Context, Div, Entity, EntityId, FocusHandle, Focusable, Subscription, Window, div,
    prelude::*,
};
use relatitor_core::{
    edit::{
        Change, Stage, Target,
        fields::{Changes, Kind, editable, warning},
    },
    explore::calendar::today,
    result::Value,
    shell::DatabaseId,
};

pub(in crate::shell::inspector) struct Form {
    field: Field,
    target: Target,
    key: Entity<TextInput>,
    value: ValueEditor,
    longitude: Entity<TextInput>,
    picker: Entity<DatePicker>,
    calendar: bool,
    _subscriptions: Vec<Subscription>,
}

enum ValueEditor {
    Text {
        kind: Kind,
        input: Entity<TextInput>,
        _subscription: Subscription,
    },
    Boolean {
        value: bool,
        focus: FocusHandle,
        // Preserve the spelling if the user switches back without choosing a segment.
        original_text: Option<String>,
    },
}

impl ValueEditor {
    fn kind(&self) -> Kind {
        match self {
            Self::Text { kind, .. } => *kind,
            Self::Boolean { .. } => Kind::Boolean,
        }
    }

    fn boolean(text: &str, cx: &Context<Shell>) -> Self {
        let parsed = Kind::Boolean.parse(text, "");
        let value = matches!(parsed, Ok(Value::Boolean(true)));
        Self::Boolean {
            value,
            focus: cx.focus_handle(),
            original_text: parsed.ok().map(|_| text.to_owned()),
        }
    }

    fn text(
        kind: Kind,
        text: &str,
        id: DatabaseId,
        owner: EntityId,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Self {
        let input = cx.new(|cx| TextInput::new(cx).text_value(text));
        let subscription = subscribe_input(&input, id, owner, window, cx);
        Self::Text {
            kind,
            input,
            _subscription: subscription,
        }
    }
}

fn subscribe_input(
    input: &Entity<TextInput>,
    id: DatabaseId,
    owner: EntityId,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> Subscription {
    cx.subscribe_in(
        input,
        window,
        move |shell, _, event, window, cx| match event {
            InputEvent::Changed => shell.change_field(id, owner, |_, _| {}, cx),
            InputEvent::Submitted => shell.stage_field(id, owner, window, cx),
        },
    )
}

fn date_of(text: &str) -> Option<relatitor_core::result::Date> {
    match Kind::Date.parse(text.split(['T', ' ']).next()?, "").ok()? {
        Value::Date(date) => Some(date),
        _ => None,
    }
}

impl Shell {
    pub(super) fn edit_field(
        &mut self,
        id: DatabaseId,
        field: Field,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.inspector.get_mut(id) else {
            return;
        };
        if matches!(state.editing, Editing::Graph(_)) {
            self.edit_graph_field(id, field, window, cx);
            return;
        }
        let (Some(element), Some(stage)) = (Element::stored(&state.details), self.edits.stage(id))
        else {
            return;
        };
        if let Some(form) = Form::open(id, field, element, stage, window, cx) {
            state.editing = Editing::Inline(form);
            cx.notify();
        }
    }

    fn change_field(
        &mut self,
        id: DatabaseId,
        owner: EntityId,
        change: impl FnOnce(&mut Form, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.inspector.get_mut(id) else {
            return;
        };
        let Some(form) = state
            .editing
            .form_mut()
            .filter(|form| form.owner() == owner)
        else {
            return;
        };
        change(form, cx);
        if let Editing::Graph(panel) = &mut state.editing {
            panel.clear_rejection();
        }
        cx.notify();
    }

    fn stage_field(
        &mut self,
        id: DatabaseId,
        owner: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.inspector.get_mut(id) else {
            return;
        };
        match &state.editing {
            Editing::Idle => {}
            Editing::Graph(_) => self.submit_graph_field(id, owner, window, cx),
            Editing::Inline(form) => {
                let (Some(element), Some(stage)) =
                    (Element::stored(&state.details), self.edits.stage_mut(id))
                else {
                    return;
                };
                if let Some(change) = form.change(owner, &element, stage, cx) {
                    stage.push(change);
                    state.editing = Editing::Idle;
                    window.focus(&self.focus_handle, cx);
                    cx.notify();
                }
            }
        }
    }
}

impl Form {
    pub(super) fn open(
        id: DatabaseId,
        field: Field,
        element: Element,
        stage: &Stage,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Option<Self> {
        let changes = Changes::for_target(stage, element.target);
        if changes.deleted {
            return None;
        }
        let label = matches!(field, Field::NewLabel);
        if label && !matches!(element.target, Target::Node(_)) {
            return None;
        }
        let (kind, text, lon) = match &field {
            Field::Property(name) => {
                let value = changes
                    .property(element.properties, name)
                    .filter(|v| editable(v))?;
                Kind::initial(value)
            }
            Field::NewLabel | Field::NewProperty => (Kind::Text, String::new(), String::new()),
            Field::Label(_) => return None,
        };
        let key = cx.new(|cx| {
            TextInput::new(cx).placeholder(if label { "Label name" } else { "Property name" })
        });
        let owner = key.entity_id();
        let value = if kind == Kind::Boolean {
            ValueEditor::boolean(&text, cx)
        } else {
            ValueEditor::text(kind, &text, id, owner, window, cx)
        };
        let longitude = cx.new(|cx| TextInput::new(cx).placeholder("Longitude").text_value(&lon));
        let cursor = date_of(&text).unwrap_or_else(today);
        let picker = cx.new(|cx| {
            DatePicker::new("inspector-field-date", cursor, system_first_weekday(), cx).day_only()
        });
        let subscriptions = vec![
            subscribe_input(&key, id, owner, window, cx),
            subscribe_input(&longitude, id, owner, window, cx),
            cx.subscribe_in(&picker, window, move |shell, _, event, window, cx| {
                if let DatePickerEvent::Chosen((date, _)) = event {
                    shell.change_field(
                        id,
                        owner,
                        |form, cx| {
                            if let ValueEditor::Text { kind, input, .. } = &form.value
                                && form.calendar
                            {
                                let text = kind.with_date(input.read(cx).text(), *date);
                                input.update(cx, |v, cx| v.set_text(&text, cx));
                                form.calendar = false;
                                form.focus_value(window, cx);
                            }
                        },
                        cx,
                    );
                }
            }),
        ];
        let form = Form {
            field,
            target: element.target,
            key,
            value,
            longitude,
            picker,
            calendar: false,
            _subscriptions: subscriptions,
        };
        if matches!(form.field, Field::Property(_)) {
            form.focus_value(window, cx);
        } else {
            window.focus(&form.key.focus_handle(cx), cx);
        }
        Some(form)
    }

    pub(super) fn owner(&self) -> EntityId {
        // This input lives for the whole form, including switches of value editor.
        self.key.entity_id()
    }

    pub(super) fn change(
        &self,
        owner: EntityId,
        element: &Element,
        stage: &Stage,
        cx: &App,
    ) -> Option<Change> {
        if self.owner() != owner {
            return None;
        }
        let changes = Changes::for_target(stage, element.target);
        self.proposal(element, &changes, cx)
            .ok()
            .map(|(change, _)| change)
    }

    pub(super) fn focus_value(&self, window: &mut Window, cx: &mut Context<Shell>) {
        let focus = match &self.value {
            ValueEditor::Text { input, .. } => input.focus_handle(cx),
            ValueEditor::Boolean { focus, .. } => focus.clone(),
        };
        window.focus(&focus, cx);
    }

    fn proposal(
        &self,
        element: &Element,
        changes: &Changes,
        cx: &App,
    ) -> Result<(Change, Option<String>), String> {
        if self.target != element.target || changes.deleted {
            return Err("Select an element to edit.".into());
        }
        let name = self.key.read(cx).text().trim();
        let key = match &self.field {
            Field::Property(key) => key,
            Field::NewLabel => {
                let Target::Node(id) = self.target else {
                    return Err("Only a node has labels.".into());
                };
                if name.is_empty() {
                    return Err("Enter a label.".into());
                }
                if element.labels.iter().any(|l| l == name) || changes.labels.contains_key(name) {
                    return Err("This label is already listed.".into());
                }
                return Ok((
                    Change::AddLabel {
                        id,
                        label: name.to_owned(),
                    },
                    None,
                ));
            }
            Field::NewProperty => {
                if name.is_empty() {
                    return Err("Enter a property name.".into());
                }
                if element.properties.contains_key(name) || changes.properties.contains_key(name) {
                    return Err("This property is already listed.".into());
                }
                name
            }
            Field::Label(_) => return Err("Labels can be added or removed.".into()),
        };
        let observed = element.properties.get(key);
        if observed.is_some_and(|v| !editable(v)) {
            return Err("Vector properties are read-only.".into());
        }
        let value = match &self.value {
            ValueEditor::Text { kind, input, .. } => {
                kind.parse(input.read(cx).text(), self.longitude.read(cx).text())?
            }
            ValueEditor::Boolean { value, .. } => Value::Boolean(*value),
        };
        let warning = observed.and_then(|original| warning(original, &value));
        Ok((
            Change::SetProperty {
                target: self.target,
                key: key.to_owned(),
                value,
            },
            warning,
        ))
    }

    pub(super) fn render(
        &self,
        id: DatabaseId,
        element: &Element,
        changes: &Changes,
        cx: &mut Context<Shell>,
    ) -> Div {
        let theme = cx.theme().clone();
        let mut body = div().flex().flex_col().gap_2().px_3().py_2();
        body = match &self.field {
            Field::Property(key) => body
                .child(BODY.apply(div()).child(format!("Edit {key}")))
                .when_some(changes.property(element.properties, key), |body, value| {
                    body.child(
                        SMALL
                            .apply(div())
                            .text_color(theme.muted)
                            .child(format!("Current · {}", current_text(value))),
                    )
                }),
            Field::NewProperty => body
                .child(BODY.apply(div()).child("Add property"))
                .child(self.key.clone()),
            _ => body.child(self.key.clone()),
        };
        if !matches!(self.field, Field::NewLabel) {
            body = body.child(self.value_editor(id, cx));
        }
        let owner = self.owner();
        let result = self.proposal(element, changes, cx);
        let disabled = result.is_err();
        let message = match result {
            Err(reason) => Some(reason),
            Ok((_, warning)) => warning,
        };
        if let Some(text) = message {
            body = body.child(
                SMALL
                    .apply(div())
                    .debug_selector(|| "inspector-field-message".into())
                    .text_color(theme.warn)
                    .child(text),
            );
        }
        body.child(
            div()
                .flex()
                .gap_2()
                .justify_end()
                .child(div().debug_selector(|| "inspector-cancel".into()).child(
                    Button::new("inspector-cancel", "Cancel").on_click(cx.listener(
                        move |shell, _, window, cx| {
                            shell.cancel_field(id, window, cx);
                        },
                    )),
                ))
                .child(
                    div().debug_selector(|| "inspector-stage".into()).child(
                        Button::new("inspector-stage", "Stage")
                            .kind(ButtonKind::Primary)
                            .disabled(disabled)
                            .on_click(cx.listener(move |shell, _, window, cx| {
                                shell.stage_field(id, owner, window, cx)
                            })),
                    ),
                ),
        )
    }

    fn value_editor(&self, id: DatabaseId, cx: &mut Context<Shell>) -> Div {
        let owner = self.owner();
        let kind = self.value.kind();
        let options = Kind::ALL.into_iter().fold(
            SegmentedControl::new("inspector-field-kind"),
            |options, k| options.option(Segment::new(k.title())),
        );
        let mut body = div().flex().flex_col().gap_2().child(
            options
                .wrap()
                .selected(
                    Kind::ALL
                        .iter()
                        .position(|k| *k == kind)
                        .expect("every inspector value kind has a segment"),
                )
                .on_select(cx.listener(move |shell, at: &usize, window, cx| {
                    let kind = Kind::ALL[*at];
                    shell.change_field(
                        id,
                        owner,
                        |form, cx| {
                            match &mut form.value {
                                ValueEditor::Text { input, .. } if kind == Kind::Boolean => {
                                    form.value = ValueEditor::boolean(input.read(cx).text(), cx);
                                }
                                ValueEditor::Text { kind: current, .. } => *current = kind,
                                ValueEditor::Boolean {
                                    value,
                                    original_text,
                                    ..
                                } if kind != Kind::Boolean => {
                                    let text = original_text.as_deref().unwrap_or(if *value {
                                        "true"
                                    } else {
                                        "false"
                                    });
                                    form.value =
                                        ValueEditor::text(kind, text, id, owner, window, cx);
                                }
                                ValueEditor::Boolean { .. } => {}
                            }
                            form.calendar = false;
                            form.focus_value(window, cx);
                        },
                        cx,
                    );
                })),
        );
        let input = match &self.value {
            ValueEditor::Text { input, .. } => input,
            ValueEditor::Boolean { value, focus, .. } => {
                return body.child(
                    div().id("boolean-value").track_focus(focus).child(
                        SegmentedControl::new("inspector-boolean")
                            .option(Segment::new("False"))
                            .option(Segment::new("True"))
                            .selected(usize::from(*value))
                            .on_select(cx.listener(move |shell, at: &usize, _, cx| {
                                shell.change_field(
                                    id,
                                    owner,
                                    |form, _| {
                                        if let ValueEditor::Boolean {
                                            value,
                                            original_text,
                                            ..
                                        } = &mut form.value
                                        {
                                            *value = *at == 1;
                                            *original_text = None;
                                        }
                                    },
                                    cx,
                                );
                            })),
                    ),
                );
            }
        };
        let title = match kind {
            Kind::Point => "Latitude",
            Kind::List => "List of scalar values",
            Kind::Literal => "Cypher literal",
            Kind::Datetime => "Date and time with optional offset",
            _ => "Value",
        };
        body = body
            .child(SMALL.apply(div()).child(title))
            .child(input.clone());
        if kind == Kind::Point {
            body = body
                .child(SMALL.apply(div()).child("Longitude"))
                .child(self.longitude.clone());
        }
        if matches!(kind, Kind::Date | Kind::Datetime) {
            body = body
                .child(
                    div().debug_selector(|| "inspector-calendar".into()).child(
                        Button::new(
                            "inspector-calendar",
                            if self.calendar {
                                "Hide calendar"
                            } else {
                                "Choose day…"
                            },
                        )
                        .on_click(cx.listener(
                            move |shell, _, window, cx| {
                                let Some(state) = shell.inspector.get_mut(id) else {
                                    return;
                                };
                                if let Some(form) = state
                                    .editing
                                    .form_mut()
                                    .filter(|form| form.owner() == owner)
                                    && let ValueEditor::Text { input, .. } = &form.value
                                {
                                    form.calendar = !form.calendar;
                                    if form.calendar {
                                        if let Some(day) = date_of(input.read(cx).text()) {
                                            form.picker
                                                .update(cx, |picker, cx| picker.move_to(day, cx));
                                        }
                                        window.focus(&form.picker.focus_handle(cx), cx);
                                    }
                                    cx.notify();
                                }
                            },
                        )),
                    ),
                )
                .when(self.calendar, |body| body.child(self.picker.clone()));
        }
        body
    }
}
