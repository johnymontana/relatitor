//! The Back up and convert panel (issue #56): copy the database showing to a
//! new path, as a directory or a `.rl` file, keeping its snapshot format or
//! converting it to Parquet, JSON or Markdown (`docs/design/screens.md`,
//! "H. Operate"; ADR-0040).
//!
//! The copy is the embedded engine's clone, through
//! [`relatitor_core::operate::clone::run_clone`], which checks the target,
//! copies, and counts the source and the copy. It blocks, so it runs on a
//! background task; the panel shows the time passed, redrawn every second.
//! The engine's clone has no progress and no cancel, so there is no
//! percentage and no Stop. The panel shows the `relate clone` command that
//! makes the same copy (ADR-0007).
//!
//! Nothing is ever overwritten: an existing target is reported before
//! anything is written, with the next free name to use instead. The source is
//! only ever opened read-only.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, AppContext as _, ClipboardItem, Context, Entity, Subscription, Task, div,
    prelude::*, px,
};
use relatitor_core::engine::RelateEngine;
use relatitor_core::operate::clone::{
    CloneError, ClonePlan, CloneReport, Side, TargetCheck, TargetForm, check_target,
    default_target, elapsed_words, equivalent_command, next_free_name, offers, run_clone,
    with_form,
};
use relatitor_core::session::{SessionError, SnapshotFormat};
use relatitor_core::shell::DatabaseId;

use crate::icons::{Icon, icon};
use crate::shell::Shell;
use crate::theme::ActiveTheme;
use crate::typography::{MONO, SMALL};
use crate::ui::button::{Button, ButtonKind};
use crate::ui::progress::InlineProgress;
use crate::ui::section_caption::SectionCaption;
use crate::ui::segmented::{Segment, SegmentedControl};
use crate::ui::text_input::{InputEvent, TextInput};

/// How often the time passed is redrawn while a copy runs.
pub const TICK: Duration = Duration::from_secs(1);

/// The format choices, in the order the panel shows them: `None` keeps the
/// source's.
pub const FORMATS: [Option<SnapshotFormat>; 4] = [
    None,
    Some(SnapshotFormat::Parquet),
    Some(SnapshotFormat::Json),
    Some(SnapshotFormat::Markdown),
];

/// What the panel says while a copy runs, under the time passed.
pub const NO_STOP: &str = "Relate's clone has no progress and cannot be stopped part way; \
                           it ends on its own. The database stays open read-only meanwhile.";

/// The Back up and convert panel of every open database, by id.
#[derive(Default)]
pub struct OperateTabs {
    by_database: HashMap<DatabaseId, BackupPanel>,
    pub(super) extensions: HashMap<DatabaseId, super::extensions::Panel>,
    pub(super) sync: super::sync::Tabs,
    pub(super) imports: HashMap<DatabaseId, super::import::Panel>,
    /// The Limits and durability panel of every open database (issue #232).
    pub engine_settings: super::engine_settings::EngineSettingsPanels,
    pub(super) navigation: HashMap<DatabaseId, super::navigation::Navigation>,
    pub(super) picker: Option<super::navigation::Picker>,
    pub(super) visible: Option<DatabaseId>,
}

impl OperateTabs {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, id: DatabaseId) -> Option<&BackupPanel> {
        self.by_database.get(&id)
    }

    pub fn get_mut(&mut self, id: DatabaseId) -> Option<&mut BackupPanel> {
        self.by_database.get_mut(&id)
    }

    /// Forgets the panel of `id`. A copy that is running goes on to its end
    /// on its background thread (the engine cannot stop it); its result is
    /// dropped.
    pub fn drop_for(&mut self, id: DatabaseId) {
        self.by_database.remove(&id);
        self.imports.remove(&id);
        self.sync.panels.remove(&id);
        self.extensions.remove(&id);
        self.engine_settings.drop_for(id);
        self.navigation.remove(&id);
    }
}

/// A copy that is running.
pub struct Running {
    pub started: Instant,
    pub plan: ClonePlan,
    _task: Task<()>,
    _ticker: Task<()>,
}

/// One database's Back up and convert panel.
pub struct BackupPanel {
    /// The store being copied.
    pub source: PathBuf,
    /// The target path, as typed.
    pub path: Entity<TextInput>,
    /// The snapshot format of the copy; `None` keeps the source's.
    pub format: Option<SnapshotFormat>,
    /// What is at the target now, checked when the path changes.
    pub check: TargetCheck,
    pub running: Option<Running>,
    /// The last copy's result, kept until the next starts.
    pub outcome: Option<(ClonePlan, Result<CloneReport, CloneError>)>,
    /// The command was copied to the clipboard, for the plan as it is now.
    pub copied: bool,
    _subscriptions: Vec<Subscription>,
}

impl BackupPanel {
    /// The copy the panel would make now.
    pub fn plan(&self, cx: &gpui::App) -> ClonePlan {
        ClonePlan {
            source: self.source.clone(),
            target: PathBuf::from(self.path.read(cx).text().trim()),
            format: self.format.clone(),
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }
}

/// Makes the panel of `id` if it has none, with the default target beside
/// the source.
pub(super) fn ensure(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    if shell.operate.get(id).is_some() {
        return;
    }
    let Some(db) = shell.route().workspace().get(id) else {
        return;
    };
    if db.mode() == relatitor_core::shell::Mode::Remote {
        return;
    }
    let source = db.database().path().to_path_buf();
    let form = TargetForm::of(&source);
    let target = default_target(&source, form);
    let text = target.to_string_lossy().into_owned();
    let path = cx.new(|cx| TextInput::new(cx).mono(true).text_value(&text));
    let subscriptions =
        vec![
            cx.subscribe(&path, move |shell, _, event: &InputEvent, cx| match event {
                InputEvent::Changed => recheck(shell, id, cx),
                InputEvent::Submitted => {
                    start(shell, id, cx);
                }
            }),
        ];
    let mut panel = BackupPanel {
        source,
        path,
        format: None,
        check: TargetCheck::Free,
        running: None,
        outcome: None,
        copied: false,
        _subscriptions: subscriptions,
    };
    panel.check = check_target(&panel.plan(cx));
    shell.operate.by_database.insert(id, panel);
}

/// Checks the target of `id` again after its path changed.
pub(super) fn recheck(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(panel) = shell.operate.get_mut(id) else {
        return;
    };
    let plan = panel.plan(cx);
    panel.check = check_target(&plan);
    // A format the new form does not offer goes back to Keep.
    if let Some(format) = &panel.format
        && !offers(plan.form(), format)
    {
        panel.format = None;
    }
    panel.copied = false;
    cx.notify();
}

/// Sets the target path of `id` to `path`.
pub(super) fn set_path(shell: &mut Shell, id: DatabaseId, path: &Path, cx: &mut Context<Shell>) {
    let Some(panel) = shell.operate.get(id) else {
        return;
    };
    let input = panel.path.clone();
    let text = path.to_string_lossy().into_owned();
    input.update(cx, |input, cx| input.set_text(&text, cx));
    recheck(shell, id, cx);
}

/// Makes the target of `id` a directory or a `.rl` file, by its suffix.
pub(super) fn set_form(
    shell: &mut Shell,
    id: DatabaseId,
    form: TargetForm,
    cx: &mut Context<Shell>,
) {
    let Some(panel) = shell.operate.get(id) else {
        return;
    };
    let path = with_form(&panel.plan(cx).target, form);
    set_path(shell, id, &path, cx);
}

pub(super) fn set_format(
    shell: &mut Shell,
    id: DatabaseId,
    format: Option<SnapshotFormat>,
    cx: &mut Context<Shell>,
) {
    if let Some(panel) = shell.operate.get_mut(id) {
        panel.format = format;
        panel.copied = false;
        cx.notify();
    }
}

/// Puts the target of `id` at the next free name in its folder.
fn use_next_free(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(panel) = shell.operate.get(id) else {
        return;
    };
    let target = panel.plan(cx).target;
    let (Some(folder), Some(name)) = (target.parent(), target.file_name()) else {
        return;
    };
    let free = next_free_name(folder, &name.to_string_lossy());
    set_path(shell, id, &free, cx);
}

/// Starts the copy of `id`, if the target is free and none runs. The target
/// is checked again first; when it is not free, its notice shows and nothing
/// starts. Returns whether it started.
pub(super) fn start(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) -> bool {
    if shell
        .workspace()
        .get(id)
        .is_some_and(|db| db.mode() == relatitor_core::shell::Mode::Remote)
    {
        return false;
    }
    let Some(panel) = shell.operate.get_mut(id) else {
        return false;
    };
    if panel.running.is_some() {
        return false;
    }
    let plan = panel.plan(cx);
    panel.check = check_target(&plan);
    if panel.check != TargetCheck::Free {
        cx.notify();
        return false;
    }
    let work = plan.clone();
    let copying = cx.background_spawn(async move { run_clone(&RelateEngine, &work) });
    let task = cx.spawn(async move |this, cx| {
        let result = copying.await;
        this.update(cx, |shell, cx| finish(shell, id, result, cx))
            .ok();
    });
    let ticker = cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor().timer(TICK).await;
            let running = this
                .update(cx, |shell, cx| {
                    cx.notify();
                    shell.operate.get(id).is_some_and(BackupPanel::is_running)
                })
                .unwrap_or(false);
            if !running {
                break;
            }
        }
    });
    panel.running = Some(Running {
        started: Instant::now(),
        plan,
        _task: task,
        _ticker: ticker,
    });
    panel.outcome = None;
    cx.notify();
    true
}

/// A copy of `id` ended.
fn finish(
    shell: &mut Shell,
    id: DatabaseId,
    result: Result<CloneReport, CloneError>,
    cx: &mut Context<Shell>,
) {
    let Some(panel) = shell.operate.get_mut(id) else {
        return;
    };
    let Some(running) = panel.running.take() else {
        return;
    };
    panel.outcome = Some((running.plan, result));
    // The copy is there now: the same path is no longer free.
    let plan = panel.plan(cx);
    panel.check = check_target(&plan);
    cx.notify();
}

/// What the panel says about a copy that did not finish, from the typed
/// error, never its text, except the engine's own words for an error with no
/// type of its own.
pub fn failure_words(err: &CloneError) -> String {
    match err {
        CloneError::Target(check) => check.notice().unwrap_or_default().to_owned(),
        CloneError::Clone(SessionError::Locked { path }) => format!(
            "{} is held by a writer in another process. Relate cannot read a .rl file \
             while its writer has it open, so it cannot be copied now; nothing was written. \
             Back it up once that process has closed it. A directory store can be copied \
             beside its writer: the copy holds its last checkpoint and the log after it.",
            path.display()
        ),
        CloneError::Clone(SessionError::NotFound { path }) => {
            format!("No Relate store is at {} any more.", path.display())
        }
        CloneError::Clone(err) => {
            format!("Relate did not make the copy, and removed what it had begun: {err}.")
        }
        CloneError::Verify { side, error } => format!(
            "The copy was made, but the {} could not be counted to check it: {error}.",
            match side {
                Side::Source => "database",
                Side::Target => "copy",
            }
        ),
    }
}

/// The label of a format choice.
pub fn format_label(format: Option<&SnapshotFormat>) -> String {
    format.map_or_else(|| "Keep format".to_owned(), ToString::to_string)
}

/// The panel of database `id`.
pub fn panel(shell: &Shell, id: DatabaseId, cx: &mut Context<Shell>) -> AnyElement {
    let theme = cx.theme().clone();
    let Some(panel) = shell.operate.get(id) else {
        return div()
            .debug_selector(|| "backup-panel".into())
            .child(InlineProgress::new("backup-preparing", "Preparing…"))
            .into_any_element();
    };
    let plan = panel.plan(cx);
    let form = plan.form();
    let running = panel.running.as_ref();
    let busy = running.is_some();

    let forms = SegmentedControl::new("backup-form")
        .option(Segment::new(TargetForm::Directory.label()).icon(Icon::Folder))
        .option(Segment::new(TargetForm::Bundle.label()).icon(Icon::Database))
        .selected(TargetForm::ALL.iter().position(|f| *f == form).unwrap_or(0))
        .on_select(cx.listener(move |shell, at: &usize, _, cx| {
            if let Some(form) = TargetForm::ALL.get(*at) {
                set_form(shell, id, *form, cx);
            }
        }));
    let choices: Vec<Option<SnapshotFormat>> = FORMATS
        .into_iter()
        .filter(|f| f.as_ref().is_none_or(|f| offers(form, f)))
        .collect();
    let selected_format = choices.iter().position(|f| *f == panel.format).unwrap_or(0);
    let formats = choices
        .iter()
        .fold(SegmentedControl::new("backup-format"), |control, f| {
            control.option(Segment::new(format_label(f.as_ref())))
        })
        .selected(selected_format)
        .on_select(cx.listener(move |shell, at: &usize, _, cx| {
            if let Some(format) = choices.get(*at) {
                set_format(shell, id, format.clone(), cx);
            }
        }));

    let command = equivalent_command(&plan);
    let copy_text = command.clone();
    let command_row = div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(
            MONO.apply(div())
                .debug_selector(|| "backup-command".into())
                .flex_1()
                .min_w_0()
                .px(px(8.))
                .py(px(6.))
                .rounded(px(4.))
                .bg(theme.deep)
                .border_1()
                .border_color(theme.line)
                .child(command),
        )
        .child(
            div().debug_selector(|| "backup-copy-command".into()).child(
                Button::new(
                    "backup-copy-command",
                    if panel.copied { "Copied" } else { "Copy" },
                )
                .icon(if panel.copied {
                    Icon::Check
                } else {
                    Icon::Copy
                })
                .on_click(cx.listener(move |shell, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                    if let Some(panel) = shell.operate.get_mut(id) {
                        panel.copied = true;
                    }
                    cx.notify();
                })),
            ),
        );

    // Right after a copy to this path, it is taken by that copy: the result
    // below says so, and "nothing was written" would read wrongly.
    let just_made = matches!(
        &panel.outcome,
        Some((done, Ok(_))) if done.target == plan.target
    );
    let notice = panel.check.notice().filter(|_| !just_made).map(|words| {
        let exists = panel.check == TargetCheck::Exists;
        let mut row = SMALL
            .apply(div())
            .debug_selector(move || {
                if exists {
                    "backup-exists".into()
                } else {
                    "backup-target-notice".into()
                }
            })
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(8.))
            .child(
                div()
                    .text_color(theme.warn)
                    .child(icon(Icon::Warning).size(px(14.))),
            )
            .child(div().flex_1().min_w(px(200.)).child(words));
        if exists {
            row = row.child(
                div().debug_selector(|| "backup-next-free".into()).child(
                    Button::new("backup-next-free", "Use the next free name")
                        .disabled(busy)
                        .on_click(cx.listener(move |shell, _, _, cx| use_next_free(shell, id, cx))),
                ),
            );
        }
        row
    });

    let back_up = div().debug_selector(|| "backup-run".into()).child(
        Button::new("backup-run", "Back up")
            .kind(ButtonKind::Primary)
            .icon(Icon::Save)
            .disabled(busy || panel.check != TargetCheck::Free)
            .on_click(cx.listener(move |shell, _, _, cx| {
                start(shell, id, cx);
            })),
    );

    let status = match (running, &panel.outcome) {
        (Some(running), _) => Some(
            div()
                .debug_selector(|| "backup-running".into())
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(InlineProgress::new(
                    "backup-progress",
                    format!("Copying… {}", elapsed_words(running.started.elapsed())),
                ))
                .child(SMALL.apply(div()).text_color(theme.muted).child(NO_STOP))
                .into_any_element(),
        ),
        (None, Some((done, Ok(report)))) => Some(result_view(done, report, cx)),
        (None, Some((_, Err(err)))) => Some(
            SMALL
                .apply(div())
                .debug_selector(|| "backup-failed".into())
                .flex()
                .items_start()
                .gap(px(8.))
                .child(
                    div()
                        .text_color(theme.danger)
                        .child(icon(Icon::Error).size(px(14.))),
                )
                .child(div().flex_1().child(failure_words(err)))
                .into_any_element(),
        ),
        (None, None) => None,
    };

    let source = panel.source.to_string_lossy().into_owned();
    div()
        .debug_selector(|| "backup-panel".into())
        .flex()
        .flex_col()
        .gap(px(12.))
        .p(px(16.))
        .rounded(px(6.))
        .border_1()
        .border_color(theme.line)
        .bg(theme.raised)
        .child(SectionCaption::new("Back up and convert"))
        .child(SMALL.apply(div()).text_color(theme.muted).child(format!(
            "Copies {source} into a new store, as a directory or a .rl file, keeping \
                     its snapshot format or converting it. The database is only read, and \
                     an existing path is never overwritten."
        )))
        .child(
            div()
                .debug_selector(|| "backup-path".into())
                .child(panel.path.clone()),
        )
        .children(notice)
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(12.))
                .child(forms)
                .child(formats),
        )
        .when(panel.format == Some(SnapshotFormat::Markdown), |this| {
            this.child(
                SMALL
                    .apply(div())
                    .debug_selector(|| "backup-markdown-note".into())
                    .text_color(theme.muted)
                    .child("Markdown writes one file per node, so copying a large database can take a long time."),
            )
        })
        .child(command_row)
        .child(div().flex().items_center().gap(px(12.)).child(back_up))
        .children(status)
        .into_any_element()
}

/// A finished copy: the counts of both stores, and whether they match, with
/// an icon and a word.
fn result_view(done: &ClonePlan, report: &CloneReport, cx: &mut Context<Shell>) -> AnyElement {
    let theme = cx.theme().clone();
    let matches = report.matches();
    let (mark, colour, word) = if matches {
        (Icon::Check, theme.ok, "Counts match")
    } else {
        (Icon::Warning, theme.warn, "Counts differ")
    };
    let line = |label: &str, value: String| {
        div()
            .flex()
            .gap(px(8.))
            .child(
                div()
                    .w(px(72.))
                    .text_color(theme.muted)
                    .child(label.to_owned()),
            )
            .child(div().flex_1().min_w_0().child(value))
    };
    SMALL
        .apply(div())
        .debug_selector(move || {
            if matches {
                "backup-matched".into()
            } else {
                "backup-mismatch".into()
            }
        })
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().text_color(colour).child(icon(mark).size(px(14.))))
                .child(word)
                .child(
                    div()
                        .text_color(theme.muted)
                        .child(format!("copied in {}", elapsed_words(report.elapsed))),
                ),
        )
        .child(line("Copy", done.target.to_string_lossy().into_owned()))
        .child(line("Database", report.source.to_string()))
        .child(line("Copy has", report.target.to_string()))
        .into_any_element()
}
