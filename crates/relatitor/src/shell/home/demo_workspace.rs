//! One guided, local search. The demo owns its stores and its stage.
//! It never inserts either into the personal Fleet or database workspace.

use super::{
    Shell, Tool,
    setup::{column, row},
};
use crate::{
    icons::Icon,
    shell::registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError},
    theme::ActiveTheme,
    typography::{HEADING, MONO, SMALL},
    ui::{
        button::{Button, ButtonKind},
        empty_state::EmptyState,
    },
};
use gpui::{AnyElement, Context, Task, actions, div, prelude::*, px};
use relatitor_core::{
    edit::Stage,
    fleet::demo_workspace::{DemoWorkspace, QUERY},
};
use std::sync::Arc;

const TRY: &str = "Try the 2.4 example";
const RESET: &str = "Reset demo";

actions!(fleet, [TryExample, ResetDemo]);

pub(in crate::shell) fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    r.register(ActionEntry::new::<TryExample>(
        "fleet.try_example",
        TRY,
        ActionScope::Fleet,
        MapsTo::Relate("CREATE · db.ontology.set · MATCH"),
    ))?;
    r.register(ActionEntry::new::<ResetDemo>(
        "fleet.reset_demo",
        RESET,
        ActionScope::Fleet,
        MapsTo::AppOnly,
    ))
}

pub(super) fn on_actions<E: InteractiveElement>(this: E, cx: &mut Context<Shell>) -> E {
    this.on_action(cx.listener(|s, _: &TryExample, _, cx| s.try_demo(cx)))
        .on_action(cx.listener(|s, _: &ResetDemo, _, cx| s.reset_demo(cx)))
}

pub(super) enum Panel {
    Working {
        label: &'static str,
        _task: Task<()>,
    },
    // Release the staged references before the workspace removes its files.
    Ready(Step, Arc<DemoWorkspace>),
    Failed(String),
}

pub(super) enum Step {
    Search,
    Citation,
    Review(Stage),
    Discarded,
}

impl Shell {
    pub(super) fn can_try_demo(&self) -> bool {
        let fleet = &self.fleet;
        super::showing(&self.route)
            && fleet.ready
            && !fleet.scanning
            && fleet.tool.is_none()
            && fleet.table.snapshot().rows.is_empty()
            && self.recents().is_empty()
            && fleet.sources.watched_folders.is_empty()
    }

    pub(super) fn demo_offer(&self, cx: &mut Context<Self>) -> AnyElement {
        div().size_full().flex().items_center().justify_center()
            .child(EmptyState::new(Icon::Database, "Open a database, watch a folder or drop a folder or .rl file here.")
                .message("Databases open read-only. Try a local search and discard a staged note in three temporary example databases.")
                .action(div().debug_selector(|| "demo-try".into()).child(
                    Button::new("demo-try", TRY).track_focus(&self.fleet.demo_focus)
                        .on_click(cx.listener(|s, _, _, cx| s.try_demo(cx))))))
            .into_any_element()
    }

    fn try_demo(&mut self, cx: &mut Context<Self>) {
        if self.can_try_demo() {
            self.demo_job(
                "Building three local examples…",
                || DemoWorkspace::create().map(|demo| (Arc::new(demo), Step::Search)),
                cx,
            );
        }
    }

    // The panel owns the task. Reset cancels its continuation, so even a
    // late result cannot replace a second example or another Fleet tool.
    fn demo_job(
        &mut self,
        label: &'static str,
        work: impl FnOnce() -> Result<(Arc<DemoWorkspace>, Step), String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let task = cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async move { work() }).await;
            this.update(cx, |s, cx| {
                let panel = match result {
                    Ok((demo, step)) => Panel::Ready(step, demo),
                    Err(e) => Panel::Failed(e),
                };
                s.fleet.tool = Some(Tool::Demo(panel));
                cx.notify();
            })
            .ok();
        });
        self.fleet.tool = Some(Tool::Demo(Panel::Working { label, _task: task }));
        cx.notify();
    }

    fn advance_demo(&mut self, cx: &mut Context<Self>) {
        let Some(Tool::Demo(Panel::Ready(step, demo))) = &mut self.fleet.tool else {
            return;
        };
        match step {
            Step::Search => *step = Step::Citation,
            Step::Citation => {
                let demo = demo.clone();
                self.demo_job(
                    "Checking the task and staging the note…",
                    move || {
                        let stage = demo.stage()?;
                        Ok((demo, Step::Review(stage)))
                    },
                    cx,
                );
                return;
            }
            Step::Review(stage) => {
                stage.clear();
                *step = Step::Discarded;
            }
            Step::Discarded => return self.reset_demo(cx),
        }
        cx.notify();
    }

    fn reset_demo(&mut self, cx: &mut Context<Self>) {
        if matches!(self.fleet.tool, Some(Tool::Demo(_))) {
            self.fleet.tool = None;
            cx.notify();
        }
    }
}

impl Panel {
    pub(super) fn render(&self, shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
        let focus = &shell.fleet.demo_focus;
        let theme = cx.theme().clone();
        let title = row()
            .child(HEADING.text("2.4 demo"))
            .child("Three temporary databases · Local only")
            .child(div().flex_1())
            .when(!matches!(self, Self::Ready(Step::Discarded, _)), |d| {
                d.child(
                    div().debug_selector(|| "demo-reset".into()).child(
                        Button::new("demo-reset", RESET)
                            .on_click(cx.listener(|s, _, _, cx| s.reset_demo(cx))),
                    ),
                )
            });
        let panel = column().flex_1().min_h_0().child(title);
        let (demo, step) = match self {
            Self::Working { label, .. } => return panel.child(*label).into_any_element(),
            Self::Failed(error) => {
                return panel
                    .child(div().text_color(theme.warn).child(error.clone()))
                    .into_any_element();
            }
            Self::Ready(step, demo) => (demo, step),
        };
        let hits = demo.hits().iter().enumerate().map(|(i, hit)| {
            let reference = hit.trace.hit.reference.as_deref().unwrap_or_default();
            row()
                .p_3()
                .bg(theme.raised)
                .rounded(px(5.))
                .debug_selector(move || format!("demo-hit-{i}"))
                .child(
                    div()
                        .w(px(196.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(format!("{} · {reference}", hit.context)),
                )
                .child(hit.passage.clone())
        });
        let mut body = column()
            .id("demo-results").flex_1().min_h_0().overflow_y_scroll()
            .child(HEADING.text(format!("Search contexts · “{QUERY}”")))
            .child("Can we remove the export API in 2.4? Compare the decision, proposed change and test result.")
            .children(hits);
        let (selector, label) = match step {
            Step::Search => {
                body = body.child(
                    "Cite D-17 on T-42, stage the clarification, then discard both changes.",
                );
                ("demo-cite", "Cite D-17 on T-42")
            }
            Step::Citation => {
                let draft = demo.draft();
                body = body
                    .child(HEADING.text("Add a note to Coding task T-42"))
                    .child(draft.wording.clone())
                    .child(SMALL.text(format!(
                        "{} · “{}”",
                        draft.citation.reference(),
                        draft.citation.excerpt()
                    )))
                    .child(
                        "Stage the note and its ABOUT link for review. Nothing will be committed.",
                    );
                ("demo-stage", "Stage note and link")
            }
            Step::Review(stage) => {
                body = body
                    .child(HEADING.text("Review two staged changes · Coding"))
                    .children(stage.changes().enumerate().map(|(i, change)| {
                        column()
                            .p_2()
                            .bg(theme.deep)
                            .debug_selector(move || format!("demo-change-{i}"))
                            .child(change.description())
                            .child(MONO.text(change.review_text()))
                    }));
                ("demo-discard", "Discard both changes")
            }
            Step::Discarded => {
                body = body.child("Note and link discarded. T-42 is unchanged. Reset to remove the three temporary databases.");
                ("demo-finish", RESET)
            }
        };
        panel
            .child(body)
            .child(
                row().child(
                    div().debug_selector(move || selector.into()).child(
                        Button::new(selector, label)
                            .kind(ButtonKind::Primary)
                            .track_focus(focus)
                            .on_click(cx.listener(|s, _, _, cx| s.advance_demo(cx))),
                    ),
                ),
            )
            .into_any_element()
    }
}
