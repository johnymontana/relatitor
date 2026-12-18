//! Create node on the native canvas. The popup owns the draft. Choosing a
//! label changes only the hints, never an entered key, value or type.
use std::collections::BTreeMap;

use super::{GestureReply, Native, Open, Shell};
use crate::shell::edit::canvas::{field, item};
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
    graph::{
        Point,
        bridge::{Popup, PopupField, PopupKind},
    },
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

const LABELS: &str = "Labels, separated by commas";
const JSON: &str = "Properties (JSON object)";

pub(in crate::shell) struct CreateInputs {
    pub(in crate::shell) revision: u64,
    pub(in crate::shell) at: Point,
    pub(in crate::shell) labels: String,
    pub(in crate::shell) properties: String,
}

pub(in crate::shell) fn node_fields(labels: &str, properties: &str) -> [PopupField; 2] {
    [field(LABELS, labels), field(JSON, properties)]
}

impl CreateInputs {
    /// The child page still receives the original pair of wire fields.
    pub(super) fn popup(&self) -> Popup {
        Popup {
            id: 0,
            at: self.at,
            title: "Create node".into(),
            kind: PopupKind::Editor,
            fields: node_fields(&self.labels, &self.properties).into(),
            items: vec![item("graph.stage", "Stage"), item("graph.cancel", "Cancel")],
        }
    }
}

pub(super) struct Create {
    revision: u64,
    labels: Entity<TextInput>,
    stored: Option<Document>,
    search: Entity<TextInput>,
    rows: Vec<Row>,
    editor: Entity<CodeEditor>,
    advanced: bool,
    _subscriptions: [Subscription; 3],
}

struct Row {
    key: Entity<TextInput>,
    kind: ParamKind,
    value: Entity<TextInput>,
    boolean: FocusHandle,
    _subscriptions: Vec<Subscription>,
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
        if let Some(range) = error.as_ref().and_then(|e| e.property_range(text))
            // Keep typing a new entry after a comma possible.
            && create.editor.read(cx).cursor() != range.end
        {
            create.editor.update(cx, |e, cx| e.reveal(range, cx));
        }
        open.set_error(create.revision, error);
        cx.notify();
    }

    fn submit_creation(&mut self, token: u32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.graph_popups.open.as_ref() else {
            return;
        };
        let id = open.database;
        if self.graph_popup_id(cx) != Some(token)
            || !self.canvas_live(id)
            || open.popup.accepted_item(token, "graph.stage", 2).is_none()
        {
            return;
        }
        let Native::Create(create) = &open.native else {
            return;
        };
        let Ok(properties) = create.properties(cx) else {
            return;
        };
        let revision = create.revision;
        match canvas::NewNode::new(create.labels.read(cx).text(), properties) {
            Ok(node) => {
                self.dismiss_popup(token, window, cx);
                self.answer_gesture(id, GestureReply::Create(node), window, cx);
            }
            Err(error) => {
                self.graph_popups
                    .open
                    .as_mut()
                    .unwrap()
                    .set_error(revision, Some(error));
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
        let job = cx.background_spawn(async move { Document::parse(pending.wait().ok()??).ok() });
        cx.spawn(async move |this, cx| {
            if let Some(stored) = job.await {
                this.update(cx, |shell, cx| {
                    if let Some(create) = shell.creation(token) {
                        create.stored = Some(stored);
                        cx.notify();
                    }
                })
                .ok();
            }
        })
        .detach();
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
        let kind = hints.get(&key).copied().unwrap_or_default().kind;
        let Some(create) = self.creation(token) else {
            return;
        };
        let row = Row::new(
            ParamRow {
                name: key,
                kind,
                text: if kind == ParamKind::Boolean {
                    "false".into()
                } else {
                    String::new()
                },
            },
            &create.search,
            window,
            cx,
        );
        if row.key.read(cx).text().is_empty() {
            window.focus(&row.key.focus_handle(cx), cx);
        } else {
            row.focus_value(window, cx);
        }
        create.rows.push(row);
        create.search.update(cx, |s, cx| s.set_text("", cx));
        cx.notify();
    }
}

impl Create {
    pub(super) fn new(
        shell: &Shell,
        id: DatabaseId,
        token: u32,
        inputs: CreateInputs,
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
                    InputEvent::Changed => cx.notify(),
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
            stored: None,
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
        canvas::node_keys(self.labels.read(cx).text(), catalog, self.stored.as_ref())
    }

    fn properties(&self, cx: &App) -> Result<Properties, String> {
        if self.advanced {
            canvas::properties(1, self.editor.read(cx).text()).map_err(|e| e.to_string())
        } else {
            self.typed_properties(cx)
        }
    }

    fn typed_properties(&self, cx: &App) -> Result<Properties, String> {
        canvas::typed_properties(
            self.rows
                .iter()
                .map(|row| (row.key.read(cx).text(), row.kind, row.value.read(cx).text())),
        )
    }

    fn switch(&mut self, window: &mut Window, cx: &mut Context<Shell>) {
        let Ok(props) = canvas::properties(1, self.editor.read(cx).text()) else {
            return;
        };
        let Ok(typed) = self.typed_properties(cx) else {
            return;
        };
        // Keep the exact pasted formatting and the user's row order when
        // switching back without an intervening edit.
        let changed = typed != props;
        if self.advanced {
            if changed {
                self.rows = canvas::property_rows(&props)
                    .into_iter()
                    .map(|row| Row::new(row, &self.search, window, cx))
                    .collect();
            }
            window.focus(&self.search.focus_handle(cx), cx);
        } else {
            if changed {
                self.editor
                    .update(cx, |e, cx| e.set_text_at_start(&typed.into_json(), cx));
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
        let invalid = error.is_some();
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
                key.kind.title(),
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

impl Row {
    fn new(
        row: ParamRow,
        search: &Entity<TextInput>,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Self {
        let key = cx.new(|cx| {
            TextInput::new(cx)
                .placeholder("Property key")
                .text_value(&row.name)
        });
        let value = cx.new(|cx| {
            TextInput::new(cx)
                .placeholder(format!("Value for {}", row.name))
                .text_value(&row.text)
        });
        let _subscriptions = [&key, &value]
            .into_iter()
            .map(|field| {
                let search = search.clone();
                cx.subscribe_in(field, window, move |_, _, event, w, cx| {
                    if matches!(event, InputEvent::Submitted) {
                        w.focus(&search.focus_handle(cx), cx);
                    }
                    cx.notify();
                })
            })
            .collect();
        Self {
            key,
            kind: row.kind,
            value,
            boolean: cx.focus_handle(),
            _subscriptions,
        }
    }

    fn focus_value(&self, window: &mut Window, cx: &mut Context<Shell>) {
        if self.kind == ParamKind::Boolean {
            window.focus(&self.boolean, cx);
        } else {
            window.focus(&self.value.focus_handle(cx), cx);
        }
    }

    fn render(&self, token: u32, i: usize, cx: &mut Context<Shell>) -> Div {
        let kind = TYPES.iter().position(|&k| k == self.kind).unwrap();
        let kinds = TYPES
            .iter()
            .fold(SegmentedControl::new(("create-kind", i)), |c, k| {
                c.option(Segment::new(k.title()))
            })
            .selected(kind)
            .on_select(cx.listener(move |s, at: &usize, w, cx| {
                if let Some(&kind) = TYPES.get(*at)
                    && let Some(row) = s.creation(token).and_then(|c| c.rows.get_mut(i))
                {
                    row.kind = kind;
                    if row.kind == ParamKind::Boolean
                        && row.value.read(cx).text().parse::<bool>().is_err()
                    {
                        row.value.update(cx, |v, cx| v.set_text("false", cx));
                    }
                    row.focus_value(w, cx);
                    cx.notify();
                }
            }));
        let key = self.key.read(cx).text();
        let value = if self.kind == ParamKind::Boolean {
            let yes = self.value.read(cx).text() == "true";
            div().child(
                Button::new(("create-boolean", i), if yes { "True" } else { "False" })
                    .aria_label(format!("{key} · {}", if yes { "True" } else { "False" }))
                    .track_focus(&self.boolean)
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(row) = s.creation(token).and_then(|c| c.rows.get(i)) {
                            row.value.update(cx, |v, cx| {
                                v.set_text(if yes { "false" } else { "true" }, cx)
                            });
                            cx.notify();
                        }
                    })),
            )
        } else {
            div().child(self.value.clone())
        };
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
                            w.focus(&create.search.focus_handle(cx), cx);
                            cx.notify();
                        }
                    })),
            )
    }
}
