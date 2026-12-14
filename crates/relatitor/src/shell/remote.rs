//! A deliberately explicit connection for a locked store (#78). The
//! database id anchors the offer. A different or closed store can never
//! receive the resulting session, even if the keychain was slow.

use std::num::NonZeroU16;
use std::path::Path;
use std::sync::Arc;

use super::{
    Shell,
    registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError},
};
use crate::{
    services::AppSecrets,
    theme::ActiveTheme,
    typography::{HEADING, SMALL},
    ui::{
        button::{Button, ButtonKind},
        text_input::TextInput,
    },
};
use gpui::{AnyElement, Context, Div, Entity, actions, div, prelude::*, px};
use relatitor_core::{
    engine::remote::RemoteEngine,
    session::{Session, SessionError},
    settings::{SecretKey, SecretValue, Secrets},
    shell::{DatabaseId, DatabaseRef, DatabaseTab, OpenState, Route, Scope},
};

actions!(database, [ConnectServed]);

pub fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    r.register(ActionEntry::new::<ConnectServed>(
        "database.connect_served",
        "Connect through the served endpoint",
        ActionScope::Locked,
        MapsTo::Relate("POST /db/neo4j/query/v2/tx"),
    ))
}

pub(super) fn locked(route: &Route) -> Option<DatabaseId> {
    let db = route.workspace().active()?;
    (route.scope() == Scope::Database
        && matches!(db.state(), OpenState::Failed(SessionError::Locked { .. })))
    .then_some(db.id())
}

pub(super) fn offer(cx: &mut Context<Shell>) -> Div {
    div().debug_selector(|| "connect-served".into()).child(
        Button::new("connect-served", "Connect through the served endpoint")
            .on_click(cx.listener(|s, _, _, cx| s.show_remote(cx))),
    )
}

pub(super) struct Form {
    pub id: DatabaseId,
    pub port: Entity<TextInput>,
    pub credential: Entity<TextInput>,
    error: Option<String>,
    busy: bool,
}

impl Form {
    pub fn render(&self, cx: &mut Context<Shell>) -> AnyElement {
        let theme = cx.theme().clone();
        let busy = self.busy;
        let connect = Button::new(
            "remote-connect",
            if busy {
                "Working…"
            } else {
                "Connect read-only"
            },
        )
        .kind(ButtonKind::Primary)
        .disabled(busy)
        .on_click(cx.listener(|s, _, _, cx| s.connect_remote(Choice::Entered, cx)));
        let actions = div()
            .flex()
            .gap(px(6.))
            .flex_wrap()
            .child(
                div()
                    .debug_selector(|| "remote-connect".into())
                    .child(connect),
            )
            .child(
                Button::new("remote-saved", "Use saved credential")
                    .disabled(busy)
                    .on_click(cx.listener(|s, _, _, cx| s.connect_remote(Choice::Saved, cx))),
            )
            .child(
                Button::new("remote-forget", "Forget saved")
                    .disabled(busy)
                    .on_click(cx.listener(|s, _, _, cx| s.connect_remote(Choice::Forget, cx))),
            )
            .child(
                Button::new("remote-back", "Back").on_click(cx.listener(|s, _, _, cx| {
                    s.remote = None;
                    cx.notify();
                })),
            );
        let where_to = "Enter the HTTP port of the Relate server for this database. Check the port before connecting. The server cannot confirm its local file path.";
        let storage = "A new credential is saved in the system keychain for this port after connecting. Leave it blank for a server without authentication.";
        div()
            .debug_selector(|| "remote-form".into())
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(16.))
            .max_w(px(500.))
            .child(HEADING.text("Connect through the served endpoint"))
            .when(!busy, |d| {
                d.child(where_to)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child("http://127.0.0.1:")
                            .child(div().flex_1().child(self.port.clone())),
                    )
                    .child(self.credential.clone())
                    .child(SMALL.apply(div()).text_color(theme.muted).child(storage))
            })
            .when(busy, |d| {
                d.child("Checking the selected endpoint and credential…")
            })
            .when_some(self.error.as_ref(), |d, text| {
                d.child(
                    div()
                        .debug_selector(|| "remote-error".into())
                        .text_color(theme.warn)
                        .child(text.clone()),
                )
            })
            .child(actions)
            .into_any_element()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice {
    Entered,
    Saved,
    Forget,
}

fn connect(
    port: NonZeroU16,
    choice: Choice,
    entered: Option<SecretValue>,
    secrets: Option<Arc<dyn Secrets>>,
    safe_mode: bool,
) -> Result<Option<Session>, String> {
    let key = SecretKey::ServedHttp(port.get());
    let store = || {
        secrets
            .as_ref()
            .ok_or("The system keychain is unavailable.")
    };
    let failed = |_| "Could not access the system keychain. Unlock it and retry.";
    let auth = match choice {
        Choice::Forget => {
            store()?.delete(key).map_err(failed)?;
            return Ok(None);
        }
        Choice::Saved => Some(
            store()?
                .get(key)
                .map_err(failed)?
                .ok_or("No saved credential for this port.")?,
        ),
        Choice::Entered => entered.clone(),
    };
    let session = RemoteEngine::new(port, auth)
        .connect(safe_mode)
        .map_err(|e| e.to_string())?;
    if let Some(auth) = entered {
        store()?.set(key, &auth).map_err(failed)?;
    }
    Ok(Some(session))
}

impl Shell {
    pub(super) fn prepare_remote(&mut self) {
        if self
            .remote
            .as_ref()
            .is_some_and(|f| Some(f.id) != locked(&self.route))
        {
            self.remote = None;
        }
    }

    pub(super) fn remote_for_locked_path(&mut self, path: &Path, cx: &mut Context<Self>) {
        // The registry already observed the lease. Do not try a local open.
        let workspace = self.route.workspace_mut();
        if workspace
            .find(path)
            .and_then(|id| workspace.get(id))
            .is_some_and(|db| !db.state().is_failed())
        {
            return;
        }
        let id = workspace.begin_open(DatabaseRef::from_path(path));
        let _ = workspace.finish_open(id, Err(SessionError::Locked { path: path.into() }));
        self.route.show_database();
        self.show_remote(cx);
    }

    pub(super) fn show_remote(&mut self, cx: &mut Context<Self>) {
        let Some(id) = locked(&self.route) else {
            return;
        };
        if self.remote.as_ref().is_some_and(|f| f.id == id) {
            return;
        }
        self.remote = Some(Form {
            id,
            port: cx.new(|cx| TextInput::new(cx).mono(true).placeholder("HTTP port")),
            credential: cx.new(|cx| {
                TextInput::new(cx)
                    .api_key()
                    .placeholder("username:password (optional)")
            }),
            error: None,
            busy: false,
        });
        cx.notify();
    }

    fn connect_remote(&mut self, choice: Choice, cx: &mut Context<Self>) {
        let Some(id) = locked(&self.route) else {
            return;
        };
        let Some(form) = self.remote.as_mut().filter(|f| f.id == id && !f.busy) else {
            return;
        };
        let Ok(port) = form.port.read(cx).text().trim().parse::<NonZeroU16>() else {
            form.error = Some("Enter a port number from 1 to 65535.".into());
            cx.notify();
            return;
        };
        let text = form.credential.read(cx).text();
        let entered =
            (choice == Choice::Entered && !text.is_empty()).then(|| SecretValue::new(text));
        form.credential
            .update(cx, |input, cx| input.set_text("", cx));
        let request = form.port.entity_id();
        form.busy = true;
        form.error = None;
        let secrets = cx.try_global::<AppSecrets>().map(|s| s.secrets.clone());
        let safe = self.default_guardrails().safe_mode;
        let connecting =
            cx.background_spawn(async move { connect(port, choice, entered, secrets, safe) });
        cx.spawn(async move |this, cx| {
            let mut outcome = Some(connecting.await);
            let unwanted = this
                .update(cx, |s, cx| {
                    if locked(&s.route) != Some(id) {
                        return None;
                    }
                    let form = s
                        .remote
                        .as_mut()
                        .filter(|f| f.id == id && f.port.entity_id() == request)?;
                    form.busy = false;
                    cx.notify();
                    match outcome.take().expect("one reply") {
                        Ok(Some(session)) => {
                            let database = s
                                .workspace()
                                .get(id)
                                .unwrap()
                                .database()
                                .clone()
                                .through_http(port);
                            // A new id retires the failed local placeholder and any
                            // outstanding preferences or history reads for it.
                            s.remote = None;
                            s.close_database(id, cx);
                            let workspace = s.route.workspace_mut();
                            let remote = workspace.begin_open(database);
                            let unused = workspace.finish_open(remote, Ok(session));
                            s.select_tab(DatabaseTab::Query, cx);
                            unused
                        }
                        Ok(None) => {
                            form.error = Some("Removed the saved credential.".into());
                            None
                        }
                        Err(error) => {
                            form.error = Some(error);
                            None
                        }
                    }
                })
                .ok()
                .flatten()
                .or_else(|| outcome.and_then(Result::ok).flatten());
            if let Some(session) = unwanted {
                cx.background_spawn(async move { drop(session) }).detach();
            }
        })
        .detach();
        cx.notify();
    }
}
