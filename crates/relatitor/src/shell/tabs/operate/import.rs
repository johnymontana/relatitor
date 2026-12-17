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
    operate::import::{Checked, Plan, Report, Source},
    shell::{DatabaseId, DatabaseTab},
};
use std::path::PathBuf;

mod columns;
use columns::{FileEvent, FileRow};

pub(super) struct Panel {
    target: Entity<TextInput>,
    files: Vec<Entity<FileRow>>,
    state: State,
    notice: Option<String>,
}
enum State {
    Mapping,
    Busy(String),
    Preview(Box<Checked>),
    Imported(PathBuf, Report),
}

impl Panel {
    pub(super) fn navigation_status(&self) -> Option<&'static str> {
        match self.state {
            State::Busy(_) => Some("Running"),
            State::Preview(_) => Some("Review"),
            _ => None,
        }
    }
}

fn input(value: &str, cx: &mut Context<Shell>) -> Entity<TextInput> {
    cx.new(|cx| TextInput::new(cx).mono(true).text_value(value))
}
impl Panel {
    fn plan(&self, cx: &App) -> Plan {
        Plan {
            target: PathBuf::from(self.target.read(cx).text().trim()),
            files: self.files.iter().map(|f| f.read(cx).mapping(cx)).collect(),
        }
    }

    fn add(&mut self, id: DatabaseId, source: Source, cx: &mut Context<Shell>) {
        let file = cx.new(|cx| FileRow::new(source, cx));
        cx.subscribe(&file, move |shell, file, event: &FileEvent, cx| {
            let Some(panel) = shell.operate.imports.get_mut(&id) else {
                return;
            };
            if matches!(panel.state, State::Busy(_) | State::Imported(..)) {
                return;
            }
            if matches!(event, FileEvent::Remove) {
                panel.files.retain(|row| row != &file);
            }
            panel.state = State::Mapping;
            if panel.notice.take().is_some() {
                for (index, row) in panel.files.iter().enumerate() {
                    row.update(cx, |row, cx| row.check_result(index, None, cx));
                }
            }
            cx.notify();
        })
        .detach();
        self.files.push(file);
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
        self.operate.jump(id, super::Section::Import, cx);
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
    for (index, row) in p.files.iter().enumerate() {
        row.update(cx, |row, cx| {
            row.check_result(index, result.as_ref().err().map(String::as_str), cx)
        });
    }
    match result {
        Ok(Done::Sources(sources)) => {
            for source in sources {
                p.add(id, source, cx);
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
            "Reading columns and samples…"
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
            let blocked = p.files.is_empty() || p.files.iter().any(|f| !f.read(cx).valid());
            let buttons = row()
                .child(
                    Button::new("import-files", "Add files…")
                        .on_click(cx.listener(move |s, _, _, cx| choose(s, id, false, cx))),
                )
                .child(
                    Button::new("import-save", "Save mappings…")
                        .disabled(blocked)
                        .on_click(cx.listener(move |s, _, _, cx| choose(s, id, true, cx))),
                );
            content = content
                .child("Choose local files and a new destination. Allow space for temporary copies. Check files runs relate import --check --json on those copies.")
                .child(buttons)
                .children(p.files.iter().cloned())
                .child("New database path")
                .child(p.target.clone())
                .child(
                    row().child(
                        div().debug_selector(|| "import-check".into()).child(
                            Button::new("import-check", "Check files")
                                .disabled(blocked)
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
                            .child(div().debug_selector(|| "import-edit".into()).child(back)),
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
    p.add(id, source, cx);
    cx.notify();
}
#[cfg(test)]
pub(super) fn header_for_test(shell: &Shell, id: DatabaseId, cx: &App) -> String {
    shell.operate.imports[&id].files[0]
        .read(cx)
        .mapping(cx)
        .header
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
