//! Operate reopens a local reader with explicit limits. The same fields in
//! Settings set defaults for future opens, never the settings writer itself.

use std::collections::HashMap;
use std::time::SystemTime;

use gpui::{App, Context, Entity, Focusable as _, Window, actions, div, prelude::*, px};
use relatitor_core::{
    query::{self, QueryGuardrails, RowLimit},
    session::LimitChoices,
    shell::{DatabaseId, DatabaseTab, Mode, Route},
};

use super::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError, Shell};
use crate::theme::ActiveTheme;
use crate::typography::{HEADING, SMALL};
use crate::ui::button::{Button, ButtonKind};
use crate::ui::text_input::TextInput;

actions!(operate, [SessionLimits, DefaultLimits]);

pub fn register_actions(registry: &mut ActionRegistry) -> Result<(), RegistryError> {
    registry.register(ActionEntry::new::<SessionLimits>(
        "operate.limits",
        "Adjust session limits",
        ActionScope::Database,
        MapsTo::Relate("relate query --max-traversal-depth"),
    ))?;
    registry.register(ActionEntry::new::<DefaultLimits>(
        "app.limit_defaults",
        "Set default limits for local databases",
        ActionScope::Always,
        MapsTo::AppOnly,
    ))
}

#[derive(Default)]
pub(super) struct Editors {
    // None is the Settings form. Closing a database discards its own draft.
    forms: HashMap<Option<DatabaseId>, Form>,
    messages: HashMap<Option<DatabaseId>, String>,
}

impl Editors {
    pub(super) fn applying(&self, id: DatabaseId) -> bool {
        self.forms.get(&Some(id)).is_some_and(|form| form.applying)
    }

    pub fn drop_for(&mut self, id: DatabaseId) {
        self.forms.remove(&Some(id));
        self.messages.remove(&Some(id));
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Values {
    limits: LimitChoices,
    query: QueryGuardrails,
}

struct Form {
    fields: [Entity<TextInput>; 6],
    original: Values,
    loaded: Option<SystemTime>,
    applying: bool,
}

const NAMES: [&str; 6] = [
    "Graph and indexes",
    "Traversal depth",
    "Memory per value",
    "Concurrent workspace",
    "Statement timeout",
    "Show first N rows",
];

impl Form {
    fn new(original: Values, loaded: Option<SystemTime>, cx: &mut Context<Shell>) -> Self {
        let limits = original.limits;
        let size = |n: Option<u64>| {
            n.map(|n| match n {
                0 => "0".into(),
                n if n.is_multiple_of(1 << 20) => format!("{} MiB", n >> 20),
                n => n.to_string(),
            })
            .unwrap_or_default()
        };
        let fields = [
            size(limits.graph_bytes),
            limits
                .traversal_depth
                .map(|n| n.to_string())
                .unwrap_or_default(),
            size(limits.expression_bytes),
            size(limits.workspace_bytes),
            query::duration_text(original.query.timeout),
            match original.query.row_limit {
                RowLimit::All => "All".into(),
                RowLimit::First(n) => n.to_string(),
            },
        ];
        let fields = std::array::from_fn(|index| {
            cx.new(|cx| {
                TextInput::new(cx)
                    .text_value(&fields[index])
                    .mono(true)
                    .placeholder(match index {
                        4 => "30 s",
                        5 => "1,000",
                        _ => "Inherit",
                    })
            })
        });
        Self {
            fields,
            original,
            loaded,
            applying: false,
        }
    }

    fn values(&self, cx: &App) -> Result<Values, String> {
        let [graph, depth, expression, workspace, timeout, rows] = self
            .fields
            .each_ref()
            .map(|field| field.read(cx).text().trim());
        let limits =
            LimitChoices::parse(graph, depth, expression, workspace).map_err(|e| e.to_string())?;
        let timeout = query::parse_timeout(timeout).map_err(|e| e.to_string())?;
        if self.loaded.is_none() && timeout.subsec_nanos() != 0 {
            return Err("Give the default timeout in whole seconds.".into());
        }
        // Show all is still an explicit choice on Query's row-limit pill.
        let row_limit = if self.original.query.row_limit == RowLimit::All && rows == "All" {
            RowLimit::All
        } else {
            RowLimit::First(query::parse_row_limit(rows).map_err(|e| e.to_string())?)
        };
        Ok(Values {
            limits,
            query: QueryGuardrails {
                timeout,
                row_limit,
                ..self.original.query
            },
        })
    }
}

impl Shell {
    pub(super) fn show_default_limits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate(cx, Route::show_settings);
        self.palette
            .settings_scroll()
            .scroll_to_top_of_item(super::pages::LIMITS_ITEM);
        self.edit_limits(None, window, cx);
    }

    pub(super) fn show_session_limits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.workspace().active_id() else {
            return;
        };
        self.select_tab(DatabaseTab::Operate, cx);
        if self.route.mode() == Mode::Remote {
            return;
        }
        self.request_limits_panel(id, cx);
        self.edit_limits(Some(id), window, cx);
    }

    fn limit_values(&self, id: Option<DatabaseId>) -> Option<(Values, Option<SystemTime>)> {
        if let Some(id) = id {
            let reader = self.workspace().get(id)?.session()?;
            if !reader.kind().is_read_only() {
                return None;
            }
            Some((
                Values {
                    limits: reader.open_limits()?.choices,
                    query: self.ask_guardrails(id),
                },
                Some(reader.snapshot_time()),
            ))
        } else {
            let app = self.persist.store.as_ref()?.load_app();
            Some((
                Values {
                    limits: app.default_limits,
                    query: QueryGuardrails::from_defaults(&app.default_guardrails),
                },
                None,
            ))
        }
    }

    fn edit_limits(&mut self, id: Option<DatabaseId>, window: &mut Window, cx: &mut Context<Self>) {
        let Some((start, loaded)) = self.limit_values(id) else {
            return;
        };
        let editor = self
            .limits
            .forms
            .entry(id)
            .or_insert_with(|| Form::new(start, loaded, cx));
        if !editor.applying {
            self.limits.messages.remove(&id);
            window.focus(&editor.fields[0].read(cx).focus_handle(cx), cx);
        }
        cx.notify();
    }

    fn apply_limits(
        &mut self,
        id: Option<DatabaseId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.limits.messages.remove(&id);
        if let Err(message) = self.try_limits(id, cx) {
            self.limits.messages.insert(id, message);
        } else {
            // The inputs disappear on both an immediate save and a reopen.
            window.focus(&self.focus_handle, cx);
        }
        cx.notify();
    }

    fn try_limits(
        &mut self,
        target: Option<DatabaseId>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(form) = self.limits.forms.get(&target) else {
            return Ok(());
        };
        if form.applying {
            return Ok(());
        }
        let new = form.values(cx)?;
        if self.limit_values(target) != Some((form.original, form.loaded)) {
            return Err("These settings changed. Cancel and open the limits again.".into());
        }
        let Some(id) = target else {
            let Some(store) = &self.persist.store else {
                return Err("Settings are unavailable.".into());
            };
            let RowLimit::First(rows) = new.query.row_limit else {
                return Err("Give the number of rows to show by default.".into());
            };
            store.update_app(|app| {
                app.default_limits = new.limits;
                app.default_guardrails.timeout_secs = new.query.timeout.as_secs() as u32;
                app.default_guardrails.row_limit = rows as u32;
            });
            self.refresh_settings_notice_after_save(cx);
            self.limits.forms.remove(&target);
            self.limits
                .messages
                .insert(target, "Defaults saved for new sessions.".into());
            return Ok(());
        };

        if self.query.get(id).is_some_and(|tab| tab.is_busy(cx)) {
            return Err("Finish the active query before applying limits.".into());
        }
        if form.original.limits == new.limits {
            self.finish_limits(id, new, false, cx);
            return Ok(());
        }
        let session = self
            .workspace()
            .get(id)
            .and_then(|db| db.session())
            .ok_or("The database closed.")?;
        let pending = session.set_limits(new.limits);
        self.limits.forms.get_mut(&target).unwrap().applying = true;
        let opening = cx.background_spawn(async move { pending.wait() });
        cx.spawn(async move |this, cx| {
            let result = opening.await;
            this.update(cx, |s, cx| {
                let Some(form) = s.limits.forms.get_mut(&target) else {
                    return;
                };
                form.applying = false;
                let previous = form.original.query;
                match result {
                    Ok(time)
                        if s.limit_values(target).is_some_and(|(now, at)| {
                            at == Some(time) && now.query == previous && now.limits == new.limits
                        }) =>
                    {
                        s.finish_limits(id, new, true, cx)
                    }
                    Ok(_) => {
                        s.limits.messages.insert(
                            target,
                            "The session changed. Reopen the limits to review the current values."
                                .into(),
                        );
                    }
                    Err(e) => {
                        s.limits
                            .messages
                            .insert(target, format!("Limits unchanged. {e}"));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        Ok(())
    }

    fn finish_limits(
        &mut self,
        id: DatabaseId,
        new: Values,
        refreshed: bool,
        cx: &mut Context<Self>,
    ) {
        if self.ask_guardrails(id) != new.query && self.ensure_query_tab(id, cx) {
            self.set_query_timeout(id, new.query.timeout, cx);
            self.set_query_row_limit(id, new.query.row_limit, cx);
        }
        self.limits.forms.remove(&Some(id));
        let message = if refreshed {
            "Session reopened with the new limits. Results have not been rerun."
        } else {
            "Query limits applied."
        };
        self.limits.messages.insert(Some(id), message.into());
    }
}

fn controls(shell: &Shell, id: Option<DatabaseId>, cx: &mut Context<Shell>) -> gpui::Div {
    let mut body = div().flex().flex_col().gap(px(8.));
    let muted = cx.theme().muted;
    if let Some(form) = shell.limits.forms.get(&id) {
        if form.applying {
            return body.child("Reopening the session…");
        }
        body = body
            .child(SMALL.apply(div()).text_color(muted).child(
                "Use bytes, MiB or GiB. Blank opening limits inherit the environment or engine defaults. Traversal accepts 1–2,000 hops."
            ))
            .child(SMALL.apply(div()).text_color(muted).child(
                "Zero removes the graph or expression cap. Workspace needs a positive size. Rows limit only what is displayed."
            ));
        for (index, field) in form.fields.iter().enumerate() {
            body = body.child(
                div()
                    .debug_selector(move || format!("limit-field-{index}"))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().w(px(170.)).flex_none().child(NAMES[index]))
                    .child(
                        div()
                            .min_w_0()
                            .max_w(px(230.))
                            .flex_1()
                            .child(field.clone()),
                    ),
            );
        }
        let apply = if id.is_some() {
            "Apply to session"
        } else {
            "Save defaults"
        };
        body = body.child(
            div()
                .flex()
                .gap(px(8.))
                .items_center()
                .child(
                    div().debug_selector(|| "apply-limits".into()).child(
                        Button::new("limits-save", apply)
                            .kind(ButtonKind::Primary)
                            .on_click(
                                cx.listener(move |s, _, window, cx| s.apply_limits(id, window, cx)),
                            ),
                    ),
                )
                .child(Button::new("limits-cancel", "Cancel").on_click(cx.listener(
                    move |s, _, window, cx| {
                        window.focus(&s.focus_handle, cx);
                        s.limits.forms.remove(&id);
                        s.limits.messages.remove(&id);
                        cx.notify();
                    },
                ))),
        );
    } else {
        let words = if id.is_some() {
            "Adjust session limits"
        } else {
            "Edit default limits"
        };
        let disabled = shell.limit_values(id).is_none();
        body = body.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .child(
                    Button::new("limits-edit", words)
                        .disabled(disabled)
                        .on_click(
                            cx.listener(move |s, _, window, cx| s.edit_limits(id, window, cx)),
                        ),
                )
                .when(disabled, |d| {
                    d.child(if id.is_some() {
                        "Finish editing to change limits."
                    } else {
                        "Settings unavailable."
                    })
                }),
        );
    }
    if let Some(message) = shell.limits.messages.get(&id) {
        body = body.child(
            div()
                .debug_selector(|| "limits-message".into())
                .child(message.clone()),
        );
    }
    body
}

pub(super) fn defaults(shell: &Shell, cx: &mut Context<Shell>) -> gpui::Div {
    div().flex().flex_col().gap(px(8.)).pt(px(16.))
        .child(HEADING.text("Default limits"))
        .child(SMALL.apply(div()).text_color(cx.theme().muted)
            .child("New local sessions use these limits. Saved Query choices for a database still take precedence."))
        .child(controls(shell, None, cx))
}

pub(super) fn session(shell: &Shell, id: DatabaseId, cx: &mut Context<Shell>) -> gpui::Div {
    let query = shell.ask_guardrails(id);
    div().flex().flex_col().gap(px(8.))
        .child(format!("{} · {}", query::timeout_label(query.timeout), query::row_limit_label(query.row_limit)))
        .child(SMALL.apply(div()).text_color(cx.theme().muted)
            .child("Opening limits reload this session only. Query remembers changes to timeout and displayed rows for this database."))
        .child(controls(shell, Some(id), cx))
}

#[cfg(test)]
mod tests;
