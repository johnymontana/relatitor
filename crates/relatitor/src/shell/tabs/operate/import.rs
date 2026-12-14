//! Import into a new store. The editable mapping, frozen preview and
//! confirmation live in distinct views so changes always require a new check.
use crate::{
    shell::Shell,
    theme::ActiveTheme,
    typography::{MONO, SMALL},
    ui::{
        button::{Button, ButtonKind},
        progress::InlineProgress,
        section_caption::SectionCaption,
        text_input::TextInput,
    },
};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, PathPromptOptions, div, prelude::*, px,
};
use relatitor_core::{
    cli::SystemCli,
    operate::import::{Checked, Mapping, Plan, Report, Source},
    shell::{DatabaseId, DatabaseTab},
};
use std::path::PathBuf;

pub(super) struct FileRow {
    source: Source,
    relationships: bool,
    tag: Entity<TextInput>,
    header: Entity<TextInput>,
}
pub(super) struct Panel {
    target: Entity<TextInput>,
    files: Vec<FileRow>,
    state: State,
    notice: Option<String>,
}
enum State {
    Mapping,
    Busy(String),
    Preview(Box<Checked>),
    Imported(PathBuf, Report),
}
fn input(value: &str, cx: &mut Context<Shell>) -> Entity<TextInput> {
    cx.new(|cx| TextInput::new(cx).mono(true).text_value(value))
}
impl Panel {
    fn plan(&self, cx: &App) -> Plan {
        Plan {
            target: PathBuf::from(self.target.read(cx).text().trim()),
            files: self
                .files
                .iter()
                .map(|f| Mapping {
                    source: f.source.clone(),
                    tag: f.tag.read(cx).text().trim().into(),
                    relationships: f.relationships,
                    header: f.header.read(cx).text().into(),
                })
                .collect(),
        }
    }
    fn add(&mut self, source: Source, cx: &mut Context<Shell>) {
        let relationships = source
            .columns()
            .iter()
            .any(|n| n.to_ascii_uppercase().contains(":START_ID"));
        let tag = input(
            source
                .path()
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default(),
            cx,
        );
        let header = input(&source.suggest(relationships), cx);
        self.files.push(FileRow {
            source,
            relationships,
            tag,
            header,
        });
    }
}

pub(super) fn ensure(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    if shell.operate.imports.contains_key(&id) {
        return;
    }
    let Some(db) = shell.workspace().get(id) else {
        return;
    };
    let path = db.database().path().with_file_name("imported.rl");
    shell.operate.imports.insert(
        id,
        Panel {
            target: input(&path.to_string_lossy(), cx),
            files: Vec::new(),
            state: State::Mapping,
            notice: None,
        },
    );
}
impl Shell {
    pub(crate) fn show_import(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.workspace().active_id() else {
            return;
        };
        self.select_tab(DatabaseTab::Operate, cx);
        if self.route().mode() == relatitor_core::shell::Mode::Remote {
            return;
        }
        ensure(self, id, cx);
        self.operate
            .scroll
            .requested_panel
            .set(Some("import-panel"));
        cx.notify();
    }
}

enum Done {
    Sources(Vec<Source>),
    Saved(PathBuf),
    Preview(Box<Checked>),
    Imported(PathBuf, Report),
    Cancelled,
}
fn finish(
    shell: &mut Shell,
    id: DatabaseId,
    result: Result<Done, String>,
    cx: &mut Context<Shell>,
) {
    let Some(p) = shell.operate.imports.get_mut(&id) else {
        return;
    };
    p.state = State::Mapping;
    match result {
        Ok(Done::Sources(sources)) => {
            for source in sources {
                p.add(source, cx);
            }
        }
        Ok(Done::Saved(path)) => {
            p.notice = Some(format!("Saved mapping files in {}", path.display()))
        }
        Ok(Done::Preview(check)) => p.state = State::Preview(check),
        Ok(Done::Imported(path, report)) => p.state = State::Imported(path, report),
        Ok(Done::Cancelled) => {}
        Err(reason) => p.notice = Some(format!("Import problem · {reason}")),
    }
    cx.notify();
}
fn choose(shell: &mut Shell, id: DatabaseId, save: bool, cx: &mut Context<Shell>) {
    let Some(p) = shell
        .operate
        .imports
        .get_mut(&id)
        .filter(|p| matches!(p.state, State::Mapping))
    else {
        return;
    };
    let plan = p.plan(cx);
    p.notice = None;
    p.state = State::Busy(
        if save {
            "Saving mappings…"
        } else {
            "Reading column names…"
        }
        .into(),
    );
    let dialog = cx.prompt_for_paths(PathPromptOptions {
        files: !save,
        directories: save,
        multiple: !save,
        prompt: Some(if save { "Save here" } else { "Add files" }.into()),
    });
    cx.spawn(async move |this, cx| {
        let result = match dialog.await {
            Ok(Ok(Some(paths))) if !paths.is_empty() => {
                cx.background_spawn(async move {
                    if save {
                        plan.save_mappings(&paths[0]).map(Done::Saved)
                    } else {
                        paths
                            .iter()
                            .map(|p| {
                                Source::inspect(p)
                                    .map_err(|reason| format!("{} · {reason}", p.display()))
                            })
                            .collect::<Result<Vec<_>, _>>()
                            .map(Done::Sources)
                    }
                })
                .await
            }
            Ok(Err(e)) => Err(e.to_string()),
            _ => Ok(Done::Cancelled),
        };
        this.update(cx, |shell, cx| finish(shell, id, result, cx))
            .ok();
    })
    .detach();
    cx.notify();
}
pub(super) fn start(shell: &mut Shell, id: DatabaseId, confirm: bool, cx: &mut Context<Shell>) {
    let Some(p) = shell.operate.imports.get_mut(&id) else {
        return;
    };
    if !matches!(
        (&p.state, confirm),
        (State::Mapping, false) | (State::Preview(_), true)
    ) {
        return;
    }
    let plan = p.plan(cx);
    let status = match &p.state {
        State::Preview(review) => {
            if review.plan() != &plan {
                p.state = State::Mapping;
                p.notice = Some("The form changed. Check the files again.".into());
                cx.notify();
                return;
            }
            format!("Importing… {}", review.command())
        }
        _ => "Preparing local copies and running relate import --check --json…".into(),
    };
    p.notice = None;
    let state = std::mem::replace(&mut p.state, State::Busy(status));
    let task = cx.background_spawn(async move {
        let cli = SystemCli::find();
        match state {
            State::Preview(review) => review
                .import(&cli)
                .map(|report| Done::Imported(plan.target, report)),
            _ => plan
                .check(&cli)
                .map(|preview| Done::Preview(Box::new(preview))),
        }
    });
    cx.spawn(async move |this, cx| {
        let result = task.await;
        this.update(cx, |s, cx| finish(s, id, result, cx)).ok();
    })
    .detach();
    cx.notify();
}
fn report_view(report: &Report) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(format!(
            "{} nodes · {} relationships",
            report.nodes, report.relationships
        ))
        .children(report.schema.iter().map(|schema| {
            let columns = schema
                .columns
                .iter()
                .map(|c| format!("{} ({})", c.name, c.kind))
                .collect::<Vec<_>>()
                .join(", ");
            MONO.apply(div())
                .child(format!("{} · {} · {columns}", schema.kind, schema.tag))
        }))
}
fn row() -> gpui::Div {
    div().flex().items_center().flex_wrap().gap(px(8.))
}
pub(super) fn panel(shell: &Shell, id: DatabaseId, cx: &mut Context<Shell>) -> AnyElement {
    let theme = cx.theme().clone();
    let mut content = SMALL
        .apply(div())
        .debug_selector(|| "import-panel".into())
        .flex()
        .flex_col()
        .gap(px(10.))
        .p(px(16.))
        .rounded(px(6.))
        .border_1()
        .border_color(theme.line)
        .bg(theme.raised)
        .child(SectionCaption::new("Import CSV or Parquet"));
    let Some(p) = shell.operate.imports.get(&id) else {
        return content.into_any_element();
    };
    let back =
        Button::new("import-edit", "Edit mapping").on_click(cx.listener(move |shell, _, _, cx| {
            if let Some(p) = shell.operate.imports.get_mut(&id)
                && !matches!(p.state, State::Busy(_))
            {
                p.state = State::Mapping;
                cx.notify();
            }
        }));
    match &p.state {
        State::Mapping => {
            content=content.child("Choose local files and a new destination. The check prepares temporary copies and runs relate import --check --json. Allow enough free space for the copies.")
       .child(row().child(Button::new("import-files","Add files…").on_click(cx.listener(move|s,_,_,cx|choose(s,id,false,cx))))
       .child(Button::new("import-save","Save mappings…").disabled(p.files.is_empty()).on_click(cx.listener(move|s,_,_,cx|choose(s,id,true,cx)))));
            if !p.files.is_empty() {
                content=content.child(div().text_color(theme.muted).child("Enter one header per column in order. Use id:ID(Person),name,age:int for nodes and :START_ID(Person),:END_ID(Person),since:date for relationships. Leave property types blank to infer them."));
            }
            for (i, file) in p.files.iter().enumerate() {
                let selector = if file.relationships {
                    "Relationships"
                } else {
                    "Nodes"
                };
                let field = if file.relationships { "Type" } else { "Label" };
                content = content.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .p(px(10.))
                        .bg(theme.deep)
                        .child(format!("{} · {}", i + 1, file.source.path().display()))
                        .child(
                            row()
                                .child(
                                    Button::new(("import-kind", i), format!("{selector} ⇄"))
                                        .on_click(cx.listener(move |s, _, _, cx| {
                                            if let Some(file) = s
                                                .operate
                                                .imports
                                                .get_mut(&id)
                                                .and_then(|p| p.files.get_mut(i))
                                            {
                                                let default =
                                                    file.source.suggest(file.relationships);
                                                file.relationships = !file.relationships;
                                                if file.header.read(cx).text() == default {
                                                    file.header = input(
                                                        &file.source.suggest(file.relationships),
                                                        cx,
                                                    )
                                                }
                                                cx.notify();
                                            }
                                        })),
                                )
                                .child(field)
                                .child(div().flex_1().min_w(px(130.)).child(file.tag.clone()))
                                .child(Button::new(("import-remove", i), "Remove").on_click(
                                    cx.listener(move |s, _, _, cx| {
                                        if let Some(p) = s.operate.imports.get_mut(&id)
                                            && i < p.files.len()
                                        {
                                            p.files.remove(i);
                                            cx.notify();
                                        }
                                    }),
                                )),
                        )
                        .child(format!(
                            "Source columns · {}",
                            file.source.columns().join(", ")
                        ))
                        .child(file.header.clone()),
                );
            }
            content = content
                .child("New database path")
                .child(p.target.clone())
                .child(
                    row().child(
                        div().debug_selector(|| "import-check".into()).child(
                            Button::new("import-check", "Check files")
                                .disabled(p.files.is_empty())
                                .on_click(cx.listener(move |s, _, _, cx| start(s, id, false, cx))),
                        ),
                    ),
                );
        }
        State::Busy(text) => {
            content = content.child(InlineProgress::new("import-progress", text.clone()))
        }
        State::Preview(check) => {
            content =
                content
                    .child(
                        div()
                            .debug_selector(|| "import-preview".into())
                            .child(format!(
                                "Dry run passed · {}",
                                check.plan().target.display()
                            )),
                    )
                    .children(
                        check.plan().files.iter().map(|f| {
                            div().child(format!("{} → {}", f.source.path().display(), f.tag))
                        }),
                    )
                    .child(report_view(check.preview()))
                    .child("Confirm to import the checked copies with this command.")
                    .child(MONO.apply(div()).child(check.command()))
                    .child(
                        row()
                            .child(
                                div().debug_selector(|| "import-run".into()).child(
                                    Button::new("import-run", "Import into new database")
                                        .kind(ButtonKind::Primary)
                                        .on_click(
                                            cx.listener(move |s, _, _, cx| start(s, id, true, cx)),
                                        ),
                                ),
                            )
                            .child(back),
                    );
        }
        State::Imported(path, report) => {
            let path = path.clone();
            content = content
                .child(
                    div()
                        .debug_selector(|| "import-done".into())
                        .child(format!("Counts and schema match · {}", path.display())),
                )
                .child(report_view(report))
                .child(
                    row()
                        .child(div().debug_selector(|| "import-open".into()).child(
                            Button::new("import-open", "Open database").on_click(cx.listener(
                                move |s, _, _, cx| {
                                    s.open_paths(vec![path.clone()], cx);
                                },
                            )),
                        ))
                        .child(back),
                );
        }
    }
    content
        .children(p.notice.as_ref().map(|n| div().child(n.clone())))
        .into_any_element()
}

#[cfg(test)]
pub(super) fn add_for_test(
    shell: &mut Shell,
    id: DatabaseId,
    source: Source,
    cx: &mut Context<Shell>,
) {
    let p = shell.operate.imports.get_mut(&id).unwrap();
    p.add(source, cx);
    cx.notify();
}
#[cfg(test)]
pub(super) fn stage(shell: &Shell, id: DatabaseId) -> &'static str {
    let p = &shell.operate.imports[&id];
    if let Some(notice) = &p.notice {
        panic!("{notice}");
    }
    match p.state {
        State::Mapping => "mapping",
        State::Busy(_) => "busy",
        State::Preview(_) => "preview",
        State::Imported(..) => "done",
    }
}
