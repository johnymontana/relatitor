//! Create node on the native canvas. The popup owns the draft. Choosing a
//! label changes only the hints, never an entered key, value or type.
use std::collections::BTreeMap;

use super::model::{CreateInputs, JSON, LABELS};
use super::{FormDiagnostic, GestureReply, Native, Open, Shell};
use crate::{
    icons::Icon,
    theme::ActiveTheme,
    typography::SMALL,
    ui::{
        button::{Button, ButtonKind},
        code_editor::{CodeEditor, EditorEvent, Language},
        segmented::{Segment, SegmentedControl},
        text_input::{InputEvent, TextInput},
    },
};
use gpui::{
    App, Context, Div, Entity, FocusHandle, Focusable, Subscription, Window, div, prelude::*, px,
};
use relatitor_core::{
    edit::canvas::{self, FormError, Properties, PropertyKey},
    ontology::{self, Document},
    query::{ParamKind, ParamRow},
    shell::DatabaseId,
};

const TYPES: [ParamKind; 5] = [
    ParamKind::String,
    ParamKind::Integer,
    ParamKind::Float,
    ParamKind::Boolean,
    ParamKind::Json,
];

pub(super) struct Create {
    revision: u64,
    labels: Entity<TextInput>,
    pub(super) label_error: Option<FormError>,
    stored: Result<Option<Document>, String>,
    search: Entity<TextInput>,
    rows: Vec<Row>,
    editor: Entity<CodeEditor>,
    advanced: bool,
    rows_changed: bool,
    synced_json: String,
    token: u32,
    _subscriptions: [Subscription; 3],
}

struct Row {
    key: Entity<TextInput>,
    value: ValueEditor,
    _subscription: Subscription,
}

enum ValueEditor {
    Text {
        kind: ParamKind,
        input: Entity<TextInput>,
        _subscription: Subscription,
    },
    Boolean {
        value: bool,
        focus: FocusHandle,
    },
}

fn creation_ontology(
    result: Result<Option<String>, relatitor_core::session::SessionError>,
) -> Result<Option<Document>, String> {
    let source = result.map_err(|error| format!("Could not read the ontology. {error}"))?;
    source.map(Document::parse).transpose().map_err(|problems| {
        let messages = problems
            .into_iter()
            .map(|p| p.message)
            .collect::<Vec<_>>()
            .join("\n");
        format!("Could not parse the ontology. {messages}")
    })
}

impl Shell {
    fn creation(&mut self, token: u32) -> Option<&mut Create> {
        let open = self
            .graph_popups
            .open
            .as_mut()
            .filter(|o| o.popup.id == token)?;
        let Native::Create(create) = &mut open.native else {
            return None;
        };
        Some(create)
    }

    fn recheck_creation(&mut self, token: u32, cx: &mut Context<Self>) {
        let Some(open) = self
            .graph_popups
            .open
            .as_mut()
            .filter(|o| o.popup.id == token)
        else {
            return;
        };
        let Native::Create(create) = &open.native else {
            return;
        };
        if !create.advanced
            || self
                .edits
                .stage(open.database)
                .is_none_or(|s| s.revision() != create.revision)
        {
            return;
        }
        let text = create.editor.read(cx).text();
        let error = canvas::properties(1, text).err();
        if let Some(FormError::Properties { range: Some(range), .. }) = &error
            // Keep typing a new entry after a comma possible.
            && create.editor.read(cx).cursor() != range.end
        {
            create
                .editor
                .update(cx, |e, cx| e.reveal(range.clone(), cx));
        }
        open.diagnostic = error.map(|error| FormDiagnostic {
            revision: create.revision,
            error,
        });
        cx.notify();
    }

    fn submit_creation(&mut self, token: u32, window: &mut Window, cx: &mut Context<Self>) {
        if self.graph_popup_id(cx) != Some(token) {
            return;
        }
        let Some(id) = self
            .route
            .workspace()
            .active_id()
            .filter(|&id| self.canvas_live(id))
        else {
            return;
        };
        let Some(create) = self.creation(token) else {
            return;
        };
        let properties = match create.properties(cx) {
            Ok(props) => props,
            Err(_) => {
                self.recheck_creation(token, cx);
                return;
            }
        };
        match canvas::NewNode::new(create.labels.read(cx).text(), properties) {
            Ok(node) => {
                if self.dismiss_popup(token, window, cx).is_some() {
                    self.answer_gesture(id, GestureReply::Create(node), window, cx);
                }
            }
            Err(error) => {
                create.label_error = Some(error);
                cx.notify();
            }
        }
    }

    fn load_creation_ontology(&self, id: DatabaseId, token: u32, cx: &mut Context<Self>) {
        let Some(session) = self
            .workspace()
            .get(id)
            .and_then(|db| db.session())
            .filter(|s| s.ontology_preview())
        else {
            return;
        };
        let pending = ontology::get(session, self.ask_guardrails(id).run_options());
        let job = cx.background_spawn(async move { creation_ontology(pending.wait()) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |shell, cx| shell.creation_hints(token, result, cx))
                .ok();
        })
        .detach();
    }

    fn creation_hints(
        &mut self,
        token: u32,
        result: Result<Option<Document>, String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(create) = self.creation(token) {
            create.stored = result;
            cx.notify();
        }
    }

    fn add_creation_row(
        &mut self,
        token: u32,
        key: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self
            .graph_popups
            .open
            .as_ref()
            .filter(|o| o.popup.id == token)
        else {
            return;
        };
        let Native::Create(create) = &open.native else {
            return;
        };
        let key = key.unwrap_or_else(|| create.search.read(cx).text().trim().to_owned());
        let hints = create.keys(self, open.database, cx);
        let kind = hints.get(&key).map_or(ParamKind::String, |hint| {
            hint.kind.as_ref().copied().unwrap_or(ParamKind::Json)
        });
        let Some(create) = self.creation(token) else {
            return;
        };
        let row = Row::new(
            ParamRow {
                name: key,
                kind,
                text: String::new(),
            },
            token,
            window,
            cx,
        );
        if row.key.read(cx).text().is_empty() {
            window.focus(&row.key.focus_handle(cx), cx);
        } else {
            row.value.focus(window, cx);
        }
        create.rows.push(row);
        create.rows_changed = true;
        create.search.update(cx, |s, cx| s.set_text("", cx));
        cx.notify();
    }
}

impl Create {
    pub(super) fn new(
        shell: &Shell,
        id: DatabaseId,
        token: u32,
        inputs: &CreateInputs,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Self {
        shell.load_creation_ontology(id, token, cx);
        let labels = cx.new(|cx| {
            TextInput::new(cx)
                .placeholder(LABELS)
                .text_value(&inputs.labels)
        });
        window.focus(&labels.focus_handle(cx), cx);
        let search =
            cx.new(|cx| TextInput::new(cx).placeholder("Search schema or enter a new key"));
        let editor = cx.new(|cx| {
            CodeEditor::new(cx)
                .language(Language::Json)
                .aria_label(JSON)
                .tab_traversal()
                .soft_wrap()
                .max_lines(12)
                .with_text(&inputs.properties)
        });
        let _subscriptions = [
            cx.subscribe_in(
                &labels,
                window,
                move |shell, _, event, window, cx| match event {
                    InputEvent::Changed => {
                        if let Some(create) = shell.creation(token) {
                            create.label_error =
                                canvas::NewNode::labels(create.labels.read(cx).text()).err();
                            cx.notify();
                        }
                    }
                    InputEvent::Submitted => shell.submit_creation(token, window, cx),
                },
            ),
            cx.subscribe_in(
                &search,
                window,
                move |shell, _, event, window, cx| match event {
                    InputEvent::Changed => cx.notify(),
                    InputEvent::Submitted => shell.add_creation_row(token, None, window, cx),
                },
            ),
            cx.subscribe_in(
                &editor,
                window,
                move |shell, _, event, window, cx| match event {
                    EditorEvent::Changed => shell.recheck_creation(token, cx),
                    EditorEvent::Run => shell.submit_creation(token, window, cx),
                },
            ),
        ];
        Self {
            revision: inputs.revision,
            labels,
            label_error: canvas::NewNode::labels(&inputs.labels).err(),
            stored: Ok(None),
            token,
            rows_changed: false,
            synced_json: "{}".into(),
            search,
            rows: Vec::new(),
            editor,
            advanced: inputs.properties != "{}",
            _subscriptions,
        }
    }

    fn keys(&self, shell: &Shell, id: DatabaseId, cx: &App) -> BTreeMap<String, PropertyKey> {
        let catalog = shell
            .workspace()
            .get(id)
            .and_then(|db| db.catalog().catalog());
        canvas::node_keys(
            self.labels.read(cx).text(),
            catalog,
            self.stored.as_ref().ok().and_then(Option::as_ref),
        )
    }

    fn properties(&self, cx: &App) -> Result<Properties, String> {
        if self.advanced {
            canvas::properties(1, self.editor.read(cx).text()).map_err(|e| e.to_string())
        } else {
            self.typed_properties(cx)
        }
    }

    fn typed_properties(&self, cx: &App) -> Result<Properties, String> {
        canvas::typed_properties(self.rows.iter().map(|row| {
            (
                row.key.read(cx).text(),
                row.value.kind(),
                row.value.text(cx),
            )
        }))
    }

    fn switch(&mut self, window: &mut Window, cx: &mut Context<Shell>) {
        let Ok(props) = self.properties(cx) else {
            return;
        };
        // Programmatic replacement also emits Changed. Compare the source
        // with the last synchronized text so that event cannot reorder rows.
        if self.advanced {
            let text = self.editor.read(cx).text();
            if self.synced_json != text {
                self.synced_json = text.to_owned();
                self.rows = canvas::property_rows(&props)
                    .into_iter()
                    .map(|row| Row::new(row, self.token, window, cx))
                    .collect();
            }
            window.focus(&self.search.focus_handle(cx), cx);
        } else {
            if self.rows_changed {
                self.synced_json = props.into_json();
                self.editor
                    .update(cx, |e, cx| e.set_text_at_start(&self.synced_json, cx));
                self.rows_changed = false;
            }
            window.focus(&self.editor.focus_handle(cx), cx);
        }
        self.advanced = !self.advanced;
        cx.notify();
    }

    pub(super) fn render(
        &self,
        shell: &Shell,
        open: &Open,
        cx: &mut Context<Shell>,
    ) -> gpui::Stateful<Div> {
        let token = open.popup.id;
        let keys = self.keys(shell, open.database, cx);
        let error = if self.advanced {
            open.diagnostic
                .as_ref()
                .filter(|d| matches!(d.error, FormError::Properties { .. }))
                .map(|d| d.error.to_string())
        } else {
            self.typed_properties(cx).err()
        };
        let invalid = error.is_some() || self.label_error.is_some();
        open.panel(760., cx)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(LABELS)
                    .child(self.labels.clone()),
            )
            .child(self.render_properties(token, &keys, error, cx))
            .child(
                div()
                    .flex()
                    .gap(px(6.))
                    .child(
                        Button::new("create-stage", "Stage")
                            .kind(ButtonKind::Primary)
                            .disabled(invalid)
                            .on_click(
                                cx.listener(move |s, _, w, cx| s.submit_creation(token, w, cx)),
                            ),
                    )
                    .child(Button::new("create-cancel", "Cancel").on_click(
                        cx.listener(move |s, _, w, cx| s.answer_popup(token, None, &[], w, cx)),
                    )),
            )
    }

    fn render_properties(
        &self,
        token: u32,
        keys: &BTreeMap<String, PropertyKey>,
        error: Option<String>,
        cx: &mut Context<Shell>,
    ) -> Div {
        let theme = cx.theme().clone();
        let mode = if self.advanced {
            "Typed properties"
        } else {
            "Advanced JSON"
        };
        let mut body = div().flex().flex_col().gap(px(8.)).child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(if self.advanced { JSON } else { "Properties" })
                .child(
                    Button::new("create-mode", mode)
                        .disabled(error.is_some())
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if let Some(create) = s.creation(token) {
                                create.switch(w, cx);
                            }
                        })),
                ),
        );
        if self.advanced {
            return body.child(self.editor.clone());
        }
        if let Err(error) = &self.stored {
            let message = format!("Ontology hints unavailable. {error}");
            body = body.child(
                SMALL
                    .apply(div())
                    .id("creation-hint-error")
                    .role(gpui::Role::Status)
                    .aria_label(message.clone())
                    .text_color(theme.danger)
                    .child(message),
            );
        }
        let filter = self.search.read(cx).text().trim().to_lowercase();
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().min_w_0().flex_1().child(self.search.clone()))
                .child(Button::new("create-add", "Add property").on_click(
                    cx.listener(move |s, _, w, cx| s.add_creation_row(token, None, w, cx)),
                )),
        );
        let mut choices = div()
            .id("create-keys")
            .flex()
            .flex_wrap()
            .gap_1()
            .max_h(px(98.))
            .overflow_y_scroll();
        for (i, (name, key)) in keys.iter().enumerate() {
            if !name.to_lowercase().contains(&filter) {
                continue;
            }
            let used = self
                .rows
                .iter()
                .any(|r| r.key.read(cx).text().trim() == name);
            let label = format!(
                "{} · {}{}",
                name,
                match &key.kind {
                    Ok(kind) => kind.title().to_string(),
                    Err(ty) => format!("Unsupported type {ty}"),
                },
                if key.required { " · Required" } else { "" }
            );
            let name = name.clone();
            choices = choices.child(
                Button::new(("create-key", i), label)
                    .disabled(used)
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.add_creation_row(token, Some(name.clone()), w, cx)
                    })),
            );
        }
        body.child(choices)
            .child(
                div()
                    .id("create-rows")
                    .flex()
                    .flex_col()
                    .gap_1()
                    .max_h(px(336.))
                    .overflow_y_scroll()
                    .children(
                        self.rows
                            .iter()
                            .enumerate()
                            .map(|(i, row)| row.render(token, i, cx)),
                    ),
            )
            .when_some(error, |div, message| {
                div.child(
                    SMALL
                        .apply(gpui::div())
                        .text_color(theme.danger)
                        .child(message),
                )
            })
    }
}

fn subscribe_row(
    input: &Entity<TextInput>,
    token: u32,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> Subscription {
    cx.subscribe_in(input, window, move |shell, _, event, w, cx| {
        if let Some(create) = shell.creation(token) {
            match event {
                InputEvent::Submitted => w.focus(&create.search.focus_handle(cx), cx),
                InputEvent::Changed => create.rows_changed = true,
            }
            cx.notify();
        }
    })
}

impl ValueEditor {
    fn new(row: &ParamRow, token: u32, window: &mut Window, cx: &mut Context<Shell>) -> Self {
        if row.kind == ParamKind::Boolean {
            return Self::Boolean {
                value: row.text == "true",
                focus: cx.focus_handle(),
            };
        }
        let input = cx.new(|cx| {
            TextInput::new(cx)
                .placeholder(format!("Value for {}", row.name))
                .text_value(&row.text)
        });
        Self::Text {
            kind: row.kind,
            _subscription: subscribe_row(&input, token, window, cx),
            input,
        }
    }

    fn kind(&self) -> ParamKind {
        match self {
            Self::Text { kind, .. } => *kind,
            Self::Boolean { .. } => ParamKind::Boolean,
        }
    }

    fn text<'a>(&'a self, cx: &'a App) -> &'a str {
        match self {
            Self::Text { input, .. } => input.read(cx).text(),
            Self::Boolean { value, .. } => {
                if *value {
                    "true"
                } else {
                    "false"
                }
            }
        }
    }

    fn focus(&self, window: &mut Window, cx: &mut Context<Shell>) {
        match self {
            Self::Text { input, .. } => window.focus(&input.focus_handle(cx), cx),
            Self::Boolean { focus, .. } => window.focus(focus, cx),
        }
    }

    fn change_kind(
        &mut self,
        key: &Entity<TextInput>,
        kind: ParamKind,
        token: u32,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) {
        let row = ParamRow {
            name: key.read(cx).text().to_owned(),
            kind,
            text: self.text(cx).to_owned(),
        };
        *self = Self::new(&row, token, window, cx);
    }

    fn render(&self, key: &str, token: u32, i: usize, cx: &mut Context<Shell>) -> Div {
        match self {
            Self::Text { input, .. } => div().child(input.clone()),
            Self::Boolean { value, focus } => {
                let label = if *value { "True" } else { "False" };
                div().child(
                    Button::new(("create-boolean", i), label)
                        .aria_label(format!("{key} · {label}"))
                        .track_focus(focus)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if let Some(create) = s.creation(token)
                                && let Some(Row {
                                    value: ValueEditor::Boolean { value, .. },
                                    ..
                                }) = create.rows.get_mut(i)
                            {
                                *value = !*value;
                                create.rows_changed = true;
                                cx.notify();
                            }
                        })),
                )
            }
        }
    }
}

impl Row {
    fn new(row: ParamRow, token: u32, window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let key = cx.new(|cx| {
            TextInput::new(cx)
                .placeholder("Property key")
                .text_value(&row.name)
        });
        Self {
            _subscription: subscribe_row(&key, token, window, cx),
            key,
            value: ValueEditor::new(&row, token, window, cx),
        }
    }

    fn render(&self, token: u32, i: usize, cx: &mut Context<Shell>) -> Div {
        let kind = TYPES.iter().position(|&k| k == self.value.kind()).unwrap();
        let kinds = TYPES
            .iter()
            .fold(SegmentedControl::new(("create-kind", i)), |c, k| {
                c.option(Segment::new(k.title()))
            })
            .selected(kind)
            .on_select(cx.listener(move |s, at: &usize, w, cx| {
                if let Some(&kind) = TYPES.get(*at)
                    && let Some(create) = s.creation(token)
                    && let Some(row) = create.rows.get_mut(i)
                {
                    if row.value.kind() != kind {
                        row.value.change_kind(&row.key, kind, token, w, cx);
                        create.rows_changed = true;
                    }
                    row.value.focus(w, cx);
                    cx.notify();
                }
            }));
        let key = self.key.read(cx).text().to_owned();
        let value = self.value.render(&key, token, i, cx);
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .child(div().w(px(148.)).child(self.key.clone()))
            .child(kinds)
            .child(value.flex_1().min_w_0())
            .child(
                Button::icon_only(("create-remove", i), Icon::Trash, format!("Remove {key}"))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if let Some(create) = s.creation(token)
                            && i < create.rows.len()
                        {
                            create.rows.remove(i);
                            create.rows_changed = true;
                            w.focus(&create.search.focus_handle(cx), cx);
                            cx.notify();
                        }
                    })),
            )
    }
}

#[cfg(test)]
impl Shell {
    pub(super) fn submit_creation_test(
        &mut self,
        token: u32,
        labels: &str,
        json: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let create = self.creation(token).unwrap();
        create
            .labels
            .update(cx, |input, cx| input.set_text(labels, cx));
        create.advanced = true;
        create
            .editor
            .update(cx, |editor, cx| editor.set_text(json, cx));
        self.submit_creation(token, window, cx);
    }

    pub(in crate::shell) fn creation_hint_failure_for_test(
        &mut self,
        token: u32,
        cx: &mut Context<Self>,
    ) {
        self.creation_hints(token, creation_ontology(Ok(Some("invalid: [".into()))), cx);
    }
}

#[test]
fn typed_create_absent_unreadable_and_invalid_ontology() {
    assert_eq!(creation_ontology(Ok(None)).unwrap(), None);
    let read = creation_ontology(Err(relatitor_core::session::SessionError::Engine {
        message: "read failed".into(),
    }))
    .unwrap_err();
    assert!(read.contains("Could not read") && read.contains("read failed"));
    let invalid = creation_ontology(Ok(Some("invalid: [".into()))).unwrap_err();
    assert!(invalid.contains("Could not parse"));
    assert!(invalid.contains(&Document::parse("invalid: [").unwrap_err()[0].message));
}
