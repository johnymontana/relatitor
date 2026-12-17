//! Explicit Neo4j sync (#86). The remote action is only available inside
//! its frozen review. Returning to the form drops the reviewed snapshot.
use crate::{
    services::AppSecrets,
    shell::Shell,
    theme::ActiveTheme,
    typography::{MONO, SMALL},
    ui::{
        button::Button, progress::InlineProgress, section_caption::SectionCaption, switch::Switch,
        text_input::TextInput,
    },
};
use gpui::{AnyElement, AppContext as _, Context, Entity, PathPromptOptions, div, prelude::*, px};
use relatitor_core::{
    cli::SystemCli,
    operate::sync::{Connection, Login, Pull, PullPlan, PushPlan, PushReport},
    settings::{SecretKey, SecretValue},
    shell::{DatabaseId, DatabaseTab, Mode},
};
use std::{collections::HashMap, path::PathBuf};

#[derive(Default)]
pub(super) struct Tabs {
    pub(super) panels: HashMap<DatabaseId, Panel>,
    profiles: Vec<Connection>,
    memory: HashMap<SecretKey, Login>,
}
pub(super) struct Panel {
    source: PathBuf,
    name: Entity<TextInput>,
    user: Entity<TextInput>,
    uri: Entity<TextInput>,
    password: Entity<TextInput>,
    database: Entity<TextInput>,
    labels: Entity<TextInput>,
    limit: Entity<TextInput>,
    destination: Entity<TextInput>,
    plain: bool,
    save: bool,
    current: Option<Login>,
    notice: Option<String>,
    state: State,
}
enum State {
    Form,
    Busy(String),
    Pull(Box<PullPlan>),
    Push(Box<PushPlan>),
    Pulled(PathBuf, String),
    Pushed(PushReport),
    Removing(Connection),
}

impl Panel {
    pub(super) fn navigation_status(&self) -> Option<&'static str> {
        match self.state {
            State::Busy(_) => Some("Running"),
            State::Push(_) | State::Pull(_) | State::Removing(_) => Some("Review"),
            _ => None,
        }
    }
}

fn field(value: &str, placeholder: &str, cx: &mut Context<Shell>) -> Entity<TextInput> {
    let hint = placeholder.to_owned();
    cx.new(|cx| TextInput::new(cx).text_value(value).placeholder(hint))
}
fn password(cx: &mut Context<Shell>) -> Entity<TextInput> {
    cx.new(|cx| TextInput::new(cx).api_key().placeholder("Password"))
}
pub(super) fn ensure(s: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    if s.operate.sync.panels.contains_key(&id) {
        return;
    }
    let Some(db) = s.workspace().get(id) else {
        return;
    };
    let source = db.database().path().to_owned();
    let target = source.with_file_name("pulled.rl");
    if let Some(store) = &s.persist.store {
        s.operate.sync.profiles = store.load_app().connections;
    }
    s.operate.sync.panels.insert(
        id,
        Panel {
            source,
            name: field("Neo4j", "Display name", cx),
            user: field("neo4j", "User", cx),
            uri: field("", "https://host:7473 or neo4j+s://…", cx),
            password: password(cx),
            database: field("", "Database (optional)", cx),
            labels: field("", "Starting labels, comma separated (optional)", cx),
            limit: field("", "Row limit (optional)", cx),
            destination: field(&target.to_string_lossy(), "New .rl file", cx),
            plain: false,
            save: false,
            current: None,
            notice: None,
            state: State::Form,
        },
    );
}
impl Shell {
    pub(crate) fn show_sync(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.workspace().active_id() else {
            return;
        };
        self.select_tab(DatabaseTab::Operate, cx);
        if self.route().mode() == Mode::Remote {
            return;
        }
        ensure(self, id, cx);
        self.operate.jump(id, super::Section::Sync, cx);
        cx.notify();
    }
}
fn summary(c: &Connection) -> String {
    format!(
        "{} · {} at {} · {}",
        c.name(),
        c.username(),
        c.uri(),
        c.database().unwrap_or("default database")
    )
}
enum Change {
    Selected(Login),
    Saved(Login),
    Deleted(SecretKey),
    Downloaded(Login),
    View(State),
}
type Result<T> = std::result::Result<T, String>;
fn task(
    s: &mut Shell,
    id: DatabaseId,
    status: &str,
    cx: &mut Context<Shell>,
    work: impl FnOnce() -> Result<Change> + Send + 'static,
) {
    let Some(p) = s.operate.sync.panels.get_mut(&id) else {
        return;
    };
    if matches!(p.state, State::Busy(_)) {
        return;
    }
    p.state = State::Busy(status.into());
    p.notice = None;
    let job = cx.background_spawn(async move { work() });
    cx.spawn(async move |this, cx| {
        let result = job.await;
        this.update(cx, |s, cx| finish(s, id, result, cx)).ok();
    })
    .detach();
    cx.notify();
}
fn finish(s: &mut Shell, id: DatabaseId, result: Result<Change>, cx: &mut Context<Shell>) {
    let tabs = &mut s.operate.sync;
    if let Ok(Change::Deleted(key)) = &result {
        tabs.memory.remove(key);
        tabs.profiles.retain(|c| c.key() != *key);
        for panel in tabs.panels.values_mut() {
            if panel
                .current
                .as_ref()
                .is_some_and(|l| l.connection().key() == *key)
            {
                panel.current = None;
                if !matches!(panel.state, State::Busy(_)) {
                    panel.state = State::Form
                }
            }
        }
    }
    if let Ok(Change::Saved(login)) = &result {
        let c = login.connection();
        if !c.saved() {
            tabs.memory.insert(c.key(), login.clone());
        }
        if !tabs.profiles.contains(c) {
            tabs.profiles.push(c.clone());
        }
    }
    let Some(p) = tabs.panels.get_mut(&id) else {
        return;
    };
    p.state = State::Form;
    match result {
        Ok(Change::Deleted(_)) => p.notice = Some("Connection removed.".into()),
        Ok(Change::Saved(login) | Change::Selected(login)) => p.current = Some(login),
        Ok(Change::Downloaded(login)) => {
            p.current = Some(login);
            p.notice=Some("The original download still contains the password in plain text. Keep it secure or delete it.".into());
        }
        Ok(Change::View(State::Pull(_) | State::Push(_))) if p.current.is_none() => {
            p.notice = Some("This connection was removed. Choose another connection.".into());
        }
        Ok(Change::View(state)) => p.state = state,
        Err(reason) => p.notice = Some(reason),
    }
    cx.notify();
}
fn choose_download(_s: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let chosen = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some("Read Aura credentials".into()),
    });
    cx.spawn(async move |this, cx| {
        let Ok(Ok(Some(paths))) = chosen.await else {
            return;
        };
        let Some(path) = paths.into_iter().next() else {
            return;
        };
        this.update(cx, |s, cx| {
            if s.operate
                .sync
                .panels
                .get(&id)
                .is_some_and(|p| matches!(p.state, State::Form))
            {
                task(s, id, "Reading the Aura download…", cx, move || {
                    Login::from_download(&path).map(Change::Downloaded)
                });
            }
        })
        .ok();
    })
    .detach();
}
fn use_profile(s: &mut Shell, id: DatabaseId, connection: Connection, cx: &mut Context<Shell>) {
    let keys = cx.try_global::<AppSecrets>().map(|g| g.secrets.clone());
    let Some(p) = s.operate.sync.panels.get_mut(&id) else {
        return;
    };
    let entered = SecretValue::new(p.password.read(cx).text());
    p.password = password(cx);
    let session = s.operate.sync.memory.get(&connection.key()).cloned();
    task(s, id, "Opening the connection profile…", cx, move || {
        if !entered.expose().is_empty() {
            return connection.credentials(entered).map(Change::Selected);
        }
        if let Some(login) = session {
            return Ok(Change::Selected(login));
        }
        if !connection.saved() {
            return Err("Enter the password, then choose this profile again.".into());
        }
        let password = connection.password(
            keys.as_deref()
                .ok_or("The keychain is unavailable. Enter the password again.")?,
        )?;
        connection.credentials(password).map(Change::Selected)
    });
}
fn new_login(s: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(p) = s.operate.sync.panels.get_mut(&id) else {
        return;
    };
    let login = Login::new(
        p.name.read(cx).text(),
        p.uri.read(cx).text(),
        p.user.read(cx).text(),
        p.database.read(cx).text(),
        p.plain,
        SecretValue::new(p.password.read(cx).text()),
    );
    p.password = password(cx);
    match login {
        Ok(login) => {
            let c = login.connection();
            p.uri = field(c.uri(), "Endpoint", cx);
            p.user = field(c.username(), "User", cx);
            p.current = Some(login);
            p.notice = None;
        }
        Err(reason) => {
            p.notice = Some(reason);
        }
    }
    cx.notify();
}
fn profile(s: &mut Shell, id: DatabaseId, delete: bool, cx: &mut Context<Shell>) {
    let keys = cx.try_global::<AppSecrets>().map(|g| g.secrets.clone());
    let store = s.persist.store.clone();
    let Some(panel) = s.operate.sync.panels.get(&id) else {
        return;
    };
    let removal = match &panel.state {
        State::Removing(c) if delete => Some(c.clone()),
        State::Form if !delete => None,
        _ => return,
    };
    let login = panel.current.clone();
    let save = panel.save;
    task(s, id, "Updating the profile…", cx, move || {
        let store = store.ok_or("The settings store is unavailable.")?;
        let keys = || keys.as_deref().ok_or("The keychain is unavailable.");
        let change = if let Some(c) = removal {
            if c.saved() {
                c.forget(keys()?)?
            }
            store.update_app(|app| app.connections.retain(|e| e.key() != c.key()));
            Change::Deleted(c.key())
        } else {
            let mut login = login.ok_or("Choose a connection first.")?;
            if save {
                login.save(keys()?)?
            }
            store.update_app(|app| {
                app.connections
                    .retain(|c| c.key() != login.connection().key());
                app.connections.push(login.connection().clone());
            });
            Change::Saved(login)
        };
        if store.flush().is_err() {
            if let Change::Saved(l) = &change
                && l.connection().saved()
            {
                let _ = l.connection().forget(keys()?);
            }
            return Err("Could not write the connection to settings.".into());
        }
        Ok(change)
    });
}
fn prepare(s: &mut Shell, id: DatabaseId, push: bool, cx: &mut Context<Shell>) {
    let Some(p) = s
        .operate
        .sync
        .panels
        .get_mut(&id)
        .filter(|p| matches!(p.state, State::Form))
    else {
        return;
    };
    let Some(login) = p.current.clone() else {
        return;
    };
    if push {
        let path = p.source.clone();
        task(
            s,
            id,
            "Copying the current store and running relate push --dry-run --json…",
            cx,
            move || {
                let plan = PushPlan::review(&path, login, &SystemCli::find())?;
                Ok(Change::View(State::Push(Box::new(plan))))
            },
        )
    } else {
        let raw = p.limit.read(cx).text().trim();
        let limit = if raw.is_empty() {
            None
        } else if let Ok(n) = raw.parse::<u32>() {
            Some(n)
        } else {
            p.notice = Some("Choose a positive row limit.".into());
            cx.notify();
            return;
        };
        let pull = Pull {
            target: PathBuf::from(p.destination.read(cx).text().trim()),
            limit,
            labels: p
                .labels
                .read(cx)
                .text()
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect(),
        };
        task(s, id, "Preparing the local destination…", cx, move || {
            let plan = pull.prepare(login, &SystemCli::find())?;
            Ok(Change::View(State::Pull(Box::new(plan))))
        })
    }
}
fn confirm(s: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(p) = s
        .operate
        .sync
        .panels
        .get_mut(&id)
        .filter(|p| matches!(p.state, State::Push(_) | State::Pull(_)))
    else {
        return;
    };
    let review = std::mem::replace(&mut p.state, State::Form);
    let title = if matches!(review, State::Push(_)) {
        "Pushing to the remote database…"
    } else {
        "Pulling into a new local file…"
    };
    task(s, id, title, cx, move || {
        let cli = SystemCli::find();
        let state = match review {
            State::Pull(plan) => {
                let target = plan.target().to_owned();
                State::Pulled(target, plan.confirm(&cli)?.to_string())
            }
            State::Push(plan) => State::Pushed(plan.confirm(&cli)?),
            _ => return Err("Prepare a plan before confirming.".into()),
        };
        Ok(Change::View(state))
    });
}

fn row() -> gpui::Div {
    div().flex().items_center().flex_wrap().gap(px(8.))
}
fn summary_rows(report: &PushReport) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(format!(
            "{} statements sent · {} rows sent",
            report.statements_sent, report.rows_sent
        ))
        .children(report.entities.iter().map(|e| {
            let key = if !e.merge_key.is_empty() {
                format!("Merge on {}", e.merge_key.join(", "))
            } else if e.skipped.unkeyed > 0 || e.kind == "node" {
                "No merge key".into()
            } else {
                "Match endpoints and type".into()
            };
            div()
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(format!(
                    "{} · {} rows · {key} · {} skipped without keys · {} batches",
                    e.entity, e.total, e.skipped.unkeyed, e.batches
                ))
                .when(!e.statement.is_empty(), |d| {
                    d.child(MONO.apply(div()).child(e.statement.clone()))
                })
        }))
}

fn form(s: &Shell, id: DatabaseId, p: &Panel, cx: &mut Context<Shell>) -> gpui::Div {
    let mut body = div().flex().flex_col().gap(px(8.));
    if let Some(login) = &p.current {
        let connection = login.connection();
        body = body.child(summary(connection)).child(row().child(
            Button::new("sync-change", "Change connection").on_click(cx.listener(
                move |s, _, _, cx| {
                    if let Some(p) = s.operate.sync.panels.get_mut(&id) {
                        p.current = None;
                        p.notice = None;
                        cx.notify();
                    }
                },
            )),
        ));
        if !s.operate.sync.profiles.contains(connection) {
            body = body.child(
                row()
                    .child(
                        Switch::new("sync-secret", p.save)
                            .label("Save password in keychain")
                            .on_change(cx.listener(move |s, on: &bool, _, cx| {
                                if let Some(p) = s.operate.sync.panels.get_mut(&id) {
                                    p.save = *on;
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        Button::new("sync-save", "Save connection")
                            .on_click(cx.listener(move |s, _, _, cx| profile(s, id, false, cx))),
                    ),
            );
        }
        if connection.plain() {
            body = body.child("Warning · This connection sends the password without encryption.")
        }
        let pull = Button::new("sync-pull", "Review pull")
            .on_click(cx.listener(move |s, _, _, cx| prepare(s, id, false, cx)));
        let push = Button::new("sync-review", "Preview push")
            .on_click(cx.listener(move |s, _, _, cx| prepare(s, id, true, cx)));
        let scope = "Copy matching nodes, their outgoing relationships and endpoints. An empty label list includes every starting label.";
        let preview = "Preview a private copy of the committed graph. The dry run stays local. Labels without merge keys are skipped.";
        return body
            .child(SectionCaption::new("Pull into a new database"))
            .child(scope)
            .child(p.labels.clone())
            .child(p.limit.clone())
            .child(p.destination.clone())
            .child(row().child(pull))
            .child(SectionCaption::new("Push this database"))
            .child(preview)
            .child(row().child(div().debug_selector(|| "sync-preview".into()).child(push)));
    }
    for (i, c) in s.operate.sync.profiles.iter().enumerate() {
        let use_connection = c.clone();
        let removal = c.clone();
        body = body.child(
            row()
                .child(div().min_w(px(150.)).flex_1().child(summary(c)))
                .child(Button::new(("sync-use", i), "Use").on_click(
                    cx.listener(move |s, _, _, cx| use_profile(s, id, use_connection.clone(), cx)),
                ))
                .child(
                    Button::new(("sync-forget", i), "Delete…").on_click(cx.listener(
                        move |s, _, _, cx| {
                            if let Some(p) = s.operate.sync.panels.get_mut(&id) {
                                p.state = State::Removing(removal.clone());
                                cx.notify();
                            }
                        },
                    )),
                ),
        );
    }
    body=body.child("Connect over the HTTP Query API. Passwords stay in this session unless you save them in the keychain.");
    let plain = Switch::new("sync-plain", p.plain)
        .label("Allow unencrypted HTTP beyond loopback")
        .on_change(cx.listener(move |s, on: &bool, _, cx| {
            if let Some(p) = s.operate.sync.panels.get_mut(&id) {
                p.plain = *on;
                cx.notify();
            }
        }));
    let user = row()
        .child("User")
        .child(div().flex_1().child(p.user.clone()))
        .child(div().flex_1().child(p.database.clone()));
    body = body
        .child(
            row()
                .child("Name")
                .child(div().flex_1().child(p.name.clone())),
        )
        .child(
            row()
                .child("URI")
                .child(div().flex_1().child(p.uri.clone())),
        )
        .child(user)
        .child(p.password.clone())
        .child(plain);
    if p.plain {
        body =
            body.child("Warning · HTTP sends your password unencrypted. Use HTTPS when possible.")
    }
    body.child(
        row()
            .child(
                div().debug_selector(|| "sync-use-new".into()).child(
                    Button::new("sync-enter", "Use connection")
                        .on_click(cx.listener(move |s, _, _, cx| new_login(s, id, cx))),
                ),
            )
            .child(
                Button::new("sync-download", "Read Aura credentials…")
                    .on_click(cx.listener(move |s, _, _, cx| choose_download(s, id, cx))),
            ),
    )
}
pub(super) fn panel(s: &Shell, id: DatabaseId, cx: &mut Context<Shell>) -> AnyElement {
    let theme = cx.theme().clone();
    let mut body = SMALL
        .apply(div())
        .flex()
        .flex_col()
        .gap(px(12.))
        .p(px(16.))
        .rounded(px(6.))
        .border_1()
        .border_color(theme.line)
        .bg(theme.raised)
        .debug_selector(|| "sync-panel".into())
        .child(SectionCaption::new("Sync with Neo4j or Aura"));
    let Some(p) = s.operate.sync.panels.get(&id) else {
        return body.into_any_element();
    };
    let back = Button::new("sync-back", "Back").on_click(cx.listener(move |s, _, _, cx| {
        if let Some(p) = s.operate.sync.panels.get_mut(&id)
            && !matches!(p.state, State::Busy(_))
        {
            p.state = State::Form;
            p.notice = None;
            cx.notify();
        }
    }));
    let commit = |title: &'static str, cx: &mut Context<Shell>| {
        div().debug_selector(|| "sync-confirm".into()).child(
            Button::new("sync-go", title)
                .on_click(cx.listener(move |s, _, _, cx| confirm(s, id, cx))),
        )
    };
    body = match &p.state {
        State::Form => body.child(form(s, id, p, cx)),
        State::Busy(text) => body.child(InlineProgress::new("sync-progress", text.clone())),
        State::Removing(c) => {
            let delete = Button::new("sync-delete", "Delete connection")
                .on_click(cx.listener(move |s, _, _, cx| profile(s, id, true, cx)));
            body.child(format!("Delete {} and any saved password?", summary(c)))
                .child(row().child(delete).child(back))
        }
        State::Pull(plan) => {
            let target = plan.target().display();
            let description =
                format!("Read into a temporary file, verify the counts, then publish as {target}");
            body.child(summary(plan.connection()))
                .child(description)
                .child(MONO.apply(div()).child(plan.command()))
                .child(row().child(commit("Pull to new file", cx)).child(back))
        }
        State::Push(plan) => {
            let warning = "Warning · Confirmation writes to this remote database. A failed push may leave some batches committed.";
            body.child(summary(plan.connection()))
                .child(
                    MONO.apply(div())
                        .child(format!("{} --dry-run", plan.command())),
                )
                .child(summary_rows(plan.preview()))
                .child(div().text_color(theme.warn).child(warning))
                .child(MONO.apply(div()).child(plan.command()))
                .child(row().child(commit("Confirm remote push", cx)).child(back))
        }
        State::Pulled(path, counts) => {
            let path = path.clone();
            let message = format!("Pulled and verified · {counts} · {}", path.display());
            let open = Button::new("sync-open", "Open database").on_click(cx.listener(
                move |s, _, _, cx| {
                    s.open_paths(vec![path.clone()], cx);
                },
            ));
            body.child(message).child(row().child(open).child(back))
        }
        State::Pushed(report) => body
            .child("Push complete")
            .child(summary_rows(report))
            .child(row().child(back)),
    };
    body.children(p.notice.clone().map(|reason| div().child(reason)))
        .into_any_element()
}

#[cfg(test)]
pub(super) fn preview_for_test(s: &mut Shell, id: DatabaseId, live: bool, cx: &mut Context<Shell>) {
    let panel = s.operate.sync.panels.get_mut(&id).unwrap();
    panel.uri = field("http://127.0.0.1:1", "", cx);
    panel
        .password
        .update(cx, |t, cx| t.set_text("only-a-test", cx));
    new_login(s, id, cx);
    confirm(s, id, cx);
    let panel = &s.operate.sync.panels[&id];
    assert!(panel.password.read(cx).text().is_empty());
    assert!(panel.current.is_some() && matches!(panel.state, State::Form));
    if live {
        prepare(s, id, true, cx);
    }
}
#[cfg(test)]
pub(super) fn preview_ready(s: &Shell, id: DatabaseId) -> bool {
    let p = &s.operate.sync.panels[&id];
    assert_eq!(p.notice, None);
    matches!(&p.state,State::Push(plan) if plan.preview().statements_sent==0)
}
