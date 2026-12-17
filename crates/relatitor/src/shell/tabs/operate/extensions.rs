//! Installed Relate commands. Discovery and review are side-effect free with
//! respect to extension code. Only Confirm executes the selected program.
use crate::{
    shell::Shell,
    theme::ActiveTheme,
    typography::{MONO, SMALL},
    ui::{
        button::Button, progress::InlineProgress, section_caption::SectionCaption, switch::Switch,
        text_input::TextInput,
    },
};
use gpui::{AnyElement, App, AppContext as _, Context, Entity, div, prelude::*, px};
use relatitor_core::{
    cli::SystemCli,
    operate::{
        clone::{StoreCounts, elapsed_words},
        extensions::{self, Package, Review},
    },
    shell::{DatabaseId, DatabaseTab, Mode},
};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Instant,
};

pub(super) struct Panel {
    target: Entity<TextInput>,
    packages: Vec<Package>,
    form: Option<Form>,
    state: State,
    notice: Option<String>,
}
struct Form {
    package: Package,
    positional: Entity<TextInput>,
    flags: Vec<Entity<TextInput>>,
    raw: Entity<TextInput>,
    use_raw: bool,
}
enum State {
    Idle,
    Loading,
    Preparing,
    Review(Box<Review>),
    Running(Instant, Arc<Mutex<Progress>>),
    Done(PathBuf, StoreCounts),
}

impl Panel {
    pub(super) fn navigation_status(&self) -> Option<&'static str> {
        match self.state {
            State::Loading | State::Preparing | State::Running(..) => Some("Running"),
            State::Review(_) => Some("Review"),
            _ => None,
        }
    }
}

#[derive(Default)]
struct Progress {
    bytes: u64,
    last: Option<String>,
}
fn field(value: &str, placeholder: &str, cx: &mut Context<Shell>) -> Entity<TextInput> {
    let hint = placeholder.to_owned();
    cx.new(|cx| {
        TextInput::new(cx)
            .mono(true)
            .text_value(value)
            .placeholder(hint)
    })
}
impl Form {
    fn new(package: Package, cx: &mut Context<Shell>) -> Self {
        let m = package.manifest();
        let mut flags = Vec::new();
        for f in &m.flags {
            let hint = match &f.default {
                Some(v) => format!("{} · default {v}", f.kind),
                None => f.kind.clone(),
            };
            flags.push(field("", &hint, cx));
        }
        Self {
            positional: field("", "Source", cx),
            flags,
            raw: field("[]", "JSON array of strings", cx),
            use_raw: m.flags.is_empty() && m.positional.is_none(),
            package,
        }
    }
    fn arguments(&self, cx: &App) -> Result<Vec<String>, String> {
        if self.use_raw {
            return extensions::raw(self.raw.read(cx).text());
        }
        let flags = self
            .flags
            .iter()
            .map(|f| f.read(cx).text().to_owned())
            .collect::<Vec<_>>();
        self.package
            .arguments(self.positional.read(cx).text(), &flags)
    }
}
pub(super) fn ensure(s: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    if s.operate.extensions.contains_key(&id) {
        return;
    }
    let Some(db) = s.workspace().get(id) else {
        return;
    };
    let target = db.database().path().with_file_name("extension.rl");
    s.operate.extensions.insert(
        id,
        Panel {
            state: State::Idle,
            packages: vec![],
            target: field(&target.to_string_lossy(), "New .rl file", cx),
            form: None,
            notice: None,
        },
    );
}
impl Shell {
    pub(crate) fn show_extensions(&mut self, cx: &mut Context<Shell>) {
        let Some(id) = self.workspace().active_id() else {
            return;
        };
        self.select_tab(DatabaseTab::Operate, cx);
        if self.route().mode() == Mode::Remote {
            return;
        }
        ensure(self, id, cx);
        self.operate.jump(id, super::Section::Extensions, cx);
        if self
            .operate
            .extensions
            .get(&id)
            .is_some_and(|p| p.packages.is_empty())
        {
            list(self, id, cx)
        }
        cx.notify();
    }
}
fn list(s: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(p) = s
        .operate
        .extensions
        .get_mut(&id)
        .filter(|p| matches!(p.state, State::Idle))
    else {
        return;
    };
    p.state = State::Loading;
    p.notice = None;
    let read = cx.background_spawn(async move { extensions::installed(&SystemCli::find()) });
    cx.spawn(async move |this, cx| {
        let result = read.await;
        this.update(cx, |s, cx| {
            if let Some(p) = s.operate.extensions.get_mut(&id) {
                p.state = State::Idle;
                p.form = None;
                p.packages.clear();
                match result {
                    Ok(list) if list.is_empty() => {
                        p.notice = Some("No installed command packages found.".into())
                    }
                    Ok(list) => p.packages = list,
                    Err(e) => p.notice = Some(e),
                }
                cx.notify();
            }
        })
        .ok();
    })
    .detach();
    cx.notify();
}
fn choose(s: &mut Shell, id: DatabaseId, i: usize, cx: &mut Context<Shell>) {
    if let Some(p) = s.operate.extensions.get_mut(&id)
        && matches!(p.state, State::Idle)
        && let Some(pkg) = p.packages.get(i)
    {
        p.form = Some(Form::new(pkg.clone(), cx));
        p.notice = None;
        cx.notify();
    }
}
fn review(s: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(p) = s
        .operate
        .extensions
        .get_mut(&id)
        .filter(|p| matches!(p.state, State::Idle))
    else {
        return;
    };
    let Some(form) = &p.form else { return };
    let args = match form.arguments(cx) {
        Ok(a) => a,
        Err(reason) => {
            p.notice = Some(reason);
            cx.notify();
            return;
        }
    };
    let path = PathBuf::from(p.target.read(cx).text().trim());
    let package = form.package.clone();
    p.state = State::Preparing;
    p.notice = None;
    let read = cx.background_spawn(async move { package.review(&SystemCli::find(), &path, args) });
    cx.spawn(async move |this, cx| {
        let result = read.await;
        this.update(cx, |s, cx| {
            if let Some(p) = s.operate.extensions.get_mut(&id) {
                match result {
                    Ok(plan) => p.state = State::Review(Box::new(plan)),
                    Err(reason) => {
                        p.notice = Some(reason);
                        p.state = State::Idle
                    }
                }
                cx.notify();
            }
        })
        .ok();
    })
    .detach();
    cx.notify();
}
fn run(s: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(p) = s
        .operate
        .extensions
        .get_mut(&id)
        .filter(|p| matches!(p.state, State::Review(_)))
    else {
        return;
    };
    let latest = Arc::new(Mutex::new(Progress::default()));
    let State::Review(plan) =
        std::mem::replace(&mut p.state, State::Running(Instant::now(), latest.clone()))
    else {
        unreachable!()
    };
    let path = plan.target().to_owned();
    let execution = cx.background_spawn(async move {
        plan.confirm(&SystemCli::find(), move |bytes, event| {
            if let Ok(mut progress) = latest.lock() {
                progress.bytes = bytes;
                if event.is_some() {
                    progress.last = event;
                }
            }
        })
    });
    cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor().timer(super::backup::TICK).await;
            if this
                .update(cx, |s, cx| {
                    let running = s
                        .operate
                        .extensions
                        .get(&id)
                        .is_some_and(|p| matches!(p.state, State::Running(..)));
                    if running {
                        cx.notify();
                    }
                    running
                })
                .ok()
                != Some(true)
            {
                break;
            }
        }
    })
    .detach();
    cx.spawn(async move |this, cx| {
        let result = execution.await;
        this.update(cx, |s, cx| {
            if let Some(p) = s.operate.extensions.get_mut(&id) {
                match result {
                    Ok(counts) => p.state = State::Done(path, counts),
                    Err(reason) => {
                        p.notice = Some(reason);
                        p.state = State::Idle
                    }
                }
                cx.notify();
            }
        })
        .ok();
    })
    .detach();
    cx.notify();
}
fn row() -> gpui::Div {
    div().flex().items_center().flex_wrap().gap(px(8.))
}
fn inputs(p: &Panel, id: DatabaseId, cx: &mut Context<Shell>) -> gpui::Div {
    let refresh = Button::new("ext-reload", "List installed extensions")
        .on_click(cx.listener(move |s, _, _, cx| list(s, id, cx)));
    let mut content = div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(row().child(refresh).child("relate extension list"));
    for (i, package) in p.packages.iter().enumerate() {
        let m = package.manifest();
        let button = Button::new(("ext-pkg", i), format!("{} · {}", m.name, m.version))
            .on_click(cx.listener(move |s, _, _, cx| choose(s, id, i, cx)));
        content = content.child(
            row().child(button).child(
                m.description
                    .clone()
                    .unwrap_or_else(|| "No description supplied.".into()),
            ),
        );
    }
    let Some(form) = &p.form else { return content };
    let manifest = form.package.manifest();
    let mode = Switch::new("ext-raw", form.use_raw)
        .label("Raw arguments")
        .on_change(cx.listener(move |s, value: &bool, _, cx| {
            if let Some(form) = s
                .operate
                .extensions
                .get_mut(&id)
                .and_then(|p| p.form.as_mut())
            {
                form.use_raw = *value;
                cx.notify();
            }
        }));
    content=content.child(row().child(format!("relate run {}",manifest.name)).child(mode))
    .child("Only run packages you trust. Arguments are visible in the command. Do not enter secrets.");
    if form.use_raw {
        content = content
            .child("One JSON string per argument, for example [\"/path with spaces\", \"--all\"].")
            .child(form.raw.clone());
    } else {
        if let Some(pos) = &manifest.positional {
            content = content.child(
                row()
                    .child(pos.name.clone())
                    .child(div().flex_1().child(form.positional.clone())),
            );
        }
        for (flag, input) in manifest.flags.iter().zip(&form.flags) {
            let tip = flag.description.clone().or_else(|| {
                (flag.kind == "repeatable").then(|| "Use a JSON array of strings.".into())
            });
            let label = format!("--{}", flag.name);
            content = content
                .child(
                    row()
                        .child(label)
                        .child(div().flex_1().child(input.clone())),
                )
                .children(tip.map(|t| div().child(t)));
        }
    }
    let check = Button::new("ext-check", "Review command")
        .on_click(cx.listener(move |s, _, _, cx| review(s, id, cx)));
    content
        .child("New database path")
        .child(p.target.clone())
        .child(row().child(div().debug_selector(|| "ext-check".into()).child(check)))
}
pub(super) fn panel(s: &Shell, id: DatabaseId, cx: &mut Context<Shell>) -> AnyElement {
    let theme = cx.theme().clone();
    let mut body = SMALL
        .apply(div())
        .flex()
        .flex_col()
        .gap(px(10.))
        .p(px(16.))
        .rounded(px(6.))
        .border_1()
        .border_color(theme.line)
        .bg(theme.raised)
        .debug_selector(|| "extensions-panel".into())
        .child(SectionCaption::new("Extensions"));
    let Some(p) = s.operate.extensions.get(&id) else {
        return body.into_any_element();
    };
    let back = Button::new("ext-edit", "Back").on_click(cx.listener(move |s, _, _, cx| {
        if let Some(p) = s.operate.extensions.get_mut(&id)
            && matches!(p.state, State::Review(_) | State::Done(..))
        {
            p.state = State::Idle;
            cx.notify();
        }
    }));
    body = match &p.state {
        State::Idle => body.child(inputs(p, id, cx)),
        State::Loading => body.child(InlineProgress::new(
            "ext-load",
            "Reading installed manifests…",
        )),
        State::Preparing => {
            body.child(InlineProgress::new("ext-prepare", "Preparing the command…"))
        }
        State::Review(plan) => {
            let confirm = Button::new("ext-run", "Run extension")
                .on_click(cx.listener(move |s, _, _, cx| run(s, id, cx)));
            let message = format!(
                "Run locally and verify the output before creating {}",
                plan.target().display()
            );
            body.child(message)
                .child(MONO.apply(div()).child(plan.command()))
                .child(
                    row()
                        .child(div().debug_selector(|| "ext-confirm".into()).child(confirm))
                        .child(back),
                )
        }
        State::Running(since, progress) => {
            let progress = progress.lock().unwrap_or_else(|e| e.into_inner());
            let text = format!(
                "Running… {} · {} output bytes",
                elapsed_words(since.elapsed()),
                progress.bytes
            );
            body.child(InlineProgress::new("ext-progress", text))
                .children(
                    progress
                        .last
                        .clone()
                        .map(|json| MONO.apply(div()).child(json)),
                )
        }
        State::Done(path, counts) => {
            let target = path.clone();
            let open = Button::new("ext-open", "Open database").on_click(cx.listener(
                move |s, _, _, cx| {
                    s.open_paths(vec![target.clone()], cx);
                },
            ));
            body.child(format!("Verified {} · {counts}", path.display()))
                .child(row().child(open).child(back))
        }
    };
    body.children(p.notice.clone().map(|text| div().child(text)))
        .into_any_element()
}

#[cfg(test)]
pub(super) fn finished(s: &Shell, id: DatabaseId) -> bool {
    matches!(
        s.operate.extensions[&id].state,
        State::Idle | State::Review(_)
    )
}
#[cfg(test)]
pub(super) fn choose_for_test(s: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) -> bool {
    let Some(index) = s.operate.extensions[&id]
        .packages
        .iter()
        .position(|pkg| pkg.manifest().name == "fs-to-graph")
    else {
        return false;
    };
    choose(s, id, index, cx);
    // Even a programmatic Run before review cannot start a child.
    run(s, id, cx);
    assert!(matches!(s.operate.extensions[&id].state, State::Idle));
    review(s, id, cx);
    true
}
