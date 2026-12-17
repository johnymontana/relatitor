//! One conversion preview per editor. Staging gives the shared review a
//! normal group of typed changes. No control here writes to the store.

use gpui::{Context, Div, Entity, Task, Window, actions, div, prelude::*, px};
use relatitor_core::{
    edit::convert::{Preview, Source},
    session::{CancelToken, RunOptions},
    settings::Lens,
    shell::{DatabaseId, DatabaseTab},
};

use crate::{
    icons::Icon,
    shell::{
        Shell, StatusMessage,
        registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError},
    },
    theme::ActiveTheme,
    typography::{BODY, SMALL},
    ui::{
        button::{Button, ButtonKind},
        pill::PillTone,
        segmented::{Segment, SegmentedControl},
        text_input::TextInput,
    },
};

actions!(edit, [ConvertDates]);

pub fn register_actions(registry: &mut ActionRegistry) -> Result<(), RegistryError> {
    registry.register(ActionEntry::new::<ConvertDates>(
        "edit.convert_dates",
        "Convert the Time lens property to dates",
        ActionScope::Database,
        MapsTo::Relate("e[$source] AS original"),
    ))
}

struct Reading {
    cancel: CancelToken,
    _task: Task<()>,
}

impl Drop for Reading {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

pub(super) struct Panel {
    source: Source,
    reading: Option<Reading>,
    preview: Option<Preview>,
    new_key: Entity<TextInput>,
    keep_original: bool,
    page: usize,
    error: Option<String>,
    confirm: bool,
}

impl Shell {
    pub(in crate::shell) fn convert_time_dates(&mut self, cx: &mut Context<Self>) {
        let Some(db) = self.workspace().active() else {
            return;
        };
        let id = db.id();
        let source = self
            .time_lens(id)
            .and_then(|lens| lens.state.property())
            .filter(|p| {
                db.tab() == DatabaseTab::Explore
                    && db.explore().frame.lens == Lens::Time
                    && db.explore().frame.uses_date(p)
            })
            .and_then(Source::time);
        let Some(source) = source else {
            self.edit_warning(
                id,
                "Choose an inferred date or year on the Time lens first.",
                cx,
            );
            return;
        };
        self.preview_dates(id, source, cx);
    }

    pub(in crate::shell) fn preview_dates(
        &mut self,
        id: DatabaseId,
        source: Source,
        cx: &mut Context<Self>,
    ) {
        if self.edits.stage_mut(id).is_none() {
            self.edit_warning(
                id,
                "Choose Edit in the database header before converting dates.",
                cx,
            );
            return;
        }
        let Some(session) = self
            .workspace()
            .active()
            .filter(|db| db.id() == id)
            .and_then(|db| db.session())
        else {
            return;
        };
        let pending = source.preview(session, RunOptions::for_profile(&self.default_guardrails()));
        let cancel = pending.cancel_token();
        let wait = cx.background_spawn(async move { pending.wait() });
        let task = cx.spawn(async move |this, cx| {
            let outcome = wait.await;
            this.update(cx, |s, cx| {
                s.update_conversion(id, cx, |panel| {
                    panel.reading = None;
                    match outcome {
                        Ok(preview) => panel.preview = Some(preview),
                        Err(error) => panel.error = Some(error.to_string()),
                    }
                })
            })
            .ok();
        });
        let new_key = cx.new(|cx| {
            TextInput::new(cx)
                .placeholder("New property name")
                .text_value(&source.suggested_key())
        });
        if let Some(lease) = self.edits.0.get_mut(&id) {
            lease.conversion = Some(Panel {
                source,
                reading: Some(Reading {
                    cancel,
                    _task: task,
                }),
                preview: None,
                new_key,
                keep_original: true,
                page: 0,
                error: None,
                confirm: false,
            });
            cx.notify();
        }
    }

    fn update_conversion(
        &mut self,
        id: DatabaseId,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut Panel),
    ) {
        if let Some(panel) = self
            .edits
            .0
            .get_mut(&id)
            .and_then(|lease| lease.conversion.as_mut())
        {
            update(panel);
            cx.notify();
        }
    }

    fn close_conversion(&mut self, id: DatabaseId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(lease) = self.edits.0.get_mut(&id) {
            lease.conversion = None;
        }
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn stage_dates(&mut self, id: DatabaseId, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace().active_id() != Some(id) {
            return;
        }
        let Some(mut panel) = self
            .edits
            .0
            .get_mut(&id)
            .and_then(|lease| lease.conversion.take())
        else {
            return;
        };
        if let Some(preview) = &panel.preview
            && let Some(stage) = self.edits.stage_mut(id)
        {
            let key = panel.keep_original.then(|| panel.new_key.read(cx).text());
            if preview.requires_confirmation() && !panel.confirm {
                panel.confirm = true;
                panel.error = None;
            } else {
                match preview.stage(stage, key, panel.confirm) {
                    Ok(_) => {
                        let count = preview.count();
                        window.focus(&self.focus_handle, cx);
                        self.session_message(
                            id,
                            StatusMessage {
                                text: format!("{count} date changes staged for review.").into(),
                                icon: Icon::Calendar,
                                tone: PillTone::Confirmed,
                            },
                            cx,
                        );
                        return;
                    }
                    Err(error) => {
                        panel.confirm = false;
                        panel.error = Some(error.to_owned());
                    }
                }
            }
        }
        if let Some(lease) = self.edits.0.get_mut(&id) {
            lease.conversion = Some(panel);
        }
        cx.notify();
    }
}

fn tagged(id: &'static str, button: Button) -> Div {
    div().debug_selector(move || id.into()).child(button)
}

fn row() -> Div {
    div().flex().flex_wrap().gap_2().items_center()
}

const LIMIT: usize = 8;

pub(in crate::shell) fn panel(
    shell: &Shell,
    cx: &mut Context<Shell>,
) -> Option<gpui::Stateful<Div>> {
    let id = shell.workspace().active_id()?;
    let panel = shell.edits.0.get(&id)?.conversion.as_ref()?;
    let theme = cx.theme().clone();
    let mut body = SMALL
        .apply(div())
        .id("convert-preview")
        .debug_selector(|| "convert-preview".into())
        .flex()
        .flex_col()
        .gap_2()
        .px_4()
        .py_2()
        .max_h(gpui::relative(0.5))
        .overflow_y_scroll()
        .bg(theme.ground)
        .border_b_1()
        .border_color(theme.line)
        .child(
            row()
                .justify_between()
                .child(
                    BODY.apply(div())
                        .child(format!("Convert {} to dates", panel.source.name())),
                )
                .child(tagged(
                    "convert-close",
                    Button::new("convert-close", "Cancel").on_click(
                        cx.listener(move |s, _, window, cx| s.close_conversion(id, window, cx)),
                    ),
                )),
        )
        .child(
            div()
                .text_color(theme.muted)
                .child("Every stored value of this property, regardless of Explore filters."),
        );
    if panel.reading.is_some() {
        return Some(body.child("Reading values…"));
    }
    if let Some(error) = &panel.error {
        body = body.child(
            div()
                .debug_selector(|| "convert-error".into())
                .text_color(theme.danger)
                .child(error.clone()),
        );
    }
    let Some(preview) = &panel.preview else {
        return Some(body);
    };
    let count = preview.count();
    body = body.child(
        row()
            .debug_selector(|| "convert-summary".into())
            .child(preview.format())
            .child(format!(
                "{count} of {} values parse · {} left unchanged",
                count + preview.skipped,
                preview.skipped
            )),
    );
    if !preview.examples.is_empty() {
        body = body.child(row().debug_selector(|| "convert-samples".into()).children(
            preview.examples.iter().map(|(before, after)| {
                div()
                    .bg(theme.raised)
                    .rounded_md()
                    .px_2()
                    .py_1()
                    .child(format!("{before} → {after}"))
            }),
        ));
    }
    if preview.skipped > 0 {
        let pages = preview.unparsed.len().div_ceil(LIMIT);
        body = body.child(
            row()
                .debug_selector(|| "convert-unparsed".into())
                .child(
                    div()
                        .text_color(theme.warn)
                        .child("Unparsed · left unchanged"),
                )
                .children(
                    preview
                        .unparsed
                        .iter()
                        .skip(panel.page * LIMIT)
                        .take(LIMIT)
                        .map(|(value, count)| div().child(format!("{value} × {count}"))),
                ),
        );
        if pages > 1 {
            body = body.child(
                row()
                    .child(
                        Button::new("convert-previous", "Previous")
                            .disabled(panel.page == 0)
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.update_conversion(id, cx, |p| p.page = p.page.saturating_sub(1))
                            })),
                    )
                    .child(format!("{} / {pages}", panel.page + 1))
                    .child(
                        Button::new("convert-next", "Next")
                            .disabled(panel.page + 1 >= pages)
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.update_conversion(id, cx, |p| {
                                    p.page = (p.page + 1).min(pages - 1)
                                })
                            })),
                    ),
            );
        }
    }
    if count == 0 {
        return Some(body);
    }
    let mut actions = row();
    if panel.confirm {
        let destination = if panel.keep_original {
            format!("new property {}", panel.new_key.read(cx).text().trim())
        } else {
            "the original property".to_owned()
        };
        actions = actions
            .child(format!("Stage {count} changes to {destination}?"))
            .child(Button::new("convert-back", "Back").on_click(cx.listener(
                move |s, _, _, cx| s.update_conversion(id, cx, |panel| panel.confirm = false),
            )));
    } else {
        actions = actions.child(
            SegmentedControl::new("convert-destination")
                .option(Segment::new("Keep original"))
                .option(Segment::new("Replace in place"))
                .selected(usize::from(!panel.keep_original))
                .on_select(cx.listener(move |s, at: &usize, _, cx| {
                    s.update_conversion(id, cx, |panel| {
                        panel.keep_original = *at == 0;
                        panel.error = None;
                    })
                })),
        );
        if panel.keep_original {
            actions = actions.child(
                div()
                    .debug_selector(|| "convert-key".into())
                    .w(px(180.))
                    .child(panel.new_key.clone()),
            );
        }
    }
    let title = if panel.confirm {
        "Confirm and stage".to_owned()
    } else {
        format!("Stage {count} changes")
    };
    Some(
        body.child(
            actions.child(tagged(
                "convert-stage",
                Button::new("convert-stage", title)
                    .kind(ButtonKind::Primary)
                    .on_click(cx.listener(move |s, _, window, cx| s.stage_dates(id, window, cx))),
            )),
        ),
    )
}
