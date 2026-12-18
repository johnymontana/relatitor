//! Create node on the native canvas. The popup owns the draft. Choosing a
//! label changes only the hints, never an entered key, value or type.
use std::collections::BTreeMap;

use super::Shell;
use crate::{
    icons::Icon,
    theme::ActiveTheme,
    typography::SMALL,
    ui::{
        button::Button,
        code_editor::{CodeEditor, EditorEvent, Language},
        segmented::{Segment, SegmentedControl},
        text_input::{InputEvent, TextInput},
    },
};
use gpui::{
    App, Context, Div, Entity, FocusHandle, Focusable, Subscription, Window, div, prelude::*, px,
};
use relatitor_core::{
    edit::canvas::{self, PropertyKey},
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
    pub(super) revision: u64,
    pub(super) stored: Option<Document>,
    search: Entity<TextInput>,
    rows: Vec<Row>,
    pub(super) editor: Entity<CodeEditor>,
    pub(super) advanced: bool,
    _subscriptions: [Subscription; 2],
}

struct Row {
    key: Entity<TextInput>,
    kind: ParamKind,
    value: Entity<TextInput>,
    boolean: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl Shell {
    pub(super) fn creation(&mut self, token: u32) -> Option<&mut Create> {
        let open = self
            .graph_popups
            .open
            .as_mut()
            .filter(|o| o.popup.id == token)?;
        open.create.as_mut()
    }

    pub(super) fn load_creation_ontology(
        &self,
        id: DatabaseId,
        token: u32,
        cx: &mut Context<Self>,
    ) {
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
        let Some(create) = &open.create else { return };
        let key = key.unwrap_or_else(|| create.search.read(cx).text().trim().to_owned());
        let catalog = self
            .workspace()
            .get(open.database)
            .and_then(|db| db.catalog().catalog());
        let hints = canvas::node_keys(
            open.fields[0].read(cx).text(),
            catalog,
            create.stored.as_ref(),
        );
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
        token: u32,
        revision: u64,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Self {
        let search =
            cx.new(|cx| TextInput::new(cx).placeholder("Search schema or enter a new key"));
        let editor = cx.new(|cx| {
            CodeEditor::new(cx)
                .language(Language::Json)
                .aria_label("Properties (JSON object)")
                .tab_traversal()
                .soft_wrap()
                .max_lines(12)
                .with_text(text)
        });
        let _subscriptions = [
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
                    EditorEvent::Changed => shell.recheck_properties(token, 1, cx),
                    EditorEvent::Run => shell.submit_popup(token, 0, window, cx),
                },
            ),
        ];
        Self {
            revision,
            stored: None,
            search,
            rows: Vec::new(),
            editor,
            advanced: text != "{}",
            _subscriptions,
        }
    }

    pub(super) fn properties(&self, cx: &App) -> Result<String, String> {
        if self.advanced {
            let text = self.editor.read(cx).text();
            canvas::properties(1, text).map_err(|e| e.to_string())?;
            Ok(text.to_owned())
        } else {
            self.typed_properties(cx)
        }
    }

    pub(super) fn typed_properties(&self, cx: &App) -> Result<String, String> {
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
        let Ok(text) = self.typed_properties(cx) else {
            return;
        };
        // Keep the exact pasted formatting and the user's row order when
        // switching back without an intervening edit.
        let changed = canvas::properties(1, &text).ok().as_ref() != Some(&props);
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
                    .update(cx, |e, cx| e.set_text_at_start(&text, cx));
            }
            window.focus(&self.editor.focus_handle(cx), cx);
        }
        self.advanced = !self.advanced;
        cx.notify();
    }

    pub(super) fn render(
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
                .child(if self.advanced {
                    "Properties (JSON object)"
                } else {
                    "Properties"
                })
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
                if let Some(row) = s.creation(token).and_then(|c| c.rows.get_mut(i)) {
                    row.kind = TYPES[*at];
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
