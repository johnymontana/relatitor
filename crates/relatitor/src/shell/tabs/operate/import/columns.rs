//! One file owns both views of its mapping. Programmatic set_text does not
//! emit Changed, so editing either view never resets the active input's caret.
use super::row;
use crate::{
    theme::ActiveTheme,
    ui::{
        button::Button,
        context_menu::{ContextMenu, MenuItem},
        text_input::{InputEvent, TextInput},
        tooltip::Tooltip,
    },
};
use gpui::{
    App, AppContext as _, Context, DismissEvent, Entity, EventEmitter, Subscription, Window,
    anchored, deferred, div, point, prelude::*, px,
};
use relatitor_core::operate::import::{ColumnRole, ColumnSpec, Mapping, Source};

pub(super) enum FileEvent {
    Changed,
    Remove,
}

#[derive(Clone, Copy, PartialEq)]
enum Picker {
    Role,
    Type,
}
const TYPES: &[&str] = &[
    "",
    "string",
    "int",
    "float",
    "boolean",
    "date",
    "datetime",
    "localdatetime",
];

struct Menu {
    column: usize,
    picker: Picker,
    view: Entity<ContextMenu>,
    _dismiss: Subscription,
}

pub(super) struct FileRow {
    source: Source,
    relationships: bool,
    tag: Entity<TextInput>,
    header: Entity<TextInput>,
    advanced: bool,
    columns: Vec<ColumnSpec>,
    names: Vec<Entity<TextInput>>,
    errors: Vec<Option<String>>,
    header_error: Option<String>,
    reported: Option<(usize, String)>,
    menu: Option<Menu>,
}
impl EventEmitter<FileEvent> for FileRow {}

impl FileRow {
    pub(super) fn new(source: Source, cx: &mut Context<Self>) -> Self {
        let relationships = source.suggests_relationships();
        let stem = source
            .path()
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let tag = cx.new(|cx| TextInput::new(cx).mono(true).text_value(stem));
        let header = cx.new(|cx| {
            TextInput::new(cx)
                .mono(true)
                .placeholder("Advanced header")
                .text_value(&source.suggest(relationships))
        });
        cx.subscribe(&header, |file, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Changed) {
                file.parse(cx);
                file.changed(cx);
            }
        })
        .detach();
        let names = source
            .columns()
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let input = cx.new(|cx| {
                    TextInput::new(cx)
                        .mono(true)
                        .placeholder(format!("Output for {name}"))
                });
                cx.subscribe(&input, move |file, input, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Changed) {
                        file.columns[i].name = input.read(cx).text().into();
                        file.write_header(cx);
                    }
                })
                .detach();
                input
            })
            .collect();
        let mut file = Self {
            source,
            relationships,
            tag,
            header,
            names,
            advanced: false,
            columns: vec![],
            errors: vec![],
            header_error: None,
            reported: None,
            menu: None,
        };
        file.parse(cx);
        file
    }

    pub(super) fn mapping(&self, cx: &App) -> Mapping {
        Mapping {
            source: self.source.clone(),
            tag: self.tag.read(cx).text().trim().into(),
            relationships: self.relationships,
            header: self.header.read(cx).text().into(),
        }
    }

    pub(super) fn valid(&self) -> bool {
        self.header_error.is_none() && self.errors.iter().all(Option::is_none)
    }

    pub(super) fn check_result(
        &mut self,
        index: usize,
        reason: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        self.reported = reason.and_then(|text| ColumnSpec::check_error(&self.columns, index, text));
        cx.notify();
    }

    fn parse(&mut self, cx: &mut Context<Self>) {
        match self.source.parse_header(self.header.read(cx).text()) {
            Err(error) => self.header_error = Some(error),
            Ok(mut columns) => {
                self.header_error = None;
                // A skipped field carries no type or group in the header.
                for (next, prior) in columns.iter_mut().zip(&self.columns) {
                    if next.skip && prior.skip {
                        next.clone_from(prior);
                    }
                }
                self.columns = columns;
                for (input, column) in self.names.iter().zip(&self.columns) {
                    input.update(cx, |field, cx| field.set_text(&column.name, cx));
                }
                self.errors = self.source.problems(&self.columns, self.relationships);
            }
        }
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        cx.emit(FileEvent::Changed);
        cx.notify();
    }

    fn write_header(&mut self, cx: &mut Context<Self>) {
        self.header.update(cx, |field, cx| {
            field.set_text(&ColumnSpec::header(&self.columns), cx)
        });
        self.errors = self.source.problems(&self.columns, self.relationships);
        self.changed(cx);
    }

    fn toggle_kind(&mut self, cx: &mut Context<Self>) {
        let default = self.header.read(cx).text() == self.source.suggest(self.relationships);
        self.relationships = !self.relationships;
        if default {
            let header = self.source.suggest(self.relationships);
            self.header
                .update(cx, |field, cx| field.set_text(&header, cx));
        }
        self.parse(cx);
        self.changed(cx);
    }

    fn open(&mut self, column: usize, picker: Picker, window: &mut Window, cx: &mut Context<Self>) {
        let back = window.focused(cx);
        let file = cx.weak_entity();
        let choices = ColumnRole::choices(self.relationships);
        let view = ContextMenu::new(window, cx, |mut menu| {
            let labels: Vec<_> = match picker {
                Picker::Role => choices.iter().map(|role| role.label()).collect(),
                Picker::Type => TYPES.iter().map(|kind| type_name(kind)).collect(),
            };
            for (index, label) in labels.into_iter().enumerate() {
                let file = file.clone();
                menu = menu.item(MenuItem::new(label).on_select(move |_, cx| {
                    file.update(cx, |file, cx| {
                        let spec = &mut file.columns[column];
                        match picker {
                            Picker::Role => {
                                spec.set_role(&choices[index], &file.source.columns()[column]);
                                file.names[column]
                                    .update(cx, |field, cx| field.set_text(&spec.name, cx));
                            }
                            Picker::Type => {
                                if let ColumnRole::Property(kind) = &mut spec.role {
                                    *kind = TYPES[index].into();
                                }
                            }
                        }
                        file.write_header(cx);
                    })
                    .ok();
                }));
            }
            menu
        });
        let dismiss = cx.subscribe_in(
            &view,
            window,
            move |file, _, _: &DismissEvent, window, cx| {
                file.menu = None;
                if let Some(handle) = &back {
                    window.focus(handle, cx);
                }
                cx.notify();
            },
        );
        self.menu = Some(Menu {
            column,
            picker,
            view,
            _dismiss: dismiss,
        });
        cx.notify();
    }

    fn picker(
        &self,
        column: usize,
        picker: Picker,
        value: &str,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let key = match picker {
            Picker::Role => "role",
            Picker::Type => "type",
        };
        let id = format!("import-{key}-{column}");
        let label = format!("{} {key}, {value}", self.source.columns()[column]);
        let menu = self
            .menu
            .as_ref()
            .filter(|m| m.column == column && m.picker == picker);
        div()
            .debug_selector(move || format!("import-{key}-{column}"))
            .child(
                Button::new(
                    id,
                    format!(
                        "{} ▾",
                        relatitor_core::graph::result_view::truncate_caption(value, 13)
                    ),
                )
                .aria_label(label)
                .on_click(
                    cx.listener(move |file, _, window, cx| file.open(column, picker, window, cx)),
                ),
            )
            .when_some(menu, |el, menu| {
                el.child(
                    deferred(
                        anchored()
                            .offset(point(px(0.), px(28.)))
                            .child(menu.view.clone()),
                    )
                    .with_priority(2),
                )
            })
    }

    fn table(&self, cx: &mut Context<Self>) -> gpui::Div {
        let theme = cx.theme().clone();
        let source = || div().flex_1().min_w(px(0.)).truncate();
        let role = || div().w(px(98.)).flex_none();
        let output = || div().w(px(138.)).flex_none();
        let kind = || div().w(px(130.)).flex_none();
        let skip = || div().w(px(74.)).flex_none();
        let line = || div().flex().items_center().gap(px(6.));
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                line()
                    .text_color(theme.muted)
                    .child(source().child("Source"))
                    .child(source().child("Sample"))
                    .child(role().child("Role"))
                    .child(output().child("Output name"))
                    .child(kind().child("Type"))
                    .child(skip().child("Skip")),
            )
            .children(self.columns.iter().enumerate().map(|(i, spec)| {
                let name = self.source.columns()[i].clone();
                let sample = self
                    .source
                    .samples(i)
                    .into_iter()
                    .map(|s| {
                        if s.is_empty() {
                            "(empty)".into()
                        } else {
                            s.replace(['\r', '\n'], " ")
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(" · ");
                let sample = if sample.is_empty() {
                    "—".to_owned()
                } else {
                    sample
                };
                let toggle = if spec.skip { "Include" } else { "Skip" };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        line()
                            .child(
                                source()
                                    .id(("source", i))
                                    .tooltip(Tooltip::text(name.clone(), None))
                                    .child(name.clone()),
                            )
                            .child(
                                source()
                                    .id(("sample", i))
                                    .debug_selector(move || format!("import-sample-{i}"))
                                    .tooltip(Tooltip::text(sample.clone(), None))
                                    .child(sample),
                            )
                            .child(role().map(|el| {
                                if spec.skip {
                                    el.child("Skipped")
                                } else {
                                    el.child(self.picker(i, Picker::Role, spec.role.label(), cx))
                                }
                            }))
                            .child(
                                output()
                                    .debug_selector(move || format!("import-name-{i}"))
                                    .map(|el| {
                                        if !spec.skip && spec.role.stores_name() {
                                            el.child(self.names[i].clone())
                                        } else {
                                            el.child("—")
                                        }
                                    }),
                            )
                            .child(kind().map(|el| {
                                if !spec.skip
                                    && let ColumnRole::Property(value) = &spec.role
                                {
                                    el.child(self.picker(i, Picker::Type, type_name(value), cx))
                                } else {
                                    el.child("—")
                                }
                            }))
                            .child(
                                skip()
                                    .debug_selector(move || format!("import-skip-{i}"))
                                    .child(
                                        Button::new(("skip", i), toggle)
                                            .aria_label(format!("{toggle} {name}"))
                                            .on_click(cx.listener(move |file, _, _, cx| {
                                                file.columns[i].skip = !file.columns[i].skip;
                                                file.write_header(cx);
                                            })),
                                    ),
                            ),
                    )
                    .children(
                        self.errors[i]
                            .as_ref()
                            .or_else(|| {
                                self.reported
                                    .as_ref()
                                    .filter(|(column, _)| *column == i)
                                    .map(|(_, text)| text)
                            })
                            .map(|why| {
                                div()
                                    .debug_selector(move || format!("import-error-{i}"))
                                    .text_color(theme.danger)
                                    .child(format!("{} · {why}", self.source.columns()[i]))
                            }),
                    )
            }))
    }
}

fn type_name(kind: &str) -> &str {
    if kind.is_empty() { "Infer" } else { kind }
}

impl Render for FileRow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (selector, field) = if self.relationships {
            ("Relationships", "Type")
        } else {
            ("Nodes", "Label")
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(10.))
            .bg(theme.deep)
            .child(self.source.path().display().to_string())
            .child(
                row()
                    .child(
                        Button::new("import-kind", format!("{selector} ⇄"))
                            .on_click(cx.listener(|file, _, _, cx| file.toggle_kind(cx))),
                    )
                    .child(field)
                    .child(
                        div()
                            .debug_selector(|| "import-tag".into())
                            .flex_1()
                            .min_w(px(130.))
                            .child(self.tag.clone()),
                    )
                    .child(
                        Button::new("import-remove", "Remove")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(FileEvent::Remove))),
                    ),
            )
            .when(self.header_error.is_none(), |el| el.child(self.table(cx)))
            .child(
                row()
                    .child(
                        div().debug_selector(|| "import-advanced".into()).child(
                            Button::new(
                                "import-advanced",
                                if self.advanced {
                                    "Hide advanced header"
                                } else {
                                    "Advanced header"
                                },
                            )
                            .disabled(self.header_error.is_some())
                            .on_click(cx.listener(|file, _, _, cx| {
                                file.advanced = !file.advanced;
                                cx.notify();
                            })),
                        ),
                    )
                    .child(
                        div()
                            .text_color(theme.muted)
                            .child("Sample shows up to three rows. Check files reads every row."),
                    ),
            )
            .when(self.advanced || self.header_error.is_some(), |el| {
                el.child(
                    div()
                        .debug_selector(|| "import-header".into())
                        .child(self.header.clone()),
                )
            })
            .children(
                self.header_error
                    .as_ref()
                    .map(|why| div().text_color(theme.danger).child(why.clone())),
            )
    }
}
