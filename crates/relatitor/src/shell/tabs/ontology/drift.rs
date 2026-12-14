//! The Overview always describes the stored ontology. An explicit check in
//! the studio uses the current validated draft, including unsaved changes.
use std::collections::HashMap;
use std::time::SystemTime;

use super::{AfterRead, Shell, Slot, TAB};
use crate::{
    shell::registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError},
    theme::ActiveTheme,
    typography::SMALL,
    ui::button::Button,
};
use gpui::{AnyElement, AppContext as _, Context, Window, actions, div, prelude::*, px};
use relatitor_core::{
    ontology::{
        Document,
        drift::{self, Report},
    },
    session::CancelToken,
    shell::DatabaseId,
};

actions!(ontology, [CheckDrift]);

pub fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    r.register(ActionEntry::new::<CheckDrift>(
        "ontology.drift",
        "Check ontology drift",
        ActionScope::Database,
        MapsTo::Relate("db.ontology.get"),
    ))
}

#[derive(Default)]
pub(super) struct Reports {
    stored: HashMap<DatabaseId, Check>,
    draft: HashMap<DatabaseId, Check>,
}

impl Reports {
    pub(super) fn clear(&mut self, id: DatabaseId) {
        self.stored.remove(&id);
        self.draft.remove(&id);
    }
}

struct Check {
    snapshot: SystemTime,
    source: Option<String>,
    cancel: CancelToken,
    result: Option<Result<Option<Report>, String>>,
    page: usize,
}

impl Drop for Check {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

pub(in crate::shell) fn invalidate(shell: &mut Shell, id: DatabaseId) {
    shell.ontology.1.clear(id);
}

pub(in crate::shell) fn ensure_summary(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(db) = shell.workspace().get(id) else {
        return;
    };
    let Some(session) = db.session() else { return };
    if db.catalog().is_loaded()
        && shell
            .ontology
            .1
            .stored
            .get(&id)
            .is_none_or(|check| check.snapshot != session.snapshot_time())
    {
        shell.run_drift(id, None, cx);
    }
}

impl Shell {
    pub(in crate::shell) fn on_check_drift(
        &mut self,
        _: &CheckDrift,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_tab(TAB, cx);
        super::prepare(self, cx);
        if let Some(id) = self.workspace().active_id() {
            self.check_drift(id, cx)
        }
    }

    pub(super) fn check_drift(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        if let Some(Slot::Loading(after)) = self.ontology.0.get_mut(&id) {
            *after = Some(AfterRead::Drift);
        } else if let Some(studio) = self
            .ontology
            .get(id)
            .filter(|s| s.valid() && s.draft.document().source() == s.editor.read(cx).text())
        {
            self.run_drift(id, Some(studio.draft.document().clone()), cx);
        }
    }

    fn run_drift(&mut self, id: DatabaseId, doc: Option<Document>, cx: &mut Context<Self>) {
        let Some(session) = self.workspace().get(id).and_then(|db| db.session()) else {
            return;
        };
        let snapshot = session.snapshot_time();
        let source = doc.as_ref().map(|d| d.source().to_owned());
        let draft = source.is_some();
        let options = self.ask_guardrails(id).run_options();
        let pending = match doc {
            Some(doc)
                if self.ontology.get(id).is_some_and(|studio| {
                    studio.original.is_none()
                        && studio.inferred_source.as_deref() == Some(doc.source())
                }) =>
            {
                drift::compare_inferred(session, doc, options)
            }
            other => drift::compare(session, other, options),
        };
        let cancel = pending.cancel_token();
        let checks = if draft {
            &mut self.ontology.1.draft
        } else {
            &mut self.ontology.1.stored
        };
        checks.insert(
            id,
            Check {
                snapshot,
                source,
                cancel: cancel.clone(),
                result: None,
                page: 0,
            },
        );
        let job = cx.background_spawn(async move { pending.wait().map_err(|e| e.to_string()) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |s, cx| {
                let checks = if draft {
                    &mut s.ontology.1.draft
                } else {
                    &mut s.ontology.1.stored
                };
                if !cancel.is_cancelled()
                    && let Some(check) = checks.get_mut(&id)
                {
                    check.result = Some(result);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

fn description(check: &Check) -> String {
    match &check.result {
        None => "Checking ontology drift…".into(),
        Some(Err(e)) => format!("Drift check failed · {e}"),
        Some(Ok(None)) => "No stored ontology".into(),
        Some(Ok(Some(report))) => match report.findings.len() {
            0 => "No ontology drift found".into(),
            1 if report.findings[0].kind == drift::Kind::Inferred => "1 inference to review".into(),
            n if report
                .findings
                .iter()
                .all(|f| f.kind == drift::Kind::Inferred) =>
            {
                format!("{n} inferences to review")
            }
            1 => "1 ontology difference".into(),
            n => format!("{n} ontology differences"),
        },
    }
}

pub(in crate::shell) fn summary(
    shell: &Shell,
    id: DatabaseId,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let check = shell.ontology.1.stored.get(&id)?;
    if matches!(check.result, Some(Ok(None))) {
        return None;
    }
    let mut row = SMALL
        .apply(div())
        .debug_selector(|| "overview-drift".into())
        .flex()
        .items_center()
        .gap(px(8.))
        .child(div().flex_1().child(description(check)));
    if check.result.is_none() {
        row = row.child(stop(id, false, cx));
    } else {
        row = row.child(
            Button::new("overview-drift-open", "Open Ontology").on_click(cx.listener(
                move |s, _, _, cx| {
                    s.select_tab(TAB, cx);
                    super::prepare(s, cx);
                    s.check_drift(id, cx);
                },
            )),
        );
    }
    Some(row.into_any_element())
}

fn stop(id: DatabaseId, draft: bool, cx: &mut Context<Shell>) -> Button {
    Button::new("drift-stop", "Stop").on_click(cx.listener(move |s, _, _, cx| {
        let checks = if draft {
            &mut s.ontology.1.draft
        } else {
            &mut s.ontology.1.stored
        };
        if let Some(check) = checks.get_mut(&id) {
            check.cancel.cancel();
            check.result = Some(Err("Stopped".into()));
            cx.notify();
        }
    }))
}

const PAGE: usize = 5;
pub(super) fn panel(shell: &Shell, id: DatabaseId, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let check = shell.ontology.1.draft.get(&id)?;
    let studio = shell.ontology.get(id)?;
    let current = studio.valid()
        && check.source.as_deref() == Some(studio.editor.read(cx).text())
        && shell.workspace().get(id)?.session()?.snapshot_time() == check.snapshot;
    let text = if current {
        description(check)
    } else {
        "The draft or database changed. Check again.".into()
    };
    let mut header = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(div().flex_1().child(text));
    if current && check.result.is_none() {
        header = header.child(stop(id, true, cx));
    }
    header = header.child(Button::new("drift-close", "Close").on_click(cx.listener(
        move |s, _, _, cx| {
            s.ontology.1.draft.remove(&id);
            cx.notify();
        },
    )));
    let mut panel = SMALL
        .apply(div())
        .debug_selector(|| "drift-panel".into())
        .id("drift-details")
        .flex()
        .flex_col()
        .flex_none()
        .max_h(px(230.))
        .overflow_y_scroll()
        .gap(px(6.))
        .p_2()
        .border_t_1()
        .border_color(cx.theme().line)
        .child(header);
    if current && let Some(Ok(Some(report))) = &check.result {
        let start = check.page * PAGE;
        let pages = report.findings.len().div_ceil(PAGE);
        if pages > 1 {
            let label = format!("Page {} of {pages} · Next", check.page + 1);
            panel = panel.child(Button::new("drift-next", label).on_click(cx.listener(
                move |s, _, _, cx| {
                    if let Some(check) = s.ontology.1.draft.get_mut(&id) {
                        check.page = (check.page + 1) % pages;
                        cx.notify();
                    }
                },
            )));
        }
        for (i, finding) in report.findings.iter().enumerate().skip(start).take(PAGE) {
            let evidence = finding.evidence.clone();
            let message = if finding.kind == drift::Kind::Inferred {
                finding.message.clone()
            } else {
                format!("{} · {}", finding.message, finding.count)
            };
            let open = Button::new(("drift-open", i), "Open in Query").on_click(cx.listener(
                move |s, _, _, cx| {
                    if s.workspace().active_id() == Some(id) {
                        s.open_in_query(
                            id,
                            evidence.statement.clone(),
                            evidence.params.clone(),
                            cx,
                        );
                    }
                },
            ));
            panel = panel.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .child(div().flex_1().min_w_0().child(message))
                    .child(
                        div()
                            .debug_selector(move || format!("drift-open-{i}"))
                            .flex_none()
                            .child(open),
                    ),
            );
        }
    }
    Some(panel.into_any_element())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        shell::{SurfacePolicy, key_bindings},
        theme, ui,
    };
    use gpui::{Modifiers, TestAppContext, px, size};
    use relatitor_core::{
        settings::ThemeChoice,
        shell::{DatabaseRef, DatabaseTab, ResultSlot, ShellLayout},
    };
    use std::path::Path;

    #[gpui::test]
    fn drift_uses_the_draft_and_overview_uses_the_stored_document(cx: &mut TestAppContext) {
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/out/ontology.rl");
        if !file.exists() {
            assert!(
                !std::env::var("RELATITOR_REQUIRE_FIXTURES").is_ok_and(|v| v == "1"),
                "Missing ontology fixture"
            );
            return;
        }
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            let mut app = cx.clone();
            app.update(|cx| {
                theme::init_for_tests(theme, cx);
                ui::init(cx);
                cx.bind_keys(key_bindings());
            });
            let (shell, cx) = app.add_window_view(|window, cx| {
                Shell::new(
                    ShellLayout::default(),
                    None,
                    SurfacePolicy::Never,
                    window,
                    cx,
                )
            });
            cx.simulate_resize(size(px(1280.), px(840.)));
            let id = shell.update(cx, |s, cx| {
                s.open_database(DatabaseRef::from_path(&file), cx)
            });
            super::super::tests::settle(&shell, cx, |s: &Shell| {
                s.ontology
                    .1
                    .stored
                    .get(&id)
                    .is_some_and(|check| check.result.is_some())
            });
            assert!(cx.debug_bounds("overview-drift").is_some());
            cx.dispatch_action(CheckDrift);
            super::super::tests::settle(&shell, cx, |s| {
                s.ontology
                    .1
                    .draft
                    .get(&id)
                    .is_some_and(|check| check.result.is_some())
            });
            let editor = shell.read_with(cx, |s, _| s.ontology.get(id).unwrap().editor.clone());
            let source = editor.read_with(cx, |e, _| e.text().replace("founded:", "established:"));
            editor.update(cx, |e, cx| e.set_text(&source, cx));
            super::super::tests::settle(&shell, cx, |s| {
                s.ontology.get(id).is_some_and(|studio| {
                    studio.valid() && studio.draft.document().source() == source
                })
            });
            let at = cx.debug_bounds("ontology-drift").unwrap().center();
            cx.simulate_click(at, Modifiers::none());
            super::super::tests::settle(&shell, cx, |s| {
                s.ontology.1.draft.get(&id).is_some_and(|check| {
                    check.source.as_deref() == Some(source.as_str()) && check.result.is_some()
                })
            });
            shell.read_with(cx, |s, _| {
                let reports = &s.ontology.1;
                let report = |c: &Check| {
                    c.result
                        .as_ref()
                        .unwrap()
                        .as_ref()
                        .unwrap()
                        .as_ref()
                        .unwrap()
                        .findings
                        .len()
                };
                assert_eq!(report(&reports.stored[&id]), 0);
                assert_eq!(report(&reports.draft[&id]), 2);
            });
            let at = cx.debug_bounds("drift-open-0").unwrap().center();
            cx.simulate_click(at, Modifiers::none());
            cx.run_until_parked();
            shell.read_with(cx, |s, cx| {
                assert_eq!(s.route().tab(), DatabaseTab::Query);
                let query = s.query.get(id).unwrap();
                assert!(query.editor.read(cx).text().contains("$key"));
                assert!(
                    query
                        .params
                        .to_rows(cx)
                        .iter()
                        .any(|p| p.name == "key" && p.text == "established")
                );
                assert_eq!(*s.workspace().get(id).unwrap().result(), ResultSlot::Empty);
            });
        }
    }
}
