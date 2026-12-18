//! One open editor belongs to one selection. Preview and Stage both validate
//! against the current element and the stage, including changes made by undo.

use super::{Editing, Element, Field, Shell};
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
use gpui::{App, Context, Div, Entity, EntityId, Focusable, Subscription, Window, div, prelude::*};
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
    kind: Kind,
    key: Entity<TextInput>,
    value: Entity<TextInput>,
    longitude: Entity<TextInput>,
    picker: Entity<DatePicker>,
    calendar: bool,
    boolean: gpui::FocusHandle,
    _subscriptions: Vec<Subscription>,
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

    fn field_form(&mut self, id: DatabaseId) -> Option<&mut Form> {
        match &mut self.inspector.get_mut(id)?.editing {
            Editing::Idle => None,
            Editing::Inline(form) => Some(form),
            Editing::Graph(panel) => panel.form.as_mut(),
        }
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

    fn choose_field_kind(
        &mut self,
        id: DatabaseId,
        kind: Kind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(form) = self.field_form(id) else {
            return;
        };
        form.kind = kind;
        form.calendar = false;
        if kind == Kind::Boolean && kind.parse(form.value.read(cx).text(), "").is_err() {
            form.value.update(cx, |v, cx| v.set_text("false", cx));
        }
        form.focus_value(window, cx);
        cx.notify();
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
        let value = cx.new(|cx| TextInput::new(cx).text_value(&text));
        let longitude = cx.new(|cx| TextInput::new(cx).placeholder("Longitude").text_value(&lon));
        let cursor = date_of(&text).unwrap_or_else(today);
        let picker = cx.new(|cx| {
            DatePicker::new("inspector-field-date", cursor, system_first_weekday(), cx).day_only()
        });
        let owner = value.entity_id();
        let mut subscriptions = Vec::new();
        for input in [&key, &value, &longitude] {
            subscriptions.push(cx.subscribe_in(
                input,
                window,
                move |shell, _, event, window, cx| match event {
                    InputEvent::Changed => {
                        if let Some(state) = shell.inspector.get_mut(id)
                            && let Editing::Graph(panel) = &mut state.editing
                        {
                            panel.field_changed(owner);
                        }
                        cx.notify();
                    }
                    InputEvent::Submitted => shell.stage_field(id, owner, window, cx),
                },
            ));
        }
        subscriptions.push(
            cx.subscribe_in(&picker, window, move |shell, _, event, window, cx| {
                if let DatePickerEvent::Chosen((date, _)) = event
                    && let Some(form) = shell.field_form(id)
                    && form.owner() == owner
                {
                    let text = form.kind.with_date(form.value.read(cx).text(), *date);
                    form.value.update(cx, |v, cx| v.set_text(&text, cx));
                    form.calendar = false;
                    window.focus(&form.value.focus_handle(cx), cx);
                    cx.notify();
                }
            }),
        );
        let form = Form {
            field,
            target: element.target,
            kind,
            key,
            value,
            longitude,
            picker,
            calendar: false,
            boolean: cx.focus_handle(),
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
        self.value.entity_id()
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
        if self.kind == Kind::Boolean {
            window.focus(&self.boolean, cx);
        } else {
            window.focus(&self.value.focus_handle(cx), cx);
        }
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
        let value = self
            .kind
            .parse(self.value.read(cx).text(), self.longitude.read(cx).text())?;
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
                            .child(format!("Current · {}", super::graph::current_text(value))),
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
                .child(
                    Button::new("inspector-cancel", "Cancel").on_click(cx.listener(
                        move |shell, _, window, cx| {
                            shell.cancel_field(id, window, cx);
                        },
                    )),
                )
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
        let options = Kind::ALL.into_iter().fold(
            SegmentedControl::new("inspector-field-kind"),
            |options, k| options.option(Segment::new(k.title())),
        );
        let mut body = div().flex().flex_col().gap_2().child(
            options
                .wrap()
                .selected(Kind::ALL.iter().position(|k| *k == self.kind).unwrap_or(0))
                .on_select(cx.listener(move |shell, at: &usize, w, cx| {
                    shell.choose_field_kind(id, Kind::ALL[*at], w, cx)
                })),
        );
        if self.kind == Kind::Boolean {
            let yes = matches!(
                Kind::Boolean.parse(self.value.read(cx).text(), ""),
                Ok(Value::Boolean(true))
            );
            return body.child(
                div().id("boolean-value").track_focus(&self.boolean).child(
                    SegmentedControl::new("inspector-boolean")
                        .option(Segment::new("False"))
                        .option(Segment::new("True"))
                        .selected(usize::from(yes))
                        .on_select(cx.listener(move |shell, at: &usize, _, cx| {
                            if let Some(form) = shell.field_form(id) {
                                form.value.update(cx, |value, cx| {
                                    value.set_text(if *at == 1 { "true" } else { "false" }, cx)
                                });
                                cx.notify();
                            }
                        })),
                ),
            );
        }
        let title = match self.kind {
            Kind::Point => "Latitude",
            Kind::List => "List of scalar values",
            Kind::Literal => "Cypher literal",
            Kind::Datetime => "Date and time with optional offset",
            _ => "Value",
        };
        body = body
            .child(SMALL.apply(div()).child(title))
            .child(self.value.clone());
        if self.kind == Kind::Point {
            body = body
                .child(SMALL.apply(div()).child("Longitude"))
                .child(self.longitude.clone());
        }
        if matches!(self.kind, Kind::Date | Kind::Datetime) {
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
                                if let Some(form) = shell.field_form(id) {
                                    form.calendar = !form.calendar;
                                    if form.calendar {
                                        if let Some(day) = date_of(form.value.read(cx).text()) {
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
